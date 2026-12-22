//! The STClient Social mod: chat with STClient friends inside Minecraft (Fabric and Quilt).
//!
//! The jars are published with each launcher release and listed in its signed manifest
//! (`os: "mod"`, `arch: <Minecraft versions>`), so they get the same signature + SHA-256 checks as
//! launcher updates. Before a Fabric/Quilt instance starts, the matching jar is put into its mods
//! folder (and removed again when the setting is off).
use crate::{instance::Instance, paths::Paths, updater};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

/// Every mod jar's file name starts with this.
pub const PREFIX: &str = "stclient-social-mc";

/// (lowest, highest Minecraft version, jar label). Matches mod/versions/*/gradle.properties.
const RANGES: &[(&str, &str, &str)] = &[
    ("1.14.4", "1.15.2", "1.14.4-1.15.2"),
    ("1.16", "1.16.5", "1.16-1.16.5"),
    ("1.17", "1.18.2", "1.17-1.18.2"),
    ("1.19", "1.19.2", "1.19-1.19.2"),
    ("1.19.3", "1.19.4", "1.19.3-1.19.4"),
    ("1.20", "1.20.1", "1.20-1.20.1"),
    ("1.20.2", "1.20.4", "1.20.2-1.20.4"),
    ("1.20.5", "1.20.6", "1.20.5-1.20.6"),
    ("1.21", "1.21.1", "1.21-1.21.1"),
    ("1.21.2", "1.21.4", "1.21.2-1.21.4"),
    ("1.21.5", "1.21.5", "1.21.5"),
    ("1.21.6", "1.21.8", "1.21.6-1.21.8"),
    ("1.21.9", "1.21.11", "1.21.9-1.21.11"),
    ("26.1", "26.1.99", "26.1"),
    ("26.2", "26.2.99", "26.2"),
    ("26.3", "26.3.99", "26.3"),
    ("26.4", "26.4.99", "26.4"),
];

/// "1.20.1" -> [1, 20, 1, 0]; None for snapshots and other non-release names.
fn parts(v: &str) -> Option<[u32; 4]> {
    let mut out = [0u32; 4];
    let mut n = 0;
    for p in v.split('.') {
        if n == 4 { return None; }
        out[n] = p.parse().ok()?;
        n += 1;
    }
    (n >= 2).then_some(out)
}

/// The jar label for a Minecraft version, if the mod supports it.
pub fn label_for(mc: &str) -> Option<&'static str> {
    let v = parts(mc)?;
    RANGES.iter().find(|(lo, hi, _)| parts(lo).is_some_and(|l| v >= l) && parts(hi).is_some_and(|h| v <= h)).map(|r| r.2)
}

/// Fabric and Quilt load it; other loaders and vanilla don't.
pub fn supported(inst: &Instance) -> bool {
    inst.loader.as_ref().is_some_and(|l| matches!(l.kind.as_str(), "fabric" | "quilt")) && label_for(&inst.mc_version).is_some()
}

fn mods_dir(paths: &Paths, inst: &Instance) -> PathBuf { inst.game_dir(paths).join("mods") }

/// True for a Social mod jar file name. The launcher adds the mod by itself at every launch, so it is
/// never listed with the instance's mods, exported, published or migrated.
pub fn is_ours(file_name: &str) -> bool {
    file_name.starts_with(PREFIX) && (file_name.ends_with(".jar") || file_name.ends_with(".jar.disabled"))
}

/// True for the Social mod jar at a path relative to an instance or game folder (".../mods/<jar>").
pub fn is_ours_rel(rel: &Path) -> bool {
    rel.parent().and_then(|p| p.file_name()).is_some_and(|d| d == "mods")
        && rel.file_name().and_then(|n| n.to_str()).is_some_and(is_ours)
}

fn ours(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(is_ours))
        .collect()
}

/// Takes the mod out of an instance (setting turned off).
pub fn remove(paths: &Paths, inst: &Instance) {
    for p in ours(&mods_dir(paths, inst)) { let _ = std::fs::remove_file(p); }
}

