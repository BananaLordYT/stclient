//! Manual instance backups: a ZIP of the whole instance under backups/<instance>/, restorable later.
use crate::{instance::Instance, paths::Paths};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Backup {
    pub path: PathBuf,
    pub created: u64, // unix seconds
    pub size: u64,
    pub note: String,
}

pub fn dir(paths: &Paths, inst: &str) -> PathBuf { paths.root.join("backups").join(inst) }

fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

/// Backs up the whole instance (worlds, mods, configs, settings). Logs and crash reports are skipped.
pub fn create(paths: &Paths, inst: &str, note: &str) -> Result<Backup> {
    let i = Instance::load(paths, inst)?;
    let root = Instance::dir(paths, &i.name);
    let skip = |r: &Path| {
        let s = r.to_string_lossy().replace('\\', "/");
        s == "game/logs" || s == "game/crash-reports" || s.ends_with(".part") || s == "last-launch.log"
    };
    let files = crate::archive::list_files(&root, &skip)?;
    let total: u64 = files.iter().map(|f| f.1).sum();
    let d = dir(paths, &i.name);
    std::fs::create_dir_all(&d)?;
    let t = now();
    let clean: String = note.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).take(40).collect();
    let name = if clean.trim().is_empty() { format!("{t}.zip") } else { format!("{t} {}.zip", clean.trim()) };
    let out = d.join(name);
    let task = crate::progress::start(format!("Backing up {}", i.name), total);
    crate::archive::write_zip(&root, &files, &out, Some(&task))?;
    let size = std::fs::metadata(&out)?.len();
    Ok(Backup { path: out, created: t, size, note: clean.trim().to_string() })
}

pub fn list(paths: &Paths, inst: &str) -> Vec<Backup> {
    let mut v: Vec<Backup> = std::fs::read_dir(dir(paths, inst)).into_iter().flatten().flatten().filter_map(|e| {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("zip") { return None; }
        let stem = p.file_stem()?.to_str()?.to_string();
        let (ts, note) = stem.split_once(' ').unwrap_or((&stem, ""));
        Some(Backup { created: ts.parse().ok()?, size: e.metadata().ok()?.len(), note: note.to_string(), path: p })
    }).collect();
    v.sort_by(|a, b| b.created.cmp(&a.created));
    v
}

/// Replaces the instance with the backup. The current state is moved aside first and put back on failure.
pub fn restore(paths: &Paths, inst: &str, backup: &Path) -> Result<()> {
    if !backup.starts_with(dir(paths, inst)) { bail!("that backup does not belong to '{inst}'"); }
    let root = Instance::dir(paths, inst);
    let aside = paths.instances().join(format!(".restore-{inst}-{}", now()));
    if root.exists() { std::fs::rename(&root, &aside).context("could not move the current instance aside (is the game running?)")?; }
    let task = crate::progress::start(format!("Restoring {inst}"), 0);
    match crate::archive::extract(backup, &root, 64 << 30, |_| true, Some(&task)) {
        Ok(_) => {
            // the instance keeps its current name even if the backup was made under another one
            if let Ok(mut i) = Instance::load(paths, inst) { i.name = inst.to_string(); let _ = i.save(paths); }
            let _ = std::fs::remove_dir_all(&aside);
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&root);
            if aside.exists() { let _ = std::fs::rename(&aside, &root); }
            Err(e.context("restore failed; the instance was left unchanged"))
        }
    }
}

pub fn delete(paths: &Paths, inst: &str, backup: &Path) -> Result<()> {
    if !backup.starts_with(dir(paths, inst)) { bail!("that backup does not belong to '{inst}'"); }
    std::fs::remove_file(backup)?;
    Ok(())
}
