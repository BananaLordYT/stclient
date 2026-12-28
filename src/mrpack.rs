//! Imports a Modrinth modpack (.mrpack) as a new instance: Minecraft, the mod loader, every file in
//! the pack's index (downloaded from allowed hosts and checked against its SHA-1) and the overrides.
//! Files the pack marks as server-only are skipped. Nothing outside the new instance is written.
use crate::{
    archive,
    download::{download_all, Job},
    install,
    instance::Instance,
    library::{allowed_rel, url_allowed},
    loader::{self, LoaderKind},
    paths::Paths,
};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::path::Path;

/// What the pack's index says: (name, Minecraft version, loader + version).
pub fn read_index(v: &Value) -> Result<(String, String, Option<(LoaderKind, String)>)> {
    if v["game"].as_str() != Some("minecraft") { bail!("this modpack is not for Minecraft"); }
    let deps = &v["dependencies"];
    let mc = deps["minecraft"].as_str().context("the modpack does not say which Minecraft version it needs")?.to_string();
    let loader = [("fabric-loader", LoaderKind::Fabric), ("quilt-loader", LoaderKind::Quilt), ("neoforge", LoaderKind::Neoforge), ("forge", LoaderKind::Forge)]
        .into_iter().find_map(|(k, kind)| deps[k].as_str().map(|ver| (kind, ver.to_string())));
    Ok((v["name"].as_str().unwrap_or("Modpack").to_string(), mc, loader))
}

/// The files to download: (relative path, url, sha1, size). Unsafe paths, blocked file types,
/// server-only files and hosts outside the .mrpack allow-list are left out and reported.
pub fn files(v: &Value) -> (Vec<(String, String, Option<String>, Option<u64>)>, Vec<String>) {
    let (mut ok, mut skipped) = (vec![], vec![]);
    for f in v["files"].as_array().into_iter().flatten() {
        let path = f["path"].as_str().unwrap_or("");
        if f["env"]["client"] == "unsupported" { continue; }
        let Some(rel) = archive::safe_rel(path).filter(|r| allowed_rel(r)) else { skipped.push(format!("{path}: not allowed")); continue };
        let Some(url) = f["downloads"].as_array().into_iter().flatten().filter_map(|u| u.as_str()).find(|u| url_allowed(u)) else {
            skipped.push(format!("{path}: no download from an allowed site")); continue
        };
        ok.push((rel.to_string_lossy().replace('\\', "/"), url.to_string(), f["hashes"]["sha1"].as_str().map(String::from), f["fileSize"].as_u64()));
    }
    (ok, skipped)
}

/// Imports `file` as instance `name`. Returns the instance and warnings (files that were skipped).
pub async fn import(paths: &Paths, http: &reqwest::Client, file: &Path, name: &str) -> Result<(Instance, Vec<String>)> {
    let tmp = paths.scratch("mrpack");
    let mut created = None;
    let res = import_from(paths, http, file, name, &tmp, &mut created).await;
    let _ = std::fs::remove_dir_all(&tmp);
    // only what this import made is removed, never another instance with that name
    if let (Err(_), Some(n)) = (&res, created) { let _ = Instance::delete(paths, &n); }
    res
}

async fn import_from(paths: &Paths, http: &reqwest::Client, file: &Path, name: &str, tmp: &Path, created: &mut Option<String>) -> Result<(Instance, Vec<String>)> {
    {
        let task = crate::progress::start(format!("Unpacking {}", file.file_name().unwrap_or_default().to_string_lossy()), 0);
        let (f, t) = (file.to_path_buf(), tmp.to_path_buf());
        tokio::task::spawn_blocking(move || archive::extract(&f, &t, 4 << 30, |_| true, Some(&task))).await??;
    }
    let idx: Value = serde_json::from_slice(&std::fs::read(tmp.join("modrinth.index.json")).context("not a Modrinth modpack (no modrinth.index.json)")?)
        .context("the modpack index is damaged")?;
    let (_, mc, loader) = read_index(&idx)?;
    let (list, mut warnings) = files(&idx);
    // overrides, then client-only overrides on top
    let bundled: Vec<_> = ["overrides", "client-overrides"].iter().map(|d| tmp.join(d)).filter(|d| d.is_dir()).collect();

    // the name may have been taken while unpacking
    let mut inst = Instance::create(paths, &Instance::unique_name(paths, name), &mc, 4096)?;
    *created = Some(inst.name.clone());
    install::install_version(paths, http, &mc, false).await?;
    if let Some((kind, ver)) = &loader {
        inst.loader = Some(loader::install_loader(paths, http, *kind, &mc, Some(ver), None).await
            .with_context(|| format!("installing {} {ver}", kind.as_str()))?);
    }
    inst.imported_from = Some(format!("Modrinth modpack: {}", file.display()));
    inst.save(paths)?;
    let game = inst.game_dir(paths);

    let jobs: Vec<Job> = list.into_iter().map(|(rel, url, sha1, size)| Job { url, dest: game.join(rel), sha1, size }).collect();
    download_all(http, jobs, true, "Downloading modpack files").await?;

    for src in &bundled { copy_bundled(src, &game, &mut warnings)?; }
    Ok((inst, warnings))
}