/// One folder per launcher version: each launcher release has its own signed mod list, so a list
/// saved by an older launcher must never be used after an update.
fn cache_dir(paths: &Paths) -> PathBuf { paths.cache().join("social-mod").join(updater::CURRENT) }

/// Removes what older launcher versions saved (their lists and jars).
fn clean_old_caches(paths: &Paths) {
    let root = paths.cache().join("social-mod");
    for e in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        if e.file_name() == updater::CURRENT { continue; }
        let p = e.path();
        let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
    }
}

/// The signed manifest of this launcher's own release (cached for 6 hours, verified every time).
async fn manifest(paths: &Paths, http: &reqwest::Client) -> Result<updater::Manifest> {
    clean_old_caches(paths);
    let dir = cache_dir(paths);
    let (mf, sf) = (dir.join(updater::MANIFEST), dir.join(format!("{}.sig", updater::MANIFEST)));
    let fresh = std::fs::metadata(&mf).and_then(|m| m.modified()).ok()
        .and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() < 6 * 3600);
    if !fresh {
        let base = format!("https://github.com/{}/releases/download/v{}", updater::repo_of(paths), updater::CURRENT);
        let fetched = async {
            let m = http.get(format!("{base}/{}", updater::MANIFEST)).send().await?.error_for_status()?.bytes().await?;
            let s = http.get(format!("{base}/{}.sig", updater::MANIFEST)).send().await?.error_for_status()?.text().await?;
            updater::verify_manifest(&m, &s)?;
            std::fs::create_dir_all(&dir)?;
            std::fs::write(&mf, &m)?;
            std::fs::write(&sf, s.as_bytes())?;
            anyhow::Ok(())
        }.await;
        if let Err(e) = fetched {
            if !mf.exists() { return Err(e.context("could not get the STClient Social mod list")); }
            eprintln!("STClient Social: using the saved mod list ({e:#})");
        }
    }
    let bytes = std::fs::read(&mf)?;
    let sig = std::fs::read_to_string(&sf)?;
    let m = updater::verify_manifest(&bytes, &sig)?;
    if m.version.trim_start_matches('v') != updater::CURRENT { bail!("the saved STClient Social mod list is for STClient {}, not {}", m.version, updater::CURRENT); }
    Ok(m)
}

