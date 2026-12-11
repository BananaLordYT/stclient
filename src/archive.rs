//! ZIP helpers: safe extraction (path traversal, symlinks, size bombs), exporting folders,
//! and splitting a folder into independent ZIP parts that each fit the 50 MB upload limit.
use anyhow::{bail, Context, Result};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

pub const MAX_PART: u64 = 50 * 1024 * 1024;
/// Leave headroom under the limit for ZIP headers and incompressible data.
const PART_BUDGET: u64 = 46 * 1024 * 1024;
const MAX_ENTRIES: usize = 50_000;

/// Returns a safe relative path for an archive entry name, or None if it must be rejected.
pub fn safe_rel(name: &str) -> Option<PathBuf> {
    if name.contains('\\') || name.starts_with('/') || name.contains('\0') { return None; }
    let p = Path::new(name);
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(x) => out.push(x),
            Component::CurDir => {}
            _ => return None, // ParentDir, RootDir, Prefix (C:\)
        }
    }
    if out.as_os_str().is_empty() { None } else { Some(out) }
}

/// Extracts `zip` into `dest`, refusing unsafe names, symlinks and archives that expand beyond `max_total`.
/// `allow(rel)` can reject entries (e.g. launcher-managed folders). Returns the number of files written.
pub fn extract(zip: &Path, dest: &Path, max_total: u64, allow: impl Fn(&Path) -> bool, progress: Option<&crate::progress::Handle>) -> Result<usize> {
    let f = File::open(zip).with_context(|| format!("opening {}", zip.display()))?;
    let mut a = ZipArchive::new(f).context("not a valid ZIP file")?;
    if a.len() > MAX_ENTRIES { bail!("the archive has too many entries ({})", a.len()); }
    let declared: u64 = (0..a.len()).filter_map(|i| a.by_index_raw(i).ok().map(|e| e.size())).sum();
    if declared > max_total { bail!("the archive expands to {} MB, more than the {} MB allowed", declared >> 20, max_total >> 20); }
    std::fs::create_dir_all(dest)?;
    let mut written = 0u64;
    let mut files = 0usize;
    let count = a.len() as u64;
    for i in 0..a.len() {
        let mut e = a.by_index(i)?;
        let Some(rel) = safe_rel(e.name()) else { bail!("unsafe path in archive: {}", e.name()) };
        if e.is_symlink() { bail!("archives with symbolic links are not allowed: {}", e.name()); }
        if !allow(&rel) { continue; }
        let out = dest.join(&rel);
        if e.is_dir() { std::fs::create_dir_all(&out)?; continue; }
        if let Some(p) = out.parent() { std::fs::create_dir_all(p)?; }
        let mut w = File::create(&out).with_context(|| format!("writing {}", out.display()))?;
        // count real bytes, not the declared size, so a lying header cannot exceed the limit
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = e.read(&mut buf)?;
            if n == 0 { break; }
            written += n as u64;
            if written > max_total { drop(w); let _ = std::fs::remove_file(&out); bail!("the archive expands beyond {} MB", max_total >> 20); }
            w.write_all(&buf[..n])?;
        }
        files += 1;
        if let Some(h) = progress { h.set(i as u64 + 1, count); }
    }
    Ok(files)
}

/// Every regular file under `root` (relative paths, '/' separated), skipping symlinks.
pub fn list_files(root: &Path, skip: &dyn Fn(&Path) -> bool) -> Result<Vec<(PathBuf, u64)>> {
    let mut out = vec![];
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let dir = root.join(&rel);
        for e in std::fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))? {
            let e = e?;
            let ft = e.file_type()?;
            let r = rel.join(e.file_name());
            if ft.is_symlink() || skip(&r) { continue; }
            if ft.is_dir() { stack.push(r); } else if ft.is_file() { out.push((r, e.metadata()?.len())); }
        }
    }
    out.sort();
    Ok(out)
}

