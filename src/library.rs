//! Library: community instances and modpacks.
//!
//! A Library entry is the Minecraft version + loader, a list of projects that can be fetched from
//! Modrinth/CurseForge/Modrinth CDN (not re-uploaded), and the instance's complete remaining files
//! (configs, resource packs, worlds, local mods ...) stored in B2 as verified ZIP parts of <= 50 MB.
use crate::{
    archive,
    community::Community,
    download::{download_all, Job},
    install,
    instance::{InstalledMod, Instance},
    loader::{self, LoaderKind},
    mods::{self, Kind, Source},
    paths::Paths,
};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Same list the server enforces for "instance" uploads (supabase/functions/_shared/lib.ts).
pub const DENY_ROOTS: [&str; 9] = ["versions", "libraries", "assets", "natives", "logs", "crash-reports", ".fabric", ".mixin.out", "instance.json"];
const DENY_EXT: [&str; 12] = ["exe", "dll", "so", "dylib", "sh", "bat", "cmd", "ps1", "vbs", "msi", "scr", "com"];
/// Mod files may come from these hosts when listed in a modpack index (as in the .mrpack spec).
const URL_HOSTS: [&str; 5] = ["cdn.modrinth.com", "github.com", "raw.githubusercontent.com", "gitlab.com", "edge.forgecdn.net"];

fn folder_for(kind: &str) -> &'static str {
    match kind { "resourcepack" => "resourcepacks", "shader" => "shaderpacks", _ => "mods" }
}

pub fn allowed_rel(rel: &Path) -> bool {
    let root = rel.components().next().map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let ext = rel.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
    !DENY_ROOTS.contains(&root.as_str()) && !DENY_EXT.contains(&ext.as_str()) && !rel.to_string_lossy().ends_with(".part")
}

/// What the creator picked to publish.
pub enum PublishSource {
    /// One of the user's STClient instances.
    Instance(String),
    /// Any instance/modpack folder (its game files).
    Folder(PathBuf),
    /// A modpack archive: .zip (folder ZIP or CurseForge/overrides layout) or .mrpack.
    Archive(PathBuf),
}

pub struct PublishMeta {
    pub name: String,
    pub description: String,
    pub mc_version: String,
    pub loader: Option<String>,
    pub loader_version: Option<String>,
    pub banner_image: Option<PathBuf>,
    pub banner_color: Option<String>,
    /// Publish into Default (admins only; the server checks).
    pub is_default: bool,
}

