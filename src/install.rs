use crate::{download::*, manifest::*, paths::Paths};
use anyhow::{Context, Result};
use serde::Deserialize;
use std::{collections::HashMap, path::Path};

#[derive(Deserialize)]
struct AssetIndex {
    objects: HashMap<String, AssetObj>,
}
#[derive(Deserialize)]
struct AssetObj {
    hash: String,
    size: u64,
}

/// Downloads a vanilla version's json from Mojang, then everything it needs.
pub async fn install_version(paths: &Paths, http: &reqwest::Client, id: &str, verify: bool) -> Result<VersionMeta> {
    let manifest = fetch_manifest(paths, http).await?;
    let entry = manifest.versions.iter().find(|v| v.id == id).with_context(|| format!("unknown Minecraft version '{id}'"))?;
    let json_path = paths.version_dir(id).join(format!("{id}.json"));
    download_all(http, vec![Job { url: entry.url.clone(), dest: json_path, sha1: entry.sha1.clone(), size: None }], verify, "metadata").await?;
    finalize(paths, http, id, verify).await
}

/// Given an installed version json (vanilla or loader profile): fetch jar, libraries, natives, assets.
pub async fn finalize(paths: &Paths, http: &reqwest::Client, id: &str, verify: bool) -> Result<VersionMeta> {
    let meta = resolve(paths, id)?;
    let jar_dir = paths.version_dir(&meta.jar_id);

    let mut jobs = vec![Job {
        url: meta.downloads.client.url.clone(),
        dest: jar_dir.join(format!("{}.jar", meta.jar_id)),
        sha1: Some(meta.downloads.client.sha1.clone()),
        size: Some(meta.downloads.client.size),
    }];
    let mut native_jars = vec![];
    for lib in meta.libraries.iter().filter(|l| l.allowed()) {
        for a in lib.artifact().into_iter().chain(lib.native_artifact()) {
            if a.url.is_empty() { continue; } // placed by a loader installer
            jobs.push(Job { url: a.url, dest: paths.libraries().join(&a.path), sha1: a.sha1, size: a.size });
        }
        if let Some(a) = lib.native_artifact() { native_jars.push(paths.libraries().join(&a.path)); }
    }
    let idx_path = paths.assets().join("indexes").join(format!("{}.json", meta.asset_index.id));
    jobs.push(Job {
        url: meta.asset_index.url.clone(),
        dest: idx_path.clone(),
        sha1: Some(meta.asset_index.sha1.clone()),
        size: Some(meta.asset_index.size),
    });
    download_all(http, jobs, verify, "libraries").await?;

    let index: AssetIndex = serde_json::from_slice(&tokio::fs::read(&idx_path).await?)?;
    let objects = paths.assets().join("objects");
    let jobs = index
        .objects
        .values()
        .map(|o| Job {
            url: format!("https://resources.download.minecraft.net/{}/{}", &o.hash[..2], o.hash),
            dest: objects.join(&o.hash[..2]).join(&o.hash),
            sha1: Some(o.hash.clone()),
            size: Some(o.size),
        })
        .collect();
    download_all(http, jobs, verify, "assets").await?;

    if !native_jars.is_empty() {
        let dest = jar_dir.join("natives");
        tokio::task::spawn_blocking(move || -> Result<()> {
            for j in native_jars { extract_natives(&j, &dest)?; }
            Ok(())
        })
        .await??;
    }
    Ok(meta)
}

fn extract_natives(jar: &Path, dest: &Path) -> Result<()> {
    std::fs::create_dir_all(dest)?;
    let mut zip = zip::ZipArchive::new(std::fs::File::open(jar)?)?;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let skip = f.is_dir() || f.name().starts_with("META-INF");
        if skip { continue; }
        let Some(rel) = f.enclosed_name() else { continue };
        let out = dest.join(rel);
        if let Some(p) = out.parent() { std::fs::create_dir_all(p)?; }
        std::io::copy(&mut f, &mut std::fs::File::create(out)?)?;
    }
    Ok(())
}