/// Puts the right STClient Social jar into a Fabric/Quilt instance. Returns the jar's path, or None
/// when the instance can't use it. Errors never stop the game from starting.
pub async fn ensure(paths: &Paths, http: &reqwest::Client, inst: &Instance) -> Result<Option<PathBuf>> {
    if !supported(inst) { return Ok(None); }
    let label = label_for(&inst.mc_version).context("unsupported version")?;
    let m = manifest(paths, http).await?;
    let asset = m.assets.iter().find(|a| a.os == "mod" && a.arch == label)
        .with_context(|| format!("this STClient release has no Social mod for Minecraft {}", inst.mc_version))?;
    if !asset.name.starts_with(PREFIX) || !asset.name.ends_with(".jar") || asset.name.contains(['/', '\\']) { bail!("bad mod file name in the manifest"); }
    if !asset.url.starts_with("https://") { bail!("refusing a non-HTTPS download URL"); }
    let cached = cache_dir(paths).join(&asset.name);
    if !(cached.exists() && updater::sha256_of(&cached)? == asset.sha256) {
        let bytes = http.get(&asset.url).send().await?.error_for_status()?.bytes().await?;
        let part = cached.with_extension("part");
        std::fs::create_dir_all(cache_dir(paths))?;
        std::fs::write(&part, &bytes)?;
        if updater::sha256_of(&part)? != asset.sha256 {
            let _ = std::fs::remove_file(&part);
            bail!("the downloaded STClient Social mod does not match the signed release");
        }
        std::fs::rename(&part, &cached)?;
    }
    let dir = mods_dir(paths, inst);
    std::fs::create_dir_all(&dir)?;
    let target = dir.join(&asset.name);
    for old in ours(&dir) { if old != target { let _ = std::fs::remove_file(old); } }
    if !(target.exists() && updater::sha256_of(&target)? == asset.sha256) { std::fs::copy(&cached, &target)?; }
    Ok(Some(target))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions_map_to_the_right_jar() {
        assert_eq!(label_for("1.14.4"), Some("1.14.4-1.15.2"));
        assert_eq!(label_for("1.14.3"), None);
        assert_eq!(label_for("1.16"), Some("1.16-1.16.5"));
        assert_eq!(label_for("1.19.3"), Some("1.19.3-1.19.4"));
        assert_eq!(label_for("1.20"), Some("1.20-1.20.1"));
        assert_eq!(label_for("1.20.6"), Some("1.20.5-1.20.6"));
        assert_eq!(label_for("1.21"), Some("1.21-1.21.1"));
        assert_eq!(label_for("1.21.5"), Some("1.21.5"));
        assert_eq!(label_for("1.21.10"), Some("1.21.9-1.21.11"));
        assert_eq!(label_for("26.4.1"), Some("26.4"));
        assert_eq!(label_for("26.3"), Some("26.3"));
        assert_eq!(label_for("26.2"), Some("26.2"));
        assert_eq!(label_for("26.1.2"), Some("26.1"));
        assert_eq!(label_for("26.5"), None);
        assert_eq!(label_for("25w14a"), None);
    }

    #[test]
    fn the_mod_is_never_listed_with_the_instance_mods() {
        assert!(is_ours("stclient-social-mc1.21.9-1.21.11-1.0.1.jar") && is_ours("stclient-social-mc26.4-1.0.1.jar.disabled"));
        assert!(!is_ours("sodium-0.6.0.jar") && !is_ours("stclient-social-mc26.4-1.0.1.txt"));
        assert!(is_ours_rel(Path::new("game/mods/stclient-social-mc26.4-1.0.1.jar")));
        assert!(!is_ours_rel(Path::new("game/config/stclient-social-mc26.4-1.0.1.jar")));
        let root = std::env::temp_dir().join(format!("stclient-socialmod-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = Paths { root: root.clone() };
        let inst = Instance::create(&paths, "T", "1.21.11", 2048).unwrap();
        let mods = inst.game_dir(&paths).join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        for f in ["sodium.jar", "stclient-social-mc1.21.9-1.21.11-1.0.1.jar", "stclient-social-mc1.21.9-1.21.11-1.0.0.jar.disabled"] { std::fs::write(mods.join(f), "x").unwrap(); }
        assert_eq!(crate::mods::list_installed(&paths, &inst, crate::mods::Kind::Mod), vec!["sodium.jar".to_string()]);
        assert_eq!(crate::migrate::scan_mods(&mods).len(), 1);
        remove(&paths, &inst);
        assert_eq!(std::fs::read_dir(&mods).unwrap().count(), 1, "remove() takes out every copy, disabled ones too");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn mod_list_cache_is_per_launcher_version() {
        let root = std::env::temp_dir().join(format!("stclient-socialcache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = Paths { root: root.clone() };
        let old = paths.cache().join("social-mod");
        std::fs::create_dir_all(old.join("0.11.0")).unwrap();
        std::fs::write(old.join(updater::MANIFEST), "old list").unwrap();
        std::fs::write(old.join("stclient-social-mc26.4-1.0.0.jar"), "old jar").unwrap();
        std::fs::create_dir_all(cache_dir(&paths)).unwrap();
        assert!(cache_dir(&paths).ends_with(updater::CURRENT));
        clean_old_caches(&paths);
        let left: Vec<_> = std::fs::read_dir(&old).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        assert_eq!(left, vec![updater::CURRENT.to_string()], "lists and jars saved by older launchers are removed");
        let _ = std::fs::remove_dir_all(&root);
    }
}
