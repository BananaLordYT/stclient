//! Search and install mods, resource packs and shaders from Modrinth and CurseForge.
use crate::{download::{download_all, Job}, instance::{InstalledMod, Instance}, paths::Paths};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::{collections::HashSet, path::Path};

const MODRINTH: &str = "https://api.modrinth.com/v2";
const CURSEFORGE: &str = "https://api.curseforge.com/v1";
pub const PAGE: u32 = 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug, clap::ValueEnum)]
pub enum Source {
    Modrinth,
    #[value(name = "curseforge")]
    CurseForge,
}
impl Source {
    pub const ALL: [Source; 2] = [Source::Modrinth, Source::CurseForge];
    pub fn label(self) -> &'static str {
        match self { Self::Modrinth => "Modrinth", Self::CurseForge => "CurseForge" }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, clap::ValueEnum)]
pub enum Kind {
    Mod,
    Resourcepack,
    Shader,
}
impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Mod, Kind::Resourcepack, Kind::Shader];
    pub fn label(self) -> &'static str {
        match self { Self::Mod => "Mods", Self::Resourcepack => "Resource packs", Self::Shader => "Shaders" }
    }
    pub fn slug(self) -> &'static str {
        self.modrinth()
    }
    fn modrinth(self) -> &'static str {
        match self { Self::Mod => "mod", Self::Resourcepack => "resourcepack", Self::Shader => "shader" }
    }
    fn cf_class(self) -> u32 {
        match self { Self::Mod => 6, Self::Resourcepack => 12, Self::Shader => 6552 }
    }
    pub fn folder(self) -> &'static str {
        match self { Self::Mod => "mods", Self::Resourcepack => "resourcepacks", Self::Shader => "shaderpacks" }
    }
}

#[derive(Clone)]
pub struct Project {
    pub source: Source,
    pub id: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub downloads: u64,
    pub url: String,
}

#[derive(Clone)]
pub struct Filter {
    pub query: String,
    pub kind: Kind,
    pub mc_version: Option<String>,
    pub loader: Option<String>, // fabric | quilt | forge | neoforge
}

pub fn fmt_count(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}K", n as f64 / 1e3),
        1_000_000..=999_999_999 => format!("{:.1}M", n as f64 / 1e6),
        _ => format!("{:.1}B", n as f64 / 1e9),
    }
}

/// CurseForge API key: env STCLIENT_CF_API_KEY or {"curseforge_api_key": "..."} in config.json.
pub fn cf_key(paths: &Paths) -> Option<String> {
    if let Ok(k) = std::env::var("STCLIENT_CF_API_KEY") { if !k.is_empty() { return Some(k); } }
    let cfg: Value = serde_json::from_slice(&std::fs::read(paths.root.join("config.json")).ok()?).ok()?;
    cfg["curseforge_api_key"].as_str().filter(|s| !s.is_empty()).map(String::from)
}

fn s(v: &Value) -> String { v.as_str().unwrap_or("").to_string() }

// ---------------- search ----------------

async fn search_modrinth(http: &reqwest::Client, f: &Filter, offset: u32) -> Result<Vec<Project>> {
    let mut facets = vec![vec![format!("project_type:{}", f.kind.modrinth())]];
    if let Some(v) = &f.mc_version { facets.push(vec![format!("versions:{v}")]); }
    if f.kind == Kind::Mod {
        if let Some(l) = &f.loader {
            let mut alts = vec![format!("categories:{l}")];
            if l == "quilt" { alts.push("categories:fabric".into()); }
            facets.push(alts);
        }
    }
    let facets = serde_json::to_string(&facets)?;
    let (limit, off) = (PAGE.to_string(), offset.to_string());
    let index = if f.query.is_empty() { "downloads" } else { "relevance" };
    let v: Value = http
        .get(format!("{MODRINTH}/search"))
        .query(&[("query", f.query.as_str()), ("facets", facets.as_str()), ("limit", limit.as_str()), ("offset", off.as_str()), ("index", index)])
        .send().await?.error_for_status()?.json().await?;
    Ok(v["hits"].as_array().map(|a| a.as_slice()).unwrap_or(&[]).iter().map(|h| Project {
        source: Source::Modrinth,
        id: s(&h["project_id"]),
        title: s(&h["title"]),
        description: s(&h["description"]),
        author: s(&h["author"]),
        downloads: h["downloads"].as_u64().unwrap_or(0),
        url: format!("https://modrinth.com/{}/{}", s(&h["project_type"]), s(&h["slug"])),
    }).collect())
}

fn cf_loader(l: &str) -> Option<u32> {
    match l { "forge" => Some(1), "fabric" => Some(4), "quilt" => Some(5), "neoforge" => Some(6), _ => None }
}

