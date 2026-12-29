//! Search and install mods, resource packs and shaders from Modrinth and CurseForge.
use crate::{download::{download_all, Job}, instance::{InstalledMod, Instance}, paths::Paths, search};
use anyhow::{bail, Context, Result};
use futures::future::join_all;
use serde_json::Value;
use std::{collections::HashSet, path::Path};

const MODRINTH: &str = "https://api.modrinth.com/v2";
const CURSEFORGE: &str = "https://api.curseforge.com/v1";
pub const PAGE: u32 = 20;
/// How many Modrinth results are compared with CurseForge's to find projects that are on both.
const POOL: u32 = 100;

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
    pub icon_url: Option<String>,
    pub categories: Vec<String>,
    /// Minecraft versions / loaders the project lists (for compatibility badges before installing).
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    /// CurseForge ids of the same project, when the search found it on both sites.
    pub also: Vec<String>,
}

const LOADERS: [&str; 5] = ["fabric", "quilt", "forge", "neoforge", "liteloader"];

impl Project {
    /// None = unknown, Some(false) = clearly not for this instance.
    pub fn compatible(&self, mc: Option<&str>, loader: Option<&str>, kind: Kind) -> Option<bool> {
        let mut known = false;
        if let Some(v) = mc {
            if !self.game_versions.is_empty() {
                known = true;
                if !self.game_versions.iter().any(|g| g == v) { return Some(false); }
            }
        }
        if kind == Kind::Mod {
            if let Some(l) = loader {
                if !self.loaders.is_empty() {
                    known = true;
                    let ok = self.loaders.iter().any(|x| x == l || (l == "quilt" && x == "fabric"));
                    if !ok { return Some(false); }
                }
            }
        }
        if known { Some(true) } else { None }
    }
}

/// Category choices for the Content browser (Modrinth slugs; CurseForge is matched by name).
pub fn categories(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Mod => &["adventure", "decoration", "economy", "equipment", "food", "game-mechanics", "library", "magic", "management", "minigame", "mobs", "optimization", "social", "storage", "technology", "transportation", "utility", "worldgen"],
        Kind::Resourcepack => &["16x", "32x", "64x", "128x", "realistic", "simplistic", "themed", "vanilla-like", "combat", "cursed", "decoration", "gui", "fonts", "audio", "models"],
        Kind::Shader => &["cartoon", "cursed", "fantasy", "realistic", "semi-realistic", "vanilla-like", "potato", "low", "medium", "high"],
    }
}

#[derive(Clone)]
pub struct Filter {
    pub query: String,
    pub kind: Kind,
    pub mc_version: Option<String>,
    pub loader: Option<String>, // fabric | quilt | forge | neoforge
    pub category: Option<String>,
}

pub fn fmt_count(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}K", n as f64 / 1e3),
        1_000_000..=999_999_999 => format!("{:.1}M", n as f64 / 1e6),
        _ => format!("{:.1}B", n as f64 / 1e9),
    }
}

/// Stands in for an API key: "use STClient's server, which holds the key" (supabase/functions/cf-proxy).
pub const CF_PROXY: &str = "@stclient-server";

/// CurseForge access: a personal key (env STCLIENT_CF_API_KEY or "curseforge_api_key" in config.json),
/// otherwise STClient's server. Always Some; the Option stays for callers that skip CurseForge.
pub fn cf_key(paths: &Paths) -> Option<String> {
    if let Ok(k) = std::env::var("STCLIENT_CF_API_KEY") { if !k.is_empty() { return Some(k); } }
    let personal = std::fs::read(paths.root.join("config.json")).ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|c| c["curseforge_api_key"].as_str().filter(|s| !s.is_empty()).map(String::from));
    Some(personal.unwrap_or_else(|| CF_PROXY.into()))
}

/// True when STClient's server cannot serve CurseForge (not set up, or its key is refused).
fn cf_unavailable(e: &anyhow::Error) -> bool {
    e.chain().filter_map(|c| c.downcast_ref::<reqwest::Error>()).filter_map(|r| r.status())
        // 404: not deployed, 503: no key saved, 401/403: CurseForge refuses the server's key
        .any(|st| matches!(st.as_u16(), 401 | 403 | 404 | 503))
}

