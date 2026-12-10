//! Library: shareable instance definitions (mc version + loader + mod list).
use crate::{
    community::Community,
    install,
    instance::{InstalledMod, Instance},
    loader::{self, LoaderKind},
    mods::{self, Kind, Source},
    paths::Paths,
};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};

fn folder_for(kind: &str) -> &'static str {
    match kind { "resourcepack" => "resourcepacks", "shader" => "shaderpacks", _ => "mods" }
}

/// Publishes an instance's definition. Only items STClient installed are included.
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
    let base = inst.game_dir(paths);
    let d = c.download(upload_id, |k| base.join(folder_for(k))).await?;
    if d.kind == "modpack" {
        let _ = std::fs::remove_file(&d.path);
        bail!("community modpacks can't be installed directly yet");
    }
    let file = d.path.file_name().and_then(|n| n.to_str()).context("bad file name")?;
    let mut item = InstalledMod::new("community", upload_id, &d.kind, file);
    item.title = d.title;
    item.version = d.version;
    Ok(item)
}

/// Creates a new local instance from a Library entry. Returns warnings for items that were skipped.
pub async fn install(paths: &Paths, http: &reqwest::Client, c: &mut Community, cf_key: Option<&str>, id: &str, new_name: &str) -> Result<Vec<String>> {
    let e = c.library_get(id).await?;
    let mc = e["mc_version"].as_str().context("bad library entry")?.to_string();
    let mut inst = Instance::create(paths, new_name, &mc, 4096)?;
    install::install_version(paths, http, &mc, false).await?;
    if let Some(kind) = e["loader"].as_str().and_then(LoaderKind::parse) {
        let l = loader::install_loader(paths, http, kind, &mc, e["loader_version"].as_str(), None).await?;
        inst.loader = Some(l);
        inst.save(paths)?;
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
            "modrinth" => mods::install(paths, http, cf_key, Source::Modrinth, pid, k, &inst).await,
            "curseforge" => mods::install(paths, http, cf_key, Source::CurseForge, pid, k, &inst).await,
            "community" => install_upload(paths, c, &inst, pid).await.map(|x| vec![x]),
            other => Err(anyhow!("unknown source '{other}'")),
        };
        match res {
            Ok(items) => Instance::record(paths, &inst.name, items)?,
            Err(err) => warnings.push(format!("{}: {err:#}", m["name"].as_str().unwrap_or(pid))),
        }
    }
    let _ = c.library_bump(id).await;
    Ok(warnings)
}