async fn search_curseforge(http: &reqwest::Client, key: &str, f: &Filter, offset: u32) -> Result<Vec<Project>> {
    let mut q: Vec<(&str, String)> = vec![
        ("gameId", "432".into()),
        ("classId", f.kind.cf_class().to_string()),
        ("searchFilter", f.query.clone()),
        ("pageSize", PAGE.to_string()),
        ("index", offset.to_string()),
        ("sortField", "2".into()), // popularity
        ("sortOrder", "desc".into()),
    ];
    if let Some(v) = &f.mc_version { q.push(("gameVersion", v.clone())); }
    if f.kind == Kind::Mod {
        if let Some(c) = f.loader.as_deref().and_then(cf_loader) { q.push(("modLoaderType", c.to_string())); }
    }
    let v: Value = http
        .get(format!("{CURSEFORGE}/mods/search"))
        .header("x-api-key", key)
        .header("Accept", "application/json")
        .query(&q)
        .send().await?.error_for_status()?.json().await?;
    Ok(v["data"].as_array().map(|a| a.as_slice()).unwrap_or(&[]).iter().map(|h| Project {
        source: Source::CurseForge,
        id: h["id"].as_u64().unwrap_or(0).to_string(),
        title: s(&h["name"]),
        description: s(&h["summary"]),
        author: s(&h["authors"][0]["name"]),
        downloads: h["downloadCount"].as_f64().unwrap_or(0.0) as u64,
        url: s(&h["links"]["websiteUrl"]),
    }).collect())
}

/// Searches one or both sources; a failing source becomes a warning, not an error.
pub async fn search_all(http: &reqwest::Client, cf_key: Option<&str>, source: Option<Source>, f: &Filter, offset: u32) -> (Vec<Project>, Vec<String>) {
    let mut warns = vec![];
    let mut lists: Vec<Vec<Project>> = vec![];
    if source.map_or(true, |x| x == Source::Modrinth) {
        match search_modrinth(http, f, offset).await {
            Ok(v) => lists.push(v),
            Err(e) => warns.push(format!("Modrinth: {e:#}")),
        }
    }
    if source.map_or(true, |x| x == Source::CurseForge) {
        match cf_key {
            None => warns.push("CurseForge skipped: no API key (set curseforge_api_key in Settings)".into()),
            Some(k) => match search_curseforge(http, k, f, offset).await {
                Ok(v) => lists.push(v),
                Err(e) => warns.push(format!("CurseForge: {e:#}")),
            },
        }
    }
    let mut out = vec![];
    for i in 0..lists.iter().map(|l| l.len()).max().unwrap_or(0) {
        for l in &lists { if let Some(p) = l.get(i) { out.push(p.clone()); } }
    }
    (out, warns)
}

// ---------------- install ----------------

struct Resolved {
    version: String,
    filename: String,
    url: String,
    sha1: Option<String>,
    deps: Vec<(Source, String)>,
}

async fn modrinth_file(http: &reqwest::Client, id: &str, kind: Kind, mc: Option<&str>, loader: Option<&str>) -> Result<Resolved> {
    let attempts: Vec<Option<&str>> = if kind == Kind::Mod { vec![mc] } else { vec![mc, None] };
    for attempt in attempts {
        let mut q: Vec<(&str, String)> = vec![];
        if let Some(v) = attempt { q.push(("game_versions", serde_json::to_string(&[v])?)); }
        if kind == Kind::Mod {
            if let Some(l) = loader {
                let ls = if l == "quilt" { vec!["quilt", "fabric"] } else { vec![l] };
                q.push(("loaders", serde_json::to_string(&ls)?));
            }
        }
        let vs: Value = http.get(format!("{MODRINTH}/project/{id}/version")).query(&q).send().await?.error_for_status()?.json().await?;
        let arr = vs.as_array().cloned().unwrap_or_default();
        let Some(ver) = arr.iter().find(|v| v["version_type"] == "release").or(arr.first()) else { continue };
        let files = ver["files"].as_array().cloned().unwrap_or_default();
        let file = files.iter().find(|f| f["primary"] == true).or(files.first()).context("version has no files")?;
        let deps = ver["dependencies"].as_array().map(|a| a.as_slice()).unwrap_or(&[]).iter()
            .filter(|d| d["dependency_type"] == "required")
            .filter_map(|d| d["project_id"].as_str().map(|p| (Source::Modrinth, p.to_string())))
            .collect();
        return Ok(Resolved {
            version: s(&ver["version_number"]),
            filename: s(&file["filename"]),
            url: s(&file["url"]),
            sha1: file["hashes"]["sha1"].as_str().map(String::from),
            deps,
        });
    }
    bail!("no compatible version for {} {}", mc.unwrap_or("any version"), loader.unwrap_or(""))
}

