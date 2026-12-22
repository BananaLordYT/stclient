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
    let tmp = paths.cache().join(format!("mrpack-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let res = import_from(paths, http, file, name, &tmp).await;
    let _ = std::fs::remove_dir_all(&tmp);
    if res.is_err() && Instance::dir(paths, name).exists() { let _ = Instance::delete(paths, name); }
    res
}

async fn import_from(paths: &Paths, http: &reqwest::Client, file: &Path, name: &str, tmp: &Path) -> Result<(Instance, Vec<String>)> {
    {
        let task = crate::progress::start(format!("Unpacking {}", file.file_name().unwrap_or_default().to_string_lossy()), 0);
        let (f, t) = (file.to_path_buf(), tmp.to_path_buf());
        tokio::task::spawn_blocking(move || archive::extract(&f, &t, 4 << 30, |_| true, Some(&task))).await??;
    }
    let idx: Value = serde_json::from_slice(&std::fs::read(tmp.join("modrinth.index.json")).context("not a Modrinth modpack (no modrinth.index.json)")?)
        .context("the modpack index is damaged")?;
    let (_, mc, loader) = read_index(&idx)?;
    let (list, mut warnings) = files(&idx);

    let mut inst = Instance::create(paths, name, &mc, 4096)?;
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

    // overrides, then client-only overrides on top
    for dir in ["overrides", "client-overrides"] {
        let src = tmp.join(dir);
        if !src.is_dir() { continue; }
        for e in walkdir(&src) {
            let rel = e.strip_prefix(&src)?;
            if !allowed_rel(rel) { warnings.push(format!("{}: not allowed", rel.display())); continue; }
            let to = game.join(rel);
            if let Some(p) = to.parent() { std::fs::create_dir_all(p)?; }
            std::fs::copy(&e, &to).with_context(|| format!("copying {}", rel.display()))?;
        }
    }
    Ok((inst, warnings))
}

fn walkdir(d: &Path) -> Vec<std::path::PathBuf> {
    let mut out = vec![];
    let mut stack = vec![d.to_path_buf()];
    while let Some(p) = stack.pop() {
        for e in std::fs::read_dir(&p).into_iter().flatten().flatten() {
            let path = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(path),
                Ok(t) if t.is_file() => out.push(path),
                _ => {} // links are not followed
            }
        }
    }
    out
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
}