/// GET a CurseForge API path ("/mods/search"): directly with a personal key, or through STClient's server.
pub(crate) fn cf_get(http: &reqwest::Client, key: &str, path: &str) -> reqwest::RequestBuilder {
    if key == CF_PROXY {
        let (url, anon) = crate::community::server();
        http.get(format!("{url}/functions/v1/cf-proxy/v1{path}")).header("apikey", &anon).header("Authorization", format!("Bearer {anon}"))
    } else {
        http.get(format!("{CURSEFORGE}{path}")).header("x-api-key", key)
    }
}

fn s(v: &Value) -> String { v.as_str().unwrap_or("").to_string() }
fn strs(v: &Value) -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect() }

/// CurseForge category id for a Modrinth-style slug, by name ("game-mechanics" ~ "Game Mechanics").
async fn cf_category(http: &reqwest::Client, key: &str, kind: Kind, slug: &str) -> Option<u64> {
    let v: Value = cf_get(http, key, "/categories")
        .query(&[("gameId", "432".to_string()), ("classId", kind.cf_class().to_string())])
        .send().await.ok()?.error_for_status().ok()?.json().await.ok()?;
    let want = slug.replace('-', " ").to_lowercase();
    v["data"].as_array()?.iter().find(|c| {
        let n = c["name"].as_str().unwrap_or("").to_lowercase();
        n == want || n.replace('/', " ").contains(&want)
    }).and_then(|c| c["id"].as_u64())
}

// ---------------- search ----------------

async fn search_modrinth(http: &reqwest::Client, f: &Filter, offset: u32) -> Result<Vec<Project>> {
    let mut facets = vec![vec![format!("project_type:{}", f.kind.modrinth())]];
    if let Some(v) = &f.mc_version { facets.push(vec![format!("versions:{v}")]); }
    if let Some(c) = &f.category { facets.push(vec![format!("categories:{c}")]); }
    if f.kind == Kind::Mod {
        if let Some(l) = &f.loader {
            let mut alts = vec![format!("categories:{l}")];
            if l == "quilt" { alts.push("categories:fabric".into()); }
            facets.push(alts);
        }
    }
    let facets = serde_json::to_string(&facets)?;
    let (limit, off) = (POOL.to_string(), offset.to_string());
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
        icon_url: h["icon_url"].as_str().filter(|u| !u.is_empty()).map(String::from),
        categories: strs(&h["display_categories"]).into_iter().filter(|c| !LOADERS.contains(&c.as_str())).collect(),
        game_versions: strs(&h["versions"]),
        loaders: strs(&h["categories"]).into_iter().filter(|c| LOADERS.contains(&c.as_str())).collect(),
        also: vec![],
    }).collect())
}

pub(crate) fn cf_loader(l: &str) -> Option<u32> {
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
    if let Some(cat) = &f.category {
        match cf_category(http, key, f.kind, cat).await {
            Some(id) => q.push(("categoryId", id.to_string())),
            None => return Ok(vec![]), // CurseForge has no such category: show nothing rather than everything
        }
    }
    let v: Value = cf_get(http, key, "/mods/search")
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
        icon_url: h["logo"]["thumbnailUrl"].as_str().filter(|u| !u.is_empty()).map(String::from),
        categories: h["categories"].as_array().into_iter().flatten().filter_map(|c| c["name"].as_str().map(String::from)).collect(),
        game_versions: {
            let mut v: Vec<String> = h["latestFilesIndexes"].as_array().into_iter().flatten().filter_map(|x| x["gameVersion"].as_str().map(String::from)).collect();
            v.sort(); v.dedup(); v
        },
        loaders: {
            let mut v: Vec<String> = h["latestFilesIndexes"].as_array().into_iter().flatten()
                .filter_map(|x| match x["modLoader"].as_u64() { Some(1) => Some("forge"), Some(4) => Some("fabric"), Some(5) => Some("quilt"), Some(6) => Some("neoforge"), _ => None })
                .map(String::from).collect();
            v.sort(); v.dedup(); v
        },
        also: vec![],
    }).collect())
}