/// Turns a modpack archive into a folder of game files + a project list. Returns (folder, url mods).
fn unpack_modpack(paths: &Paths, archive_path: &Path) -> Result<(PathBuf, Vec<Value>)> {
    let tmp = paths.cache().join(format!("publish-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let task = crate::progress::start("Reading modpack", 0);
    archive::extract(archive_path, &tmp, 4 << 30, |_| true, Some(&task))?;
    let mut list = vec![];
    if let Ok(b) = std::fs::read(tmp.join("modrinth.index.json")) {
        let idx: Value = serde_json::from_slice(&b).context("bad modrinth.index.json")?;
        for f in idx["files"].as_array().into_iter().flatten() {
            if f["env"]["client"] == "unsupported" { continue; }
            let path = f["path"].as_str().unwrap_or("");
            let url = f["downloads"][0].as_str().unwrap_or("");
            if archive::safe_rel(path).is_none() || url.is_empty() { continue; }
            list.push(json!({"source": "url", "id": url, "path": path, "sha1": f["hashes"]["sha1"], "kind": "mod",
                             "name": Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()}));
        }
    }
    let root = if tmp.join("overrides").is_dir() { tmp.join("overrides") } else { tmp.clone() };
    Ok((root, list))
}

/// Publishes a complete instance or modpack. Uploads become public immediately.
pub async fn publish_full(paths: &Paths, c: &mut Community, src: PublishSource, meta: PublishMeta) -> Result<String> {
    if meta.name.trim().len() < 3 { bail!("the name must be at least 3 characters"); }
    if meta.mc_version.trim().is_empty() { bail!("choose the Minecraft version"); }
    let mut mods_list: Vec<Value> = vec![];
    let mut skip_names: Vec<PathBuf> = vec![];
    let mut cleanup: Option<PathBuf> = None;
    let root = match &src {
        PublishSource::Instance(n) => {
            let inst = Instance::load(paths, n)?;
            // projects installed from Modrinth/CurseForge are referenced, not re-uploaded
            for m in inst.installed.iter().filter(|m| m.enabled && (m.source == "modrinth" || m.source == "curseforge")) {
                mods_list.push(json!({"source": m.source, "id": m.id, "kind": m.kind, "name": m.name}));
                skip_names.push(Path::new(folder_for(&m.kind)).join(&m.name));
            }
            inst.game_dir(paths)
        }
        PublishSource::Folder(d) => {
            if !d.is_dir() { bail!("{} is not a folder", d.display()); }
            [".minecraft", "minecraft"].iter().map(|g| d.join(g)).find(|g| g.is_dir()).unwrap_or_else(|| d.clone())
        }
        PublishSource::Archive(z) => {
            let (r, list) = unpack_modpack(paths, z)?;
            mods_list = list;
            cleanup = Some(paths.cache().join(format!("publish-{}", std::process::id())));
            r
        }
    };
    let res = async {
        let skip = |r: &Path| !allowed_rel(r) || skip_names.iter().any(|s| s == r) || crate::social_mod::is_ours_rel(r);
        let files = archive::list_files(&root, &skip)?;
        let parts = archive::plan_parts(files)?;
        if parts.len() > 40 { bail!("this instance is too large to publish ({} parts of 46 MB; the limit is 40)", parts.len()); }
        let work = paths.cache().join(format!("parts-{}", std::process::id()));
        std::fs::create_dir_all(&work)?;
        let mut ids = vec![];
        let n = parts.len();
        for (i, p) in parts.iter().enumerate() {
            let zip = work.join(format!("part{:02}.zip", i + 1));
            {
                let task = crate::progress::start(format!("Packing part {}/{n}", i + 1), 0);
                archive::write_zip(&root, p, &zip, Some(&task))?;
            }
            let id = c.upload_file("instance", &zip, json!({})).await.with_context(|| format!("part {}/{n}", i + 1));
            let _ = std::fs::remove_file(&zip);
            ids.push(id?);
        }
        let _ = std::fs::remove_dir_all(&work);
        let banner_id = match &meta.banner_image {
            Some(img) => Some(c.upload_file("banner", img, json!({})).await.context("banner upload")?),
            None => None,
        };
        c.library_create_full(meta.name.trim(), meta.description.trim(), meta.mc_version.trim(), meta.loader.as_deref(),
            meta.loader_version.as_deref(), mods_list.clone(), ids, banner_id, meta.banner_color.clone(), meta.is_default).await
    }.await;
    if let Some(d) = cleanup { let _ = std::fs::remove_dir_all(d); }
    res
}

/// Publishes an instance's definition only (older, lighter format). Kept for the CLI.
pub async fn publish(c: &mut Community, inst: &Instance, name: &str, description: &str) -> Result<String> {
    let mods: Vec<Value> = inst.installed.iter().map(|m| json!({"source": m.source, "id": m.id, "kind": m.kind, "name": m.name})).collect();
    let (loader, lv) = match &inst.loader {
        Some(l) => (Some(l.kind.as_str()), Some(l.version.as_str())),
        None => (None, None),
    };
    c.library_create(name, description, &inst.mc_version, loader, lv, mods).await
}

/// Installs a community upload (mod/resource pack/shader) into an instance.
pub async fn install_upload(paths: &Paths, c: &mut Community, inst: &Instance, upload_id: &str) -> Result<InstalledMod> {
    if inst.installed.iter().any(|m| m.source == "community" && m.id == upload_id) { bail!("already installed in {}", inst.name); }
    let base = inst.game_dir(paths);
    let d = c.download(upload_id, |k| base.join(folder_for(k))).await?;
    if d.kind == "modpack" {
        let _ = std::fs::remove_file(&d.path);
        bail!("community modpacks are installed from the Library");
    }
    let file = d.path.file_name().and_then(|n| n.to_str()).context("bad file name")?;
    let mut item = InstalledMod::new("community", upload_id, &d.kind, file);
    item.title = d.title;
    item.version = d.version;
    Ok(item)
}

pub fn url_allowed(u: &str) -> bool {
    reqwest::Url::parse(u).ok().filter(|x| x.scheme() == "https")
        .and_then(|x| x.host_str().map(|h| URL_HOSTS.iter().any(|a| h == *a || h.ends_with(&format!(".{a}")))))
        .unwrap_or(false)
}

/// Creates a new local instance from a Library entry: version, loader, every listed project and the
/// complete uploaded files. Returns warnings for items that could not be installed.
pub async fn install(paths: &Paths, http: &reqwest::Client, c: &mut Community, cf_key: Option<&str>, id: &str, new_name: &str) -> Result<Vec<String>> {
    let e = c.library_get(id).await?;
    let mc = e["mc_version"].as_str().context("bad library entry")?.to_string();
    let mut inst = Instance::create(paths, new_name, &mc, 4096)?;
    let res = install_into(paths, http, c, cf_key, id, &e, &mut inst).await;
    if res.is_err() { let _ = Instance::delete(paths, new_name); }
    res
}

/// Updates an installed Library instance to a newer entry. The player's own things (worlds,
/// options, servers, screenshots, playtime, icon) are kept; everything else comes from the new entry.
pub async fn update_instance(paths: &Paths, http: &reqwest::Client, c: &mut Community, cf_key: Option<&str>, inst_name: &str, new_id: &str) -> Result<Vec<String>> {
    let old = Instance::load(paths, inst_name)?;
    let tmp_name = Instance::unique_name(paths, &format!("{inst_name} update"));
    let warnings = install(paths, http, c, cf_key, new_id, &tmp_name).await?;
    let (from, to) = (old.game_dir(paths), Instance::load(paths, &tmp_name)?.game_dir(paths));
    for keep in ["saves", "screenshots", "options.txt", "servers.dat", "optionsof.txt", "optionsshaders.txt", "journeymap", "schematics"] {
        let src = from.join(keep);
        if !src.exists() { continue; }
        let dst = to.join(keep);
        if src.is_dir() {
            let _ = std::fs::remove_dir_all(&dst);
            crate::instance::copy_dir(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst)?;
        }
    }
    for f in ["recent.json"] {
        let s = Instance::dir(paths, inst_name).join(f);
        if s.exists() { let _ = std::fs::copy(&s, Instance::dir(paths, &tmp_name).join(f)); }
    }
    let mut fresh = Instance::load(paths, &tmp_name)?;
    fresh.playtime_secs = old.playtime_secs;
    fresh.last_played = old.last_played;
    fresh.created = old.created;
    fresh.icon = old.icon.clone();
    fresh.java_path = old.java_path.clone();
    fresh.max_ram_mb = old.max_ram_mb.max(fresh.max_ram_mb);
    fresh.save(paths)?;
    Instance::delete(paths, inst_name)?;
    Instance::rename(paths, &tmp_name, inst_name)?;
    Ok(warnings)
}

async fn install_into(paths: &Paths, http: &reqwest::Client, c: &mut Community, cf_key: Option<&str>, id: &str, e: &Value, inst: &mut Instance) -> Result<Vec<String>> {
    let mc = inst.mc_version.clone();
    install::install_version(paths, http, &mc, false).await?;
    if let Some(kind) = e["loader"].as_str().and_then(LoaderKind::parse) {
        let l = loader::install_loader(paths, http, kind, &mc, e["loader_version"].as_str(), None).await?;
        inst.loader = Some(l);
    }
    inst.library_id = Some(id.to_string());
    inst.save(paths)?;
    let game = inst.game_dir(paths);

    // complete files (configs, resource packs, worlds, local mods ...)
    let parts = e["part_count"].as_u64().unwrap_or(0);
    if parts > 0 {
        let tmp = paths.cache().join(format!("lib-{}", std::process::id()));
        for i in 0..parts {
            let zip = c.download_to(json!({"library_id": id, "part": i}), &tmp).await.with_context(|| format!("downloading part {}/{parts}", i + 1))?;
            let task = crate::progress::start(format!("Installing files {}/{parts}", i + 1), 0);
            let r = archive::extract(&zip, &game, 2 << 30, allowed_rel, Some(&task));
            let _ = std::fs::remove_file(&zip);
            r.with_context(|| format!("unpacking part {}/{parts}", i + 1))?;
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    let mut warnings = vec![];
    for m in e["mods"].as_array().into_iter().flatten() {
        let src = m["source"].as_str().unwrap_or("");
        let pid = m["id"].as_str().unwrap_or("");
        let k = match m["kind"].as_str().unwrap_or("mod") {
            "resourcepack" => Kind::Resourcepack,
            "shader" => Kind::Shader,
            _ => Kind::Mod,
        };
        let res = match src {
            "modrinth" => mods::install(paths, http, cf_key, Source::Modrinth, pid, k, inst).await,
            "curseforge" => mods::install(paths, http, cf_key, Source::CurseForge, pid, k, inst).await,
            "community" => install_upload(paths, c, inst, pid).await.map(|x| vec![x]),
            "url" => {
                let rel = m["path"].as_str().and_then(archive::safe_rel).filter(|r| allowed_rel(r));
                match rel {
                    Some(rel) if url_allowed(pid) => {
                        let job = Job { url: pid.to_string(), dest: game.join(&rel), sha1: m["sha1"].as_str().map(String::from), size: None };
                        download_all(http, vec![job], false, m["name"].as_str().unwrap_or("file")).await.map(|_| vec![])
                    }
                    Some(_) => Err(anyhow!("download host not allowed")),
                    None => Err(anyhow!("unsafe path")),
                }
            }
            other => Err(anyhow!("unknown source '{other}'")),
        };
        match res {
            Ok(items) => Instance::record(paths, &inst.name, items)?,
            Err(err) => warnings.push(format!("{}: {err:#}", m["name"].as_str().unwrap_or(pid))),
        }
    }

    // keep the creator's banner as the instance banner
    if e["banner_id"].is_string() {
        if let Ok(bytes) = c.library_image(id).await {
            let ext = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) { Some("png") } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) { Some("jpg") } else { None };
            if let Some(ext) = ext { let _ = std::fs::write(Instance::dir(paths, &inst.name).join(format!("banner.{ext}")), bytes); }
        }
    }
    Ok(warnings)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters() {
        assert!(allowed_rel(Path::new("mods/sodium.jar")));
        assert!(allowed_rel(Path::new("saves/World/level.dat")));
        assert!(!allowed_rel(Path::new("versions/1.21/1.21.jar")));
        assert!(!allowed_rel(Path::new("config/evil.exe")));
        assert!(url_allowed("https://cdn.modrinth.com/data/x/y.jar"));
        assert!(!url_allowed("http://cdn.modrinth.com/data/x/y.jar"));
        assert!(!url_allowed("https://evil.example/x.jar"));
    }
}