fn zip_name(rel: &Path) -> String {
    rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

/// Writes `files` (relative to `root`) into a new ZIP at `out`. Written to `<out>.part` first, then renamed.
pub fn write_zip(root: &Path, files: &[(PathBuf, u64)], out: &Path, progress: Option<&crate::progress::Handle>) -> Result<()> {
    let tmp = out.with_extension("zip.part");
    let res = (|| -> Result<()> {
        let mut z = ZipWriter::new(File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?);
        let total: u64 = files.iter().map(|f| f.1).sum();
        let mut done = 0u64;
        for (rel, size) in files {
            // already-compressed files are stored, everything else deflated
            let stored = matches!(rel.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
                Some("jar" | "zip" | "png" | "jpg" | "jpeg" | "ogg" | "mca" | "gz"));
            let opts = SimpleFileOptions::default()
                .compression_method(if stored { CompressionMethod::Stored } else { CompressionMethod::Deflated })
                .large_file(*size >= u32::MAX as u64);
            z.start_file(zip_name(rel), opts)?;
            let mut f = File::open(root.join(rel))?;
            std::io::copy(&mut f, &mut z)?;
            done += size;
            if let Some(h) = progress { h.set(done, total); }
        }
        z.finish()?;
        Ok(())
    })();
    match res {
        Ok(()) => { std::fs::rename(&tmp, out)?; Ok(()) }
        Err(e) => { let _ = std::fs::remove_file(&tmp); Err(e) }
    }
}

/// Groups files into parts whose raw size stays under the per-part budget.
/// A single file larger than the upload limit cannot be uploaded and is reported as an error.
pub fn plan_parts(files: Vec<(PathBuf, u64)>) -> Result<Vec<Vec<(PathBuf, u64)>>> {
    let mut parts: Vec<Vec<(PathBuf, u64)>> = vec![];
    let mut cur: Vec<(PathBuf, u64)> = vec![];
    let mut size = 0u64;
    for f in files {
        if f.1 > PART_BUDGET {
            bail!("{} is {} MB; single files over {} MB cannot be uploaded", f.0.display(), f.1 >> 20, PART_BUDGET >> 20);
        }
        if size + f.1 > PART_BUDGET && !cur.is_empty() {
            parts.push(std::mem::take(&mut cur));
            size = 0;
        }
        size += f.1;
        cur.push(f);
    }
    if !cur.is_empty() { parts.push(cur); }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_traversal() {
        assert!(safe_rel("../evil").is_none());
        assert!(safe_rel("a/../../evil").is_none());
        assert!(safe_rel("/etc/passwd").is_none());
        assert!(safe_rel("a\\b").is_none());
        assert_eq!(safe_rel("mods/x.jar").unwrap(), PathBuf::from("mods/x.jar"));
        assert_eq!(safe_rel("./config/a.json").unwrap(), PathBuf::from("config/a.json"));
    }

    #[test]
    fn roundtrip_and_parts() {
        let base = std::env::temp_dir().join(format!("stc-archive-test-{}", std::process::id()));
        let src = base.join("src");
        std::fs::create_dir_all(src.join("mods")).unwrap();
        std::fs::write(src.join("mods/a.jar"), b"jar-bytes").unwrap();
        std::fs::write(src.join("options.txt"), b"fov:90").unwrap();
        let files = list_files(&src, &|_| false).unwrap();
        assert_eq!(files.len(), 2);
        let parts = plan_parts(files.clone()).unwrap();
        assert_eq!(parts.len(), 1);
        let z = base.join("out.zip");
        write_zip(&src, &files, &z, None).unwrap();
        let dst = base.join("dst");
        let n = extract(&z, &dst, 1 << 20, |_| true, None).unwrap();
        assert_eq!(n, 2);
        assert_eq!(std::fs::read(dst.join("options.txt")).unwrap(), b"fov:90");
        // size limit enforced
        assert!(extract(&z, &base.join("dst2"), 4, |_| true, None).is_err());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn splits_large_sets() {
        let files: Vec<(PathBuf, u64)> = (0..10).map(|i| (PathBuf::from(format!("f{i}")), 20 << 20)).collect();
        let parts = plan_parts(files).unwrap();
        assert!(parts.len() >= 5);
        assert!(parts.iter().all(|p| p.iter().map(|f| f.1).sum::<u64>() <= PART_BUDGET));
        assert!(plan_parts(vec![(PathBuf::from("huge"), 60 << 20)]).is_err());
    }
}