/// Searches one or both sources, in a few spellings of the search. A project that is on both is listed once.
/// Returns the results, warnings (a failing source is a warning, not an error) and whether there are more pages.
pub async fn search_all(http: &reqwest::Client, cf_key: Option<&str>, source: Option<Source>, f: &Filter, offset: u32) -> (Vec<Project>, Vec<String>, bool) {
    let ways: Vec<Filter> = search::variants(&f.query).into_iter().map(|query| Filter { query, ..f.clone() }).collect();
    let modrinth = async {
        if source == Some(Source::CurseForge) { return vec![]; }
        join_all(ways.iter().map(|w| search_modrinth(http, w, offset))).await
    };
    let curseforge = async {
        let Some(k) = cf_key.filter(|_| source != Some(Source::Modrinth)) else { return vec![] };
        // CurseForge finds parts of words by itself, so two spellings are enough
        join_all(ways.iter().take(2).map(|w| search_curseforge(http, k, w, offset))).await
    };
    let (m, c) = tokio::join!(modrinth, curseforge);

    let mut warns = vec![];
    let (m, m_err) = split_results(m);
    if let Some(e) = m_err { warns.push(format!("Modrinth: {e:#}")); }
    let (c, c_err) = split_results(c);
    match c_err {
        // the server has no CurseForge key yet (503) or the function isn't deployed (404): Modrinth only, quietly
        Some(e) if cf_key == Some(CF_PROXY) && cf_unavailable(&e) => {}
        Some(e) => warns.push(format!("CurseForge: {e:#}")),
        None if cf_key.is_none() && source != Some(Source::Modrinth) => warns.push("CurseForge skipped".into()),
        None => {}
    }

    let page = PAGE as usize;
    let more = m.iter().any(|l| l.len() > page) || c.iter().any(|l| l.len() >= page);
    let shown = search::interleave(m.iter().map(|l| l.iter().take(page).cloned().collect()).collect());
    let pool = search::interleave(m);
    // a CurseForge result that is also on Modrinth, even further down the list, is shown as that project
    let c = search::interleave(c).into_iter().map(|p| match search::best_match(&pool, &p) {
        Some(twin) => Project { also: vec![p.id.clone()], ..twin.clone() },
        None => p,
    }).collect();
    let mut out = vec![];
    search::merge(&mut out, search::interleave(vec![shown, c]));
    search::rank(&mut out, &f.query);
    (out, warns, more)
}

/// The lists that worked, and an error only when none did.
fn split_results(all: Vec<Result<Vec<Project>>>) -> (Vec<Vec<Project>>, Option<anyhow::Error>) {
    let (mut ok, mut err) = (vec![], None);
    for r in all { match r { Ok(l) => ok.push(l), Err(e) => { err.get_or_insert(e); } } }
    if ok.is_empty() { (ok, err) } else { (ok, None) }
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
    let v: Value = cf_get(http, key, &format!("/mods/{id}/files"))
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
            let v: Value = cf_get(http, key?, &format!("/mods/{id}")).send().await.ok()?.error_for_status().ok()?.json().await.ok()?;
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
    let src_name = match source { Source::Modrinth => "modrinth", Source::CurseForge => "curseforge" };
    if inst.installed.iter().any(|m| m.source == src_name && m.id == id) {
        bail!("already installed in '{}'", inst.name);
    }
    let mc = Some(inst.mc_version.as_str());
    let dir = inst.game_dir(paths).join(kind.folder());
    let mut queue = vec![(source, id.to_string(), kind)];
    let mut seen: HashSet<String> = HashSet::new();
    let mut done: Vec<InstalledMod> = vec![];
    let mut first = true;

    while let Some((src, pid, k)) = queue.pop() {
        if seen.len() >= 40 || !seen.insert(format!("{src:?}:{pid}")) { continue; }
        // a dependency that is already installed is not downloaded again
        let sname = match src { Source::Modrinth => "modrinth", Source::CurseForge => "curseforge" };
        if !first && inst.installed.iter().any(|m| m.source == sname && m.id == pid) { continue; }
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
        .map(|rd| rd.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| kind != Kind::Mod || !crate::social_mod::is_ours(n)).collect())
        .unwrap_or_default();
    v.sort();
    v
}

