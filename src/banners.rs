//! Banners per Minecraft version, chosen by admins (Admin → Version banners) and stored in B2.
//! The list and images are cached in `<data>/cache/version-banners/` so they also show offline.
use crate::community::Community;
use crate::paths::Paths;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub version: String,
    pub title: String,
    pub file_id: Option<String>,
}

fn dir(paths: &Paths) -> PathBuf { paths.root.join("cache").join("version-banners") }

/// Where a downloaded banner image is kept.
pub fn image_path(paths: &Paths, file_id: &str) -> PathBuf {
    let safe: String = file_id.chars().filter(|c| c.is_ascii_hexdigit() || *c == '-').collect();
    dir(paths).join(format!("{safe}.img"))
}

/// The list as last synced (empty before the first sync).
pub fn cached(paths: &Paths) -> Vec<Entry> {
    std::fs::read(dir(paths).join("list.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn nums(v: &str) -> Option<Vec<u32>> {
    let n: Option<Vec<u32>> = v.split('.').map(|p| p.parse().ok()).collect();
    n.filter(|n| (2..=3).contains(&n.len()))
}

/// The entry for a Minecraft version: same release line (first two numbers), the highest entry
/// version that is not newer than `mc`. Only entries that have an image count.
/// `1.21.4` → `1.21`, `1.21.11` → `1.21.11`, `1.8.9` → `1.8`, `1.13` → none.
pub fn pick<'a>(list: &'a [Entry], mc: &str) -> Option<&'a Entry> {
    let v = nums(mc)?;
    let mut v3 = v.clone();
    v3.resize(3, 0);
    list.iter()
        .filter(|e| e.file_id.is_some())
        .filter_map(|e| {
            let mut k = nums(&e.version)?;
            if k[..2] != v[..2] { return None; }
            k.resize(3, 0);
            (k <= v3).then_some((k, e))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, e)| e)
}

/// Fetch the list, download images that are new, drop images no longer used, save the list.
pub async fn sync(c: &mut Community, paths: &Paths) -> Result<Vec<Entry>> {
    let v = c.version_banners().await?;
    let mut list: Vec<Entry> = serde_json::from_value(v).context("unexpected version banner list")?;
    // newest first, by number (the server sorts as text, which puts 1.8 above 1.21)
    list.sort_by(|a, b| nums(&b.version).cmp(&nums(&a.version)));
    let d = dir(paths);
    tokio::fs::create_dir_all(&d).await?;
    for e in &list {
        let Some(fid) = &e.file_id else { continue };
        let p = image_path(paths, fid);
        if p.exists() { continue; }
        match c.download_bytes(json!({"version_banner": e.version})).await {
            Ok(b) => { let tmp = p.with_extension("part"); tokio::fs::write(&tmp, b).await?; tokio::fs::rename(&tmp, &p).await?; }
            Err(err) => eprintln!("version banner {}: {err:#}", e.version),
        }
    }
    let keep: Vec<PathBuf> = list.iter().filter_map(|e| e.file_id.as_deref().map(|f| image_path(paths, f))).collect();
    if let Ok(mut rd) = tokio::fs::read_dir(&d).await {
        while let Ok(Some(f)) = rd.next_entry().await {
            let p = f.path();
            if p.extension().is_some_and(|x| x == "img") && !keep.contains(&p) { let _ = tokio::fs::remove_file(p).await; }
        }
    }
    tokio::fs::write(d.join("list.json"), serde_json::to_vec_pretty(&list)?).await?;
    Ok(list)
}

/// Checks a version key the way the server does.
pub fn valid_version(v: &str) -> Result<()> {
    if nums(v).is_none() { bail!("a version is two or three numbers, like 1.21 or 1.21.11"); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn e(v: &str, img: bool) -> Entry { Entry { version: v.into(), title: v.into(), file_id: img.then(|| format!("id-{v}")) } }

    #[test]
    fn picks_the_release_line() {
        let l = vec![e("1.21", true), e("1.21.11", true), e("1.8", true), e("26.2", true), e("26.1", false), e("1.20", true)];
        let p = |mc| pick(&l, mc).map(|e| e.version.as_str());
        assert_eq!(p("1.21"), Some("1.21"));
        assert_eq!(p("1.21.4"), Some("1.21"));
        assert_eq!(p("1.21.11"), Some("1.21.11"));
        assert_eq!(p("1.8.9"), Some("1.8"));
        assert_eq!(p("1.20.1"), Some("1.20"));
        assert_eq!(p("26.2.1"), Some("26.2"));
        assert_eq!(p("26.1"), None, "entries without an image are skipped");
        assert_eq!(p("1.13"), None);
        assert_eq!(p("1.7.10"), None);
        assert_eq!(p("26w14a"), None);
        assert!(valid_version("1.21.11").is_ok() && valid_version("1.21a").is_err() && valid_version("1").is_err());
    }
}