async fn curseforge_file(http: &reqwest::Client, key: &str, id: &str, kind: Kind, mc: Option<&str>, loader: Option<&str>) -> Result<Resolved> {
    let mut q: Vec<(&str, String)> = vec![("pageSize", "30".into())];
    if let Some(v) = mc { q.push(("gameVersion", v.into())); }
    if kind == Kind::Mod {
        if let Some(c) = loader.and_then(cf_loader) { q.push(("modLoaderType", c.to_string())); }
    }
    let v: Value = http
        .get(format!("{CURSEFORGE}/mods/{id}/files"))
        .header("x-api-key", key)
        .header("Accept", "application/json")
        .query(&q)
        .send().await?.error_for_status()?.json().await?;
    let arr = v["data"].as_array().cloned().unwrap_or_default();
    let downloadable = |f: &&Value| f["downloadUrl"].is_string();
    let file = match arr.iter().find(|f| f["releaseType"] == 1 && downloadable(f)).or_else(|| arr.iter().find(downloadable)) {
        Some(f) => f,
        None if arr.is_empty() => bail!("no compatible file for {} {}", mc.unwrap_or("any version"), loader.unwrap_or("")),
        None => bail!("the author disabled third-party downloads; get this one from curseforge.com"),
    };
    let sha1 = file["hashes"].as_array().and_then(|h| h.iter().find(|x| x["algo"] == 1)).and_then(|x| x["value"].as_str()).map(String::from);
    let deps = file["dependencies"].as_array().map(|a| a.as_slice()).unwrap_or(&[]).iter()
        .filter(|d| d["relationType"] == 3)
        .filter_map(|d| d["modId"].as_u64().map(|m| (Source::CurseForge, m.to_string())))
        .collect();
    Ok(Resolved { version: s(&file["displayName"]), filename: s(&file["fileName"]), url: s(&file["downloadUrl"]), sha1, deps })
}

async fn project_title(http: &reqwest::Client, src: Source, key: Option<&str>, id: &str) -> Option<String> {
    match src {
        Source::Modrinth => {
            let v: Value = http.get(format!("{MODRINTH}/project/{id}")).send().await.ok()?.error_for_status().ok()?.json().await.ok()?;
            v["title"].as_str().map(String::from)
        }
        Source::CurseForge => {
            let v: Value = http.get(format!("{CURSEFORGE}/mods/{id}")).header("x-api-key", key?).send().await.ok()?.error_for_status().ok()?.json().await.ok()?;
            v["data"]["name"].as_str().map(String::from)
        }
    }
}

/// Installs a project (plus its required dependencies) into the instance. Returns installed file names.
pub async fn install(
    paths: &Paths,
    http: &reqwest::Client,
    cf_key: Option<&str>,
    source: Source,
    id: &str,
    kind: Kind,
    inst: &Instance,
) -> Result<Vec<InstalledMod>> {
    let loader = inst.loader.as_ref().map(|l| l.kind.as_str());
    if kind == Kind::Mod && loader.is_none() {
        bail!("install a mod loader into '{}' first", inst.name);
    }
    let mc = Some(inst.mc_version.as_str());
    let dir = inst.game_dir(paths).join(kind.folder());
    let mut queue = vec![(source, id.to_string(), kind)];
    let mut seen: HashSet<String> = HashSet::new();
    let mut done: Vec<InstalledMod> = vec![];
    let mut first = true;

    while let Some((src, pid, k)) = queue.pop() {
        if seen.len() >= 40 || !seen.insert(format!("{src:?}:{pid}")) { continue; }
        let resolved = match src {
            Source::Modrinth => modrinth_file(http, &pid, k, mc, loader).await,
            Source::CurseForge => match cf_key {
                Some(key) => curseforge_file(http, key, &pid, k, mc, loader).await,
                None => Err(anyhow::anyhow!("CurseForge API key missing")),
            },
        };
        let r = match resolved {
            Ok(r) => r,
            Err(e) if first => return Err(e),
            Err(e) => { eprintln!("skipping dependency {src:?}:{pid}: {e:#}"); continue; }
        };
        first = false;
        let name = Path::new(&r.filename).file_name().and_then(|n| n.to_str()).context("bad file name from server")?.to_string();
        download_all(http, vec![Job { url: r.url, dest: dir.join(&name), sha1: r.sha1, size: None }], false, &name).await?;
        let title = project_title(http, src, cf_key, &pid).await.unwrap_or_else(|| name.trim_end_matches(".jar").to_string());
        let mut item = InstalledMod::new(match src { Source::Modrinth => "modrinth", Source::CurseForge => "curseforge" }, &pid, k.slug(), &name);
        item.title = title;
        item.version = r.version.clone();
        done.push(item);
        for (ds, did) in r.deps { queue.push((ds, did, Kind::Mod)); }
    }
    Ok(done)
}

pub fn list_installed(paths: &Paths, inst: &Instance, kind: Kind) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(inst.game_dir(paths).join(kind.folder()))
        .map(|rd| rd.flatten().filter_map(|e| e.file_name().into_string().ok()).collect())
        .unwrap_or_default();
    v.sort();
    v
}