// ---------------- updates ----------------

/// A newer file for an installed item, for the same Minecraft version and loader (never a newer Minecraft).
#[derive(Clone, Debug)]
pub struct Update {
    pub source: String,
    pub id: String,
    pub kind: String,
    pub title: String,
    pub old_name: String,
    pub from: String,
    pub to: String,
    filename: String,
    url: String,
    sha1: Option<String>,
}

fn kind_of(s: &str) -> Kind {
    match s { "resourcepack" => Kind::Resourcepack, "shader" => Kind::Shader, _ => Kind::Mod }
}

fn installed_file(paths: &Paths, inst: &Instance, m: &InstalledMod) -> Option<std::path::PathBuf> {
    let dir = inst.game_dir(paths).join(crate::instance::kind_folder(&m.kind));
    [dir.join(&m.name), dir.join(format!("{}.disabled", m.name))].into_iter().find(|p| p.exists())
}

/// Checks every installed Modrinth/CurseForge item for a newer compatible version.
pub async fn check_updates(paths: &Paths, http: &reqwest::Client, cf_key: Option<&str>, inst: &Instance) -> (Vec<Update>, Vec<String>) {
    let mut out = vec![];
    let mut warns = vec![];
    let mc = inst.mc_version.clone();
    let loader = inst.loader.as_ref().map(|l| l.kind.clone());
    // Modrinth: one bulk request per kind, keyed by the SHA-1 of the installed file.
    for kind in Kind::ALL {
        let mut by_hash: std::collections::HashMap<String, &InstalledMod> = Default::default();
        for m in inst.installed.iter().filter(|m| m.source == "modrinth" && kind_of(&m.kind) == kind) {
            if let Some(p) = installed_file(paths, inst, m) {
                if let Ok(b) = std::fs::read(&p) { by_hash.insert(crate::download::sha1_hex(&b), m); }
            }
        }
        if by_hash.is_empty() { continue; }
        let loaders: Vec<String> = match kind {
            Kind::Mod => match loader.as_deref() { Some("quilt") => vec!["quilt".into(), "fabric".into()], Some(l) => vec![l.into()], None => vec![] },
            Kind::Resourcepack => vec!["minecraft".into()],
            Kind::Shader => vec!["iris".into(), "optifine".into(), "canvas".into(), "vanilla".into()],
        };
        let body = serde_json::json!({ "hashes": by_hash.keys().collect::<Vec<_>>(), "algorithm": "sha1", "loaders": loaders, "game_versions": [mc] });
        let res: Result<Value> = async {
            Ok(http.post(format!("{MODRINTH}/version_files/update")).json(&body).send().await?.error_for_status()?.json().await?)
        }.await;
        let map = match res { Ok(v) => v, Err(e) => { warns.push(format!("Modrinth: {e:#}")); continue; } };
        for (hash, m) in by_hash {
            let Some(ver) = map.get(&hash) else { continue };
            let files = ver["files"].as_array().cloned().unwrap_or_default();
            let Some(f) = files.iter().find(|f| f["primary"] == true).or(files.first()) else { continue };
            if f["hashes"]["sha1"].as_str() == Some(hash.as_str()) { continue; } // already the newest
            out.push(Update {
                source: m.source.clone(), id: m.id.clone(), kind: m.kind.clone(),
                title: if m.title.is_empty() { m.name.clone() } else { m.title.clone() },
                old_name: m.name.clone(), from: m.version.clone(), to: s(&ver["version_number"]),
                filename: s(&f["filename"]), url: s(&f["url"]), sha1: f["hashes"]["sha1"].as_str().map(String::from),
            });
        }
    }
    // CurseForge: newest compatible file per project.
    if let Some(key) = cf_key {
        for m in inst.installed.iter().filter(|m| m.source == "curseforge") {
            match curseforge_file(http, key, &m.id, kind_of(&m.kind), Some(&mc), loader.as_deref()).await {
                Ok(r) if r.filename != m.name && !r.filename.is_empty() => out.push(Update {
                    source: m.source.clone(), id: m.id.clone(), kind: m.kind.clone(),
                    title: if m.title.is_empty() { m.name.clone() } else { m.title.clone() },
                    old_name: m.name.clone(), from: m.version.clone(), to: r.version, filename: r.filename, url: r.url, sha1: r.sha1,
                }),
                Ok(_) => {}
                Err(e) => warns.push(format!("CurseForge {}: {e:#}", m.title)),
            }
        }
    }
    out.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    (out, warns)
}