/// Copies the files the pack carries itself. A folder that cannot be read is an error: a pack
/// without its own mods and settings does not start.
fn copy_bundled(src: &Path, game: &Path, warnings: &mut Vec<String>) -> Result<()> {
    for (rel, _) in archive::list_files(src, &|_| false).context("reading the files inside the modpack")? {
        if !allowed_rel(&rel) { warnings.push(format!("{}: not allowed", rel.display())); continue; }
        let to = game.join(&rel);
        if let Some(p) = to.parent() { std::fs::create_dir_all(p)?; }
        std::fs::copy(src.join(&rel), &to).with_context(|| format!("copying {}", rel.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_the_index() {
        let v = json!({"formatVersion": 1, "game": "minecraft", "name": "Pack",
            "dependencies": {"minecraft": "1.20.1", "fabric-loader": "0.15.11"},
            "files": [
                {"path": "mods/sodium.jar", "hashes": {"sha1": "ab"}, "downloads": ["https://cdn.modrinth.com/data/x/sodium.jar"], "fileSize": 5},
                {"path": "mods/server.jar", "env": {"client": "unsupported", "server": "required"}, "downloads": ["https://cdn.modrinth.com/s.jar"]},
                {"path": "../evil.jar", "downloads": ["https://cdn.modrinth.com/e.jar"]},
                {"path": "mods/x.jar", "downloads": ["https://evil.example/x.jar"]},
                {"path": "config/run.sh", "downloads": ["https://cdn.modrinth.com/r.sh"]}
            ]});
        let (name, mc, loader) = read_index(&v).unwrap();
        assert_eq!((name.as_str(), mc.as_str()), ("Pack", "1.20.1"));
        assert!(matches!(loader, Some((LoaderKind::Fabric, ref v)) if v == "0.15.11"));
        let (ok, skipped) = files(&v);
        assert_eq!(ok.len(), 1);
        assert_eq!(ok[0].0, "mods/sodium.jar");
        assert_eq!(skipped.len(), 3, "{skipped:?}");
        assert!(read_index(&json!({"game": "minecraft", "dependencies": {}})).is_err());
        assert!(read_index(&json!({"game": "other"})).is_err());
        let neo = read_index(&json!({"game": "minecraft", "dependencies": {"minecraft": "1.21.1", "neoforge": "21.1.77"}})).unwrap();
        assert!(matches!(neo.2, Some((LoaderKind::Neoforge, _))));
    }

    fn scratch_paths(what: &str) -> Paths {
        let root = std::env::temp_dir().join(format!("stclient-mrpack-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        Paths { root }
    }

    #[test]
    fn copies_the_packs_own_files() {
        let p = scratch_paths("own");
        let (src, game) = (p.root.join("overrides"), p.root.join("game"));
        for f in ["mods/CTM-1.18.2-1.1.5+5.jar", "config/a/b.toml", "config/run.sh"] {
            std::fs::create_dir_all(src.join(f).parent().unwrap()).unwrap();
            std::fs::write(src.join(f), f).unwrap();
        }
        let mut w = vec![];
        copy_bundled(&src, &game, &mut w).unwrap();
        assert!(game.join("mods/CTM-1.18.2-1.1.5+5.jar").is_file() && game.join("config/a/b.toml").is_file());
        assert!(!game.join("config/run.sh").exists());
        assert_eq!(w.len(), 1, "{w:?}");
        std::fs::remove_dir_all(&src).unwrap();
        assert!(copy_bundled(&src, &game, &mut w).is_err(), "a vanished folder must not pass silently");
        assert_ne!(p.scratch("mrpack"), p.scratch("mrpack"), "two imports never share a folder");
        let _ = std::fs::remove_dir_all(&p.root);
    }

    #[tokio::test]
    async fn a_failed_import_leaves_other_instances_alone() {
        let p = scratch_paths("keep");
        Instance::create(&p, "Pack", "1.18.2", 2048).unwrap();
        let bad = p.root.join("bad.mrpack");
        std::fs::write(&bad, "not a zip").unwrap();
        assert!(import(&p, &reqwest::Client::new(), &bad, "Pack").await.is_err());
        assert!(Instance::load(&p, "Pack").is_ok());
        let _ = std::fs::remove_dir_all(&p.root);
    }

    /// Imports a real pack twice at the same time: STCLIENT_TEST_PACK=<file> STCLIENT_DATA_DIR=<empty folder>.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn live_two_imports_at_once() {
        std::env::var_os("STCLIENT_DATA_DIR").expect("set STCLIENT_DATA_DIR to an empty folder");
        let (p, h) = (Paths::new().unwrap(), reqwest::Client::new());
        let f = std::path::PathBuf::from(std::env::var_os("STCLIENT_TEST_PACK").expect("set STCLIENT_TEST_PACK"));
        let (a, b) = tokio::join!(import(&p, &h, &f, "T"), import(&p, &h, &f, "T"));
        let (a, b) = (a.unwrap(), b.unwrap());
        assert_ne!(a.0.name, b.0.name);
        let list = |i: &Instance| archive::list_files(&i.game_dir(&p), &|_| false).unwrap();
        println!("{} files each; skipped: {:?}", list(&a.0).len(), a.1);
        assert_eq!(list(&a.0), list(&b.0));
    }
}