/// Downloads the new file and swaps it in (keeping playtime and the enabled/disabled state).
pub async fn apply_update(paths: &Paths, http: &reqwest::Client, inst_name: &str, u: &Update) -> Result<()> {
    let inst = Instance::load(paths, inst_name)?;
    let old = inst.installed.iter().find(|m| m.source == u.source && m.id == u.id && m.kind == u.kind).cloned()
        .context("that item is no longer installed")?;
    let dir = inst.game_dir(paths).join(crate::instance::kind_folder(&u.kind));
    let name = Path::new(&u.filename).file_name().and_then(|n| n.to_str()).context("bad file name from server")?.to_string();
    download_all(http, vec![Job { url: u.url.clone(), dest: dir.join(&name), sha1: u.sha1.clone(), size: None }], false, &name).await?;
    if !old.enabled { let _ = std::fs::rename(dir.join(&name), dir.join(format!("{name}.disabled"))); }
    let mut item = old.clone();
    item.name = name;
    item.version = u.to.clone();
    Instance::record(paths, inst_name, vec![item])?;
    Ok(())
}

#[cfg(test)]
mod cf_tests {
    use super::*;
    #[test]
    fn no_personal_key_uses_the_server() {
        let root = std::env::temp_dir().join(format!("stclient-cf-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let paths = Paths { root: root.clone() };
        if std::env::var("STCLIENT_CF_API_KEY").is_err() {
            assert_eq!(cf_key(&paths).as_deref(), Some(CF_PROXY));
            std::fs::write(root.join("config.json"), br#"{"curseforge_api_key":"abc"}"#).unwrap();
            assert_eq!(cf_key(&paths).as_deref(), Some("abc"), "a personal key wins");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    /// Real searches on both sites: `cargo test --lib live_search -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore]
    async fn live_search() {
        let http = reqwest::Client::new();
        for q in ["pickup villagers", "pick up villagers", "just enough items", "sodium", ""] {
            let f = Filter { query: q.into(), kind: Kind::Mod, mc_version: Some("1.20.1".into()), loader: Some("forge".into()), category: None };
            let t = std::time::Instant::now();
            let (list, warns, more) = search_all(&http, Some(CF_PROXY), None, &f, 0).await;
            println!("\n'{q}': {} results, more: {more}, {:.1}s, warnings {warns:?}", list.len(), t.elapsed().as_secs_f32());
            for p in list.iter().take(8) { println!("  [{}] {} by {}{}", p.source.label(), p.title, p.author, if p.also.is_empty() { "" } else { " (on both)" }); }
            assert!(!list.is_empty() && warns.is_empty());
            for (i, a) in list.iter().enumerate() { for b in &list[i + 1..] { assert!(search::same_project(a, b).is_none(), "{} is listed twice", a.title); } }
            let (one, ..) = search_all(&http, Some(CF_PROXY), Some(Source::CurseForge), &f, 0).await;
            assert!(one.iter().all(|p| p.source == Source::CurseForge), "only the chosen site");
        }
    }
}
