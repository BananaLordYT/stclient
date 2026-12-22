//! "Copy to New Version": builds a separate instance for another Minecraft version and/or loader from
//! an existing one, with every mod looked up again on Modrinth.
//!
//! Safety rules this module keeps:
//! - the original instance is only ever read;
//! - the new instance is assembled in a hidden staging folder (`instances/.migrating-<name>`) and moved
//!   into place only at the very end, so a cancel or failure leaves nothing half-made behind;
//! - an existing instance is never overwritten, and the same target cannot be migrated twice at once;
//! - mods are identified by the SHA-1 of the jar first (exact); a name match alone is never trusted and
//!   always needs the user's confirmation;
//! - only download URLs returned by Modrinth are used, and every file is hash-verified.
use crate::{
    download::{download_all, sha1_hex, Job},
    instance::{InstalledMod, Instance, Loader},
    paths::Paths,
};
use anyhow::{anyhow, bail, Context, Result};
use futures::{future::BoxFuture, stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Digest;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::Duration,
};

pub const MODRINTH: &str = "https://api.modrinth.com/v2";

// ======================================================================================= data

/// Where the copy goes.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Target {
    pub name: String,
    pub mc: String,
    /// fabric | quilt | forge | neoforge; None = Vanilla
    pub loader: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    /// The installed version also works on the target.
    Compatible,
    /// A different (newer) version is needed for the target.
    UpdateRequired,
    /// Nothing on Modrinth works for the target (or the mod is not on Modrinth).
    Unavailable,
    /// The project or version is uncertain: the user has to pick.
    Manual,
    /// Not installed before, but required by another mod.
    Dependency,
    /// Duplicate or declared incompatibility.
    Conflict,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Compatible => "Compatible",
            Self::UpdateRequired => "Update required",
            Self::Unavailable => "Unavailable",
            Self::Manual => "Manual selection",
            Self::Dependency => "Dependency required",
            Self::Conflict => "Conflict",
        }
    }
    pub const ALL: [Status; 6] = [Self::Compatible, Self::UpdateRequired, Self::Manual, Self::Dependency, Self::Conflict, Self::Unavailable];
}

/// How sure we are which Modrinth project a jar is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ident {
    /// The file's SHA-1 is a file Modrinth published: exact.
    Hash,
    /// STClient installed it from Modrinth and recorded the project id.
    Record,
    /// The user picked the project.
    Confirmed,
    /// Only a name search: never trusted on its own.
    Guess,
    /// Nothing found.
    Unknown,
    /// Added as a dependency of another mod (by project id: exact).
    Dependency,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Candidate {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub downloads: u64,
}

/// A downloadable Modrinth version for the target.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TargetVersion {
    pub version_id: String,
    pub version_number: String,
    /// release | beta | alpha
    pub version_type: String,
    pub filename: String,
    /// exactly as Modrinth returned it
    pub url: String,
    pub sha1: Option<String>,
    pub sha512: Option<String>,
    pub size: u64,
    /// project ids
    pub requires: Vec<String>,
    pub incompatible: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    /// Original file in mods/ ("" for a dependency that was not installed before).
    pub file: String,
    pub disabled: bool,
    pub name: String,
    pub orig_version: String,
    pub sha1: String,
    pub ident: Ident,
    pub project: Option<Candidate>,
    /// Possible projects when uncertain (best first). `project` is the suggestion, not yet trusted.
    pub candidates: Vec<Candidate>,
    /// Version id of the installed file on Modrinth (when known).
    pub orig_version_id: Option<String>,
    /// Compatible versions for the target, newest first.
    pub versions: Vec<TargetVersion>,
    pub chosen: Option<usize>,
    pub status: Status,
    pub include: bool,
    /// The user touched `include`/`chosen` (classification then keeps their choice).
    pub user_set: bool,
    pub note: String,
    pub required_by: Vec<String>,
}

impl Entry {
    fn new(file: &str, disabled: bool, name: String, version: String, sha1: String) -> Self {
        Self {
            file: file.into(), disabled, name, orig_version: version, sha1, ident: Ident::Unknown, project: None, candidates: vec![],
            orig_version_id: None, versions: vec![], chosen: None, status: Status::Unavailable, include: false, user_set: false, note: String::new(), required_by: vec![],
        }
    }
    pub fn certain(&self) -> bool { matches!(self.ident, Ident::Hash | Ident::Record | Ident::Confirmed | Ident::Dependency) }
    pub fn chosen_version(&self) -> Option<&TargetVersion> { self.chosen.and_then(|i| self.versions.get(i)) }
    pub fn project_id(&self) -> Option<&str> { if self.certain() { self.project.as_ref().map(|p| p.project_id.as_str()) } else { None } }
    pub fn title(&self) -> String { self.project.as_ref().filter(|_| self.certain()).map(|p| p.title.clone()).unwrap_or_else(|| self.name.clone()) }
    /// Ready to be downloaded if included.
    pub fn installable(&self) -> bool { self.certain() && self.chosen_version().is_some() }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Plan {
    pub source: String,
    pub source_mc: String,
    pub source_loader: Option<String>,
    pub target: Target,
    pub entries: Vec<Entry>,
    pub warnings: Vec<String>,
}

impl Plan {
    pub fn count(&self, s: Status) -> usize { self.entries.iter().filter(|e| e.status == s).count() }
    pub fn selected(&self) -> impl Iterator<Item = &Entry> { self.entries.iter().filter(|e| e.include && e.installable()) }
}

/// Live progress of a running step, shared with the GUI.
#[derive(Default, Clone, Debug)]
pub struct Progress {
    pub stage: String,
    pub done: u64,
    pub total: u64,
    pub log: Vec<String>,
}

pub type SharedProgress = Arc<Mutex<Progress>>;

fn stage(p: &SharedProgress, s: impl Into<String>, total: u64) {
    let s = s.into();
    if let Ok(mut g) = p.lock() { g.stage = s.clone(); g.done = 0; g.total = total; g.log.push(s); }
}
fn tick(p: &SharedProgress) { if let Ok(mut g) = p.lock() { g.done += 1; } }
fn log(p: &SharedProgress, s: impl Into<String>) { if let Ok(mut g) = p.lock() { g.log.push(s.into()); } }

#[derive(Debug)]
pub struct Cancelled;
impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "migration cancelled") }
}
impl std::error::Error for Cancelled {}

pub fn is_cancelled(e: &anyhow::Error) -> bool { e.downcast_ref::<Cancelled>().is_some() }

fn check(cancel: &AtomicBool) -> Result<()> { if cancel.load(Ordering::SeqCst) { Err(Cancelled.into()) } else { Ok(()) } }

/// Runs `fut`, giving up as soon as `cancel` is set (checked every 100 ms).
async fn cancellable<T>(cancel: &AtomicBool, fut: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    tokio::pin!(fut);
    loop {
        check(cancel)?;
        tokio::select! {
            r = &mut fut => return r,
            _ = tokio::time::sleep(Duration::from_millis(100)) => {}
        }
    }
}

// =================================================================================== Modrinth

/// The Modrinth calls the migration needs (a trait so tests can run without the network).
pub trait Api: Send + Sync {
    /// POST /version_files: installed versions by SHA-1.
    fn version_files<'a>(&'a self, sha1s: &'a [String]) -> BoxFuture<'a, Result<HashMap<String, Value>>>;
    /// GET /search (project_type:mod).
    fn search<'a>(&'a self, query: &'a str) -> BoxFuture<'a, Result<Vec<Value>>>;
    /// GET /project/{id}/version filtered by Minecraft version and loaders.
    fn project_versions<'a>(&'a self, id: &'a str, mc: &'a str, loaders: &'a [String]) -> BoxFuture<'a, Result<Vec<Value>>>;
    /// GET /version/{id}
    fn version<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Value>>;
    /// GET /projects?ids=[...]
    fn projects<'a>(&'a self, ids: &'a [String]) -> BoxFuture<'a, Result<Vec<Value>>>;
    /// CurseForge GET /mods/{id}/files for the target (empty when CurseForge is not used).
    fn cf_files<'a>(&'a self, _id: &'a str, _mc: &'a str, _loader: Option<&'a str>) -> BoxFuture<'a, Result<Vec<Value>>> { Box::pin(async { Ok(vec![]) }) }
    /// CurseForge GET /mods/search (Minecraft mods).
    fn cf_search<'a>(&'a self, _query: &'a str, _mc: &'a str, _loader: Option<&'a str>) -> BoxFuture<'a, Result<Vec<Value>>> { Box::pin(async { Ok(vec![]) }) }
    /// CurseForge GET /mods/{id}
    fn cf_project<'a>(&'a self, _id: &'a str) -> BoxFuture<'a, Result<Value>> { Box::pin(async { Err(anyhow!("CurseForge is not available")) }) }
}

/// Project ids from CurseForge carry this prefix ("cf:238222"); everything else is a Modrinth id.
pub const CF: &str = "cf:";
pub fn is_cf(id: &str) -> bool { id.starts_with(CF) }

/// The real Modrinth API, with retries for network errors and 429 rate limits.
pub struct Modrinth {
    pub http: reqwest::Client,
    /// CurseForge access (a personal key or STClient's server); None skips CurseForge.
    pub cf_key: Option<String>,
    pub base: String,
}

impl Modrinth {
    pub fn new(http: reqwest::Client) -> Self { Self { http, cf_key: None, base: MODRINTH.into() } }
    /// Also looks mods up on CurseForge.
    pub fn with_curseforge(mut self, key: Option<String>) -> Self { self.cf_key = key; self }
    async fn cf(&self, path: &str, q: &[(&str, String)]) -> Result<Value> {
        let key = self.cf_key.as_deref().ok_or_else(|| anyhow!("CurseForge is not available"))?;
        let r = crate::mods::cf_get(&self.http, key, path).header("Accept", "application/json").query(q).send().await?;
        Ok(r.error_for_status()?.json().await?)
    }

    async fn send(&self, req: impl Fn() -> reqwest::RequestBuilder) -> Result<Value> {
        let mut last: Option<anyhow::Error> = None;
        for attempt in 0..4u64 {
            match req().send().await {
                Ok(r) if r.status().as_u16() == 429 => {
                    // rate limited: wait as long as Modrinth asks (capped), then try again
                    let wait = r.headers().get("x-ratelimit-reset").and_then(|v| v.to_str().ok()).and_then(|s| s.parse::<u64>().ok()).unwrap_or(5).clamp(1, 60);
                    last = Some(anyhow!("Modrinth rate limit reached"));
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                }
                Ok(r) if r.status().is_server_error() => {
                    last = Some(anyhow!("Modrinth answered {}", r.status()));
                    tokio::time::sleep(Duration::from_secs(1 + attempt * 2)).await;
                }
                Ok(r) => return Ok(r.error_for_status()?.json().await?),
                Err(e) if e.is_timeout() || e.is_connect() || e.is_request() => {
                    last = Some(e.into());
                    tokio::time::sleep(Duration::from_secs(1 + attempt * 2)).await;
                }
                Err(e) => return Err(e.into()),
            }
        }
        Err(last.unwrap_or_else(|| anyhow!("Modrinth did not answer")))
    }
}

impl Api for Modrinth {
    fn version_files<'a>(&'a self, sha1s: &'a [String]) -> BoxFuture<'a, Result<HashMap<String, Value>>> {
        Box::pin(async move {
            if sha1s.is_empty() { return Ok(HashMap::new()); }
            let body = serde_json::json!({ "hashes": sha1s, "algorithm": "sha1" });
            let v = self.send(|| self.http.post(format!("{}/version_files", self.base)).json(&body)).await?;
            Ok(v.as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default())
        })
    }
    fn search<'a>(&'a self, query: &'a str) -> BoxFuture<'a, Result<Vec<Value>>> {
        Box::pin(async move {
            let facets = r#"[["project_type:mod"]]"#;
            let v = self.send(|| self.http.get(format!("{}/search", self.base)).query(&[("query", query), ("facets", facets), ("limit", "5")])).await?;
            Ok(v["hits"].as_array().cloned().unwrap_or_default())
        })
    }
    fn project_versions<'a>(&'a self, id: &'a str, mc: &'a str, loaders: &'a [String]) -> BoxFuture<'a, Result<Vec<Value>>> {
        Box::pin(async move {
            let gv = serde_json::to_string(&[mc])?;
            let ld = serde_json::to_string(loaders)?;
            let v = self.send(|| self.http.get(format!("{}/project/{id}/version", self.base)).query(&[("game_versions", gv.as_str()), ("loaders", ld.as_str())])).await?;
            Ok(v.as_array().cloned().unwrap_or_default())
        })
    }
    fn version<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Value>> {
        Box::pin(async move { self.send(|| self.http.get(format!("{}/version/{id}", self.base))).await })
    }
    fn projects<'a>(&'a self, ids: &'a [String]) -> BoxFuture<'a, Result<Vec<Value>>> {
        Box::pin(async move {
            if ids.is_empty() { return Ok(vec![]); }
            let list = serde_json::to_string(ids)?;
            let v = self.send(|| self.http.get(format!("{}/projects", self.base)).query(&[("ids", list.as_str())])).await?;
            Ok(v.as_array().cloned().unwrap_or_default())
        })
    }
    fn cf_files<'a>(&'a self, id: &'a str, mc: &'a str, loader: Option<&'a str>) -> BoxFuture<'a, Result<Vec<Value>>> {
        Box::pin(async move {
            if self.cf_key.is_none() { return Ok(vec![]); }
            let mut q = vec![("gameVersion", mc.to_string()), ("pageSize", "50".to_string())];
            if let Some(t) = loader.and_then(crate::mods::cf_loader) { q.push(("modLoaderType", t.to_string())); }
            Ok(self.cf(&format!("/mods/{id}/files"), &q).await?["data"].as_array().cloned().unwrap_or_default())
        })
    }
    fn cf_search<'a>(&'a self, query: &'a str, mc: &'a str, loader: Option<&'a str>) -> BoxFuture<'a, Result<Vec<Value>>> {
        Box::pin(async move {
            if self.cf_key.is_none() { return Ok(vec![]); }
            let mut q = vec![("gameId", "432".to_string()), ("classId", "6".to_string()), ("searchFilter", query.to_string()),
                ("gameVersion", mc.to_string()), ("sortField", "2".to_string()), ("sortOrder", "desc".to_string()), ("pageSize", "5".to_string())];
            if let Some(t) = loader.and_then(crate::mods::cf_loader) { q.push(("modLoaderType", t.to_string())); }
            Ok(self.cf("/mods/search", &q).await?["data"].as_array().cloned().unwrap_or_default())
        })
    }
    fn cf_project<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Value>> {
        Box::pin(async move { Ok(self.cf(&format!("/mods/{id}"), &[]).await?["data"].clone()) })
    }
}

/// A CurseForge mod as a candidate (project id "cf:<id>").
pub fn cf_candidate(m: &Value) -> Candidate {
    Candidate {
        project_id: m["id"].as_u64().map(|i| format!("{CF}{i}")).unwrap_or_default(),
        slug: st(&m["slug"]),
        title: st(&m["name"]),
        downloads: m["downloadCount"].as_f64().unwrap_or(0.0) as u64,
    }
}

/// CurseForge's names for the loaders in a file's gameVersions list. Quilt also runs Fabric mods.
fn cf_loader_names(loader: Option<&str>) -> Vec<&'static str> {
    match loader {
        Some("fabric") => vec!["Fabric"],
        Some("quilt") => vec!["Quilt", "Fabric"],
        Some("forge") => vec!["Forge"],
        Some("neoforge") => vec!["NeoForge"],
        _ => vec![],
    }
}

/// Turns CurseForge file objects into target versions, keeping only files that list the Minecraft
/// version and loader, come from CurseForge's CDN and carry a SHA-1, newest first.
pub fn filter_cf_files(raw: &[Value], mc: &str, loader: Option<&str>) -> Vec<TargetVersion> {
    let names = cf_loader_names(loader);
    let mut out: Vec<(String, TargetVersion)> = vec![];
    for f in raw {
        let gv: Vec<&str> = f["gameVersions"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
        if !gv.contains(&mc) { continue; }
        if !names.is_empty() && !gv.iter().any(|g| names.contains(g)) { continue; }
        let url = st(&f["downloadUrl"]);
        let filename = st(&f["fileName"]);
        let cdn = url.starts_with("https://edge.forgecdn.net/") || url.starts_with("https://mediafilez.forgecdn.net/");
        if !cdn || filename.is_empty() || filename.contains(['/', '\\']) || filename.starts_with('.') { continue; }
        let sha1 = f["hashes"].as_array().and_then(|h| h.iter().find(|x| x["algo"] == 1)).and_then(|x| x["value"].as_str()).map(String::from);
        if sha1.is_none() { continue; }
        let deps = f["dependencies"].as_array().cloned().unwrap_or_default();
        let ids = |rel: u64| -> Vec<String> { deps.iter().filter(|d| d["relationType"] == rel).filter_map(|d| d["modId"].as_u64().map(|m| format!("{CF}{m}"))).collect() };
        let kind = match f["releaseType"].as_u64() { Some(2) => "beta", Some(3) => "alpha", _ => "release" };
        out.push((st(&f["fileDate"]), TargetVersion {
            version_id: f["id"].as_u64().map(|i| format!("{CF}{i}")).unwrap_or_default(),
            version_number: st(&f["displayName"]),
            version_type: kind.into(),
            filename,
            url,
            sha1,
            sha512: None,
            size: f["fileLength"].as_u64().unwrap_or(0),
            requires: ids(3),
            incompatible: ids(5),
        }));
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out.into_iter().map(|x| x.1).collect()
}

/// Modrinth loader names to ask for. Quilt also runs Fabric mods.
pub fn modrinth_loaders(loader: Option<&str>) -> Vec<String> {
    match loader {
        Some("quilt") => vec!["quilt".into(), "fabric".into()],
        Some(l) => vec![l.into()],
        None => vec![],
    }
}

fn st(v: &Value) -> String { v.as_str().unwrap_or("").to_string() }

/// Turns Modrinth version objects into target versions, keeping only those that really list the
/// Minecraft version and one of the loaders (never trusting the server-side filter alone),
/// newest first, releases before betas before alphas of the same date order.
pub fn filter_versions(raw: &[Value], mc: &str, loaders: &[String]) -> Vec<TargetVersion> {
    let mut out: Vec<(String, TargetVersion)> = vec![];
    for v in raw {
        let gv: Vec<&str> = v["game_versions"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
        let lv: Vec<&str> = v["loaders"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
        if !gv.contains(&mc) { continue; }
        if !loaders.is_empty() && !lv.iter().any(|l| loaders.iter().any(|w| w == l)) { continue; }
        let files = v["files"].as_array().cloned().unwrap_or_default();
        let Some(f) = files.iter().find(|f| f["primary"] == true).or(files.first()) else { continue };
        let url = st(&f["url"]);
        let filename = st(&f["filename"]);
        // only real downloads from Modrinth's CDN with a plain file name
        if !url.starts_with("https://") || filename.is_empty() || filename.contains(['/', '\\']) || filename.starts_with('.') { continue; }
        let deps = v["dependencies"].as_array().cloned().unwrap_or_default();
        let ids = |kind: &str| -> Vec<String> {
            deps.iter().filter(|d| d["dependency_type"] == kind).filter_map(|d| d["project_id"].as_str().map(String::from)).collect()
        };
        out.push((st(&v["date_published"]), TargetVersion {
            version_id: st(&v["id"]),
            version_number: st(&v["version_number"]),
            version_type: v["version_type"].as_str().unwrap_or("release").to_string(),
            filename,
            url,
            sha1: f["hashes"]["sha1"].as_str().map(String::from),
            sha512: f["hashes"]["sha512"].as_str().map(String::from),
            size: f["size"].as_u64().unwrap_or(0),
            requires: ids("required"),
            incompatible: ids("incompatible"),
        }));
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out.into_iter().map(|x| x.1).collect()
}

/// Index of the version to suggest: the newest release, otherwise the newest of anything.
pub fn best_version(vs: &[TargetVersion]) -> Option<usize> {
    vs.iter().position(|v| v.version_type == "release").or(if vs.is_empty() { None } else { Some(0) })
}

// ============================================================================== scanning jars

/// What a mod jar says about itself (fabric.mod.json, quilt.mod.json, mods.toml).
#[derive(Default, Debug, Clone, PartialEq)]
pub struct JarInfo {
    pub id: String,
    pub name: String,
    pub version: String,
}

pub fn read_jar_info(path: &Path) -> JarInfo {
    let Ok(f) = std::fs::File::open(path) else { return JarInfo::default() };
    let Ok(mut zip) = zip::ZipArchive::new(f) else { return JarInfo::default() };
    let mut read = |name: &str| -> Option<String> {
        use std::io::Read;
        let mut e = zip.by_name(name).ok()?;
        if e.size() > 1 << 20 { return None; }
        let mut s = String::new();
        e.read_to_string(&mut s).ok()?;
        Some(s)
    };
    if let Some(v) = read("fabric.mod.json").and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
        return JarInfo { id: st(&v["id"]), name: st(&v["name"]), version: st(&v["version"]) };
    }
    if let Some(v) = read("quilt.mod.json").and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
        let q = &v["quilt_loader"];
        return JarInfo { id: st(&q["id"]), name: st(&q["metadata"]["name"]), version: st(&q["version"]) };
    }
    let manifest_version = read("META-INF/MANIFEST.MF").and_then(|m| {
        m.lines().find_map(|l| l.strip_prefix("Implementation-Version:").map(|v| v.trim().to_string()))
    });
    for toml in ["META-INF/neoforge.mods.toml", "META-INF/mods.toml"] {
        if let Some(t) = read(toml) {
            let mut info = parse_mods_toml(&t);
            if info.version.contains("${") { info.version = manifest_version.clone().unwrap_or_default(); }
            return info;
        }
    }
    JarInfo::default()
}

/// Minimal reader for the first [[mods]] block of a Forge/NeoForge mods.toml.
pub fn parse_mods_toml(t: &str) -> JarInfo {
    let mut info = JarInfo::default();
    let mut in_mods = false;
    for line in t.lines() {
        let l = line.trim();
        if l.starts_with("[[") { if in_mods && !info.id.is_empty() { break; } in_mods = l == "[[mods]]"; continue; }
        if l.starts_with('[') { if in_mods && !info.id.is_empty() { break; } in_mods = false; continue; }
        if !in_mods { continue; }
        let Some((k, v)) = l.split_once('=') else { continue };
        let v = v.trim();
        let v = v.split(" #").next().unwrap_or(v).trim().trim_matches(|c| c == '"' || c == '\'').to_string();
        match k.trim() { "modId" => info.id = v, "displayName" => info.name = v, "version" => info.version = v, _ => {} }
    }
    info
}

fn name_from_file(file: &str) -> String {
    let stem = file.trim_end_matches(".disabled").trim_end_matches(".jar");
    // "sodium-fabric-0.5.8+mc1.20.1" -> "sodium-fabric"
    let cut = stem.find(|c: char| c.is_ascii_digit()).map(|i| stem[..i].trim_end_matches(['-', '_', '+', '.', ' '])).unwrap_or(stem);
    if cut.is_empty() { stem.to_string() } else { cut.to_string() }
}

/// Mod jars in the original instance (top level of mods/, enabled and disabled), with hashes.
pub fn scan_mods(dir: &Path) -> Vec<Entry> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    let mut files: Vec<_> = rd.flatten().filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false)).collect();
    files.sort_by_key(|e| e.file_name());
    for e in files {
        let file = e.file_name().to_string_lossy().to_string();
        let disabled = file.ends_with(".jar.disabled");
        if !file.ends_with(".jar") && !disabled { continue; }
        // the launcher adds the STClient Social mod itself at every launch
        if crate::social_mod::is_ours(&file) { continue; }
        let Ok(bytes) = std::fs::read(e.path()) else { continue };
        let info = read_jar_info(&e.path());
        let name = if !info.name.is_empty() { info.name.clone() } else if !info.id.is_empty() { info.id.clone() } else { name_from_file(&file) };
        let mut en = Entry::new(&file, disabled, name, info.version.clone(), sha1_hex(&bytes));
        if !info.id.is_empty() { en.note = format!("mod id: {}", info.id); }
        out.push(en);
    }
    out
}

fn candidate(hit: &Value) -> Candidate {
    Candidate { project_id: st(&hit["project_id"]).if_empty(st(&hit["id"])), slug: st(&hit["slug"]), title: st(&hit["title"]), downloads: hit["downloads"].as_u64().unwrap_or(0) }
}

trait IfEmpty { fn if_empty(self, other: String) -> String; }
impl IfEmpty for String { fn if_empty(self, other: String) -> String { if self.is_empty() { other } else { self } } }

// ============================================================================== analysis

/// Builds the migration plan. Downloads nothing.
pub async fn analyze<A: Api>(api: &A, paths: &Paths, source: &str, target: Target, progress: &SharedProgress, cancel: &AtomicBool) -> Result<Plan> {
    let inst = Instance::load(paths, source)?;
    let mut plan = Plan { source: inst.name.clone(), source_mc: inst.mc_version.clone(), source_loader: inst.loader.as_ref().map(|l| l.kind.clone()), target, entries: vec![], warnings: vec![] };
    stage(progress, "Reading installed mods", 0);
    let mods_dir = inst.game_dir(paths).join("mods");
    let src = mods_dir.clone();
    plan.entries = tokio::task::spawn_blocking(move || scan_mods(&src)).await?;
    if plan.entries.is_empty() { return Ok(plan); }
    if plan.target.loader.is_none() {
        for e in &mut plan.entries { e.status = Status::Unavailable; e.note = "Vanilla cannot load mods".into(); }
        plan.warnings.push("The target is Vanilla: mods are not copied.".into());
        return Ok(plan);
    }

    // 1) exact: by file hash
    check(cancel)?;
    stage(progress, "Identifying mods on Modrinth", plan.entries.len() as u64);
    let hashes: Vec<String> = plan.entries.iter().map(|e| e.sha1.clone()).collect();
    let by_hash = match cancellable(cancel, api.version_files(&hashes)).await {
        Ok(m) => m,
        Err(e) if is_cancelled(&e) => return Err(e),
        Err(e) => { plan.warnings.push(format!("Modrinth hash lookup failed: {e:#}")); HashMap::new() }
    };
    for e in &mut plan.entries {
        if let Some(v) = by_hash.get(&e.sha1) {
            e.ident = Ident::Hash;
            e.project = Some(Candidate { project_id: st(&v["project_id"]), slug: String::new(), title: String::new(), downloads: 0 });
            e.orig_version_id = Some(st(&v["id"]));
            if e.orig_version.is_empty() { e.orig_version = st(&v["version_number"]); }
        }
    }
    // 2) exact: STClient's own install record
    for e in plan.entries.iter_mut().filter(|e| e.ident == Ident::Unknown) {
        let base = e.file.trim_end_matches(".disabled");
        if let Some(m) = inst.installed.iter().find(|m| m.source == "modrinth" && m.kind == "mod" && m.name == base) {
            e.ident = Ident::Record;
            e.project = Some(Candidate { project_id: m.id.clone(), slug: String::new(), title: m.title.clone(), downloads: 0 });
            if e.orig_version.is_empty() { e.orig_version = m.version.clone(); }
        }
    }
    // 2b) exact: installed by STClient from CurseForge
    for e in plan.entries.iter_mut().filter(|e| e.ident == Ident::Unknown) {
        let base = e.file.trim_end_matches(".disabled");
        if let Some(m) = inst.installed.iter().find(|m| m.source == "curseforge" && m.kind == "mod" && m.name == base) {
            e.ident = Ident::Record;
            e.project = Some(Candidate { project_id: format!("{CF}{}", m.id), slug: String::new(), title: m.title.clone(), downloads: 0 });
            if e.orig_version.is_empty() { e.orig_version = m.version.clone(); }
        }
    }
    // 3) uncertain: name search, the user must confirm
    for i in 0..plan.entries.len() {
        if plan.entries[i].ident != Ident::Unknown { tick(progress); continue; }
        check(cancel)?;
        let e = &plan.entries[i];
        let query = e.note.strip_prefix("mod id: ").map(String::from).filter(|_| e.name.len() < 3).unwrap_or_else(|| e.name.clone());
        match cancellable(cancel, api.search(&query)).await {
            Ok(hits) => {
                let mut cands: Vec<Candidate> = hits.iter().map(candidate).filter(|c| !c.project_id.is_empty()).collect();
                if cands.is_empty() {
                    // not on Modrinth: try CurseForge
                    match cancellable(cancel, api.cf_search(&query, &plan.target.mc, plan.target.loader.as_deref())).await {
                        Ok(hits) => cands = hits.iter().map(cf_candidate).filter(|c| !c.project_id.is_empty()).collect(),
                        Err(err) if is_cancelled(&err) => return Err(err),
                        Err(_) => {}
                    }
                }
                let e = &mut plan.entries[i];
                if cands.is_empty() {
                    e.note = "not found on Modrinth or CurseForge".into();
                } else {
                    e.ident = Ident::Guess;
                    e.project = Some(cands[0].clone());
                    e.candidates = cands;
                }
            }
            Err(err) if is_cancelled(&err) => return Err(err),
            Err(err) => plan.entries[i].note = format!("search failed: {err:#}"),
        }
        tick(progress);
    }
    fill_titles(api, &mut plan, cancel).await?;
    // 4) compatible versions for every certain project
    let ids: Vec<usize> = (0..plan.entries.len()).filter(|&i| plan.entries[i].certain()).collect();
    stage(progress, format!("Finding versions for Minecraft {}", plan.target.mc), ids.len() as u64);
    for i in ids {
        check(cancel)?;
        resolve_entry(api, &mut plan, i, cancel).await?;
        tick(progress);
    }
    stage(progress, "Checking dependencies", 0);
    classify(&mut plan); // decides what is included, which decides which dependencies are needed
    resolve_dependencies(api, &mut plan, cancel).await?;
    classify(&mut plan);
    Ok(plan)
}

async fn fill_titles<A: Api>(api: &A, plan: &mut Plan, cancel: &AtomicBool) -> Result<()> {
    let ids: Vec<String> = plan.entries.iter().filter(|e| e.certain()).filter_map(|e| e.project.as_ref()).filter(|p| !is_cf(&p.project_id) && (p.title.is_empty() || p.slug.is_empty())).map(|p| p.project_id.clone()).collect::<HashSet<_>>().into_iter().collect();
    // CurseForge records may lack a title: ask CurseForge
    for e in plan.entries.iter_mut().filter(|e| e.certain()) {
        let Some(p) = e.project.as_mut() else { continue };
        if !is_cf(&p.project_id) || !p.title.is_empty() { continue; }
        if let Ok(m) = cancellable(cancel, api.cf_project(&p.project_id[CF.len()..])).await { *p = cf_candidate(&m); }
    }
    if ids.is_empty() { return Ok(()); }
    match cancellable(cancel, api.projects(&ids)).await {
        Ok(list) => {
            let map: HashMap<String, Candidate> = list.iter().map(|p| { let c = candidate(p); (c.project_id.clone(), c) }).collect();
            for e in &mut plan.entries {
                if let Some(p) = e.project.as_mut() {
                    if let Some(c) = map.get(&p.project_id) { *p = c.clone(); }
                }
            }
            Ok(())
        }
        Err(e) if is_cancelled(&e) => Err(e),
        Err(e) => { plan.warnings.push(format!("could not load project names: {e:#}")); Ok(()) }
    }
}

/// Loads the compatible versions of entry `i` (which must have a certain project).
pub async fn resolve_entry<A: Api>(api: &A, plan: &mut Plan, i: usize, cancel: &AtomicBool) -> Result<()> {
    let Some(pid) = plan.entries[i].project_id().map(String::from) else { return Ok(()) };
    if let Some(cf) = pid.strip_prefix(CF) {
        let loader = plan.target.loader.clone();
        return match cancellable(cancel, api.cf_files(cf, &plan.target.mc, loader.as_deref())).await {
            Ok(raw) => {
                let e = &mut plan.entries[i];
                e.versions = filter_cf_files(&raw, &plan.target.mc, loader.as_deref());
                if !e.user_set || e.chosen.map_or(true, |c| c >= e.versions.len()) { e.chosen = best_version(&e.versions); }
                if e.versions.is_empty() { e.note = format!("no CurseForge file for Minecraft {} {} (or its author blocks downloads from other apps)", plan.target.mc, loader.as_deref().map(crate_cap).unwrap_or_default()); }
                Ok(())
            }
            Err(e) if is_cancelled(&e) => Err(e),
            Err(err) => { plan.entries[i].note = format!("CurseForge lookup failed: {err:#}"); Ok(()) }
        };
    }
    let loaders = modrinth_loaders(plan.target.loader.as_deref());
    match cancellable(cancel, api.project_versions(&pid, &plan.target.mc, &loaders)).await {
        Ok(raw) => {
            let e = &mut plan.entries[i];
            e.versions = filter_versions(&raw, &plan.target.mc, &loaders);
            if !e.user_set || e.chosen.map_or(true, |c| c >= e.versions.len()) { e.chosen = best_version(&e.versions); }
            if e.versions.is_empty() { e.note = format!("no version for Minecraft {} {}", plan.target.mc, plan.target.loader.as_deref().map(crate_cap).unwrap_or_default()); }
            Ok(())
        }
        Err(e) if is_cancelled(&e) => Err(e),
        Err(err) => { plan.entries[i].note = format!("version lookup failed: {err:#}"); Ok(()) }
    }
}

fn crate_cap(s: &str) -> String {
    match s { "neoforge" => "NeoForge".into(), _ => { let mut c = s.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() } }
}

/// Adds required dependencies that no included entry provides (looked up by project id, so exact).
pub async fn resolve_dependencies<A: Api>(api: &A, plan: &mut Plan, cancel: &AtomicBool) -> Result<()> {
    // drop dependency rows that nobody needs any more (the user excluded the mod that needed them)
    for _round in 0..10 {
        let needed = needed_deps(plan);
        let before = plan.entries.len();
        plan.entries.retain(|e| e.ident != Ident::Dependency || needed.contains_key(e.project.as_ref().map(|p| p.project_id.as_str()).unwrap_or("")));
        for e in plan.entries.iter_mut().filter(|e| e.ident == Ident::Dependency) {
            if let Some(by) = e.project.as_ref().and_then(|p| needed.get(&p.project_id)) { e.required_by = by.clone(); }
        }
        let present: HashSet<String> = plan.entries.iter().filter_map(|e| e.project_id().map(String::from)).collect();
        let missing: Vec<(String, Vec<String>)> = needed.into_iter().filter(|(id, _)| !present.contains(id)).collect();
        if missing.is_empty() && plan.entries.len() == before { break; }
        if missing.is_empty() { continue; }
        let ids: Vec<String> = missing.iter().map(|m| m.0.clone()).filter(|id| !is_cf(id)).collect();
        let mut info: HashMap<String, Candidate> = if ids.is_empty() { HashMap::new() } else {
            match cancellable(cancel, api.projects(&ids)).await {
                Ok(list) => list.iter().map(|p| { let c = candidate(p); (c.project_id.clone(), c) }).collect(),
                Err(e) if is_cancelled(&e) => return Err(e),
                Err(_) => HashMap::new(),
            }
        };
        for (id, _) in missing.iter().filter(|m| is_cf(&m.0)) {
            match cancellable(cancel, api.cf_project(&id[CF.len()..])).await {
                Ok(m) => { info.insert(id.clone(), cf_candidate(&m)); }
                Err(e) if is_cancelled(&e) => return Err(e),
                Err(_) => {}
            }
        }
        for (id, by) in missing {
            if plan.entries.len() > 400 { break; }
            let c = info.get(&id).cloned().unwrap_or(Candidate { project_id: id.clone(), slug: String::new(), title: id.clone(), downloads: 0 });
            let mut e = Entry::new("", false, c.title.clone(), String::new(), String::new());
            e.ident = Ident::Dependency;
            e.project = Some(c);
            e.required_by = by;
            e.include = true;
            plan.entries.push(e);
            let i = plan.entries.len() - 1;
            resolve_entry(api, plan, i, cancel).await?;
        }
    }
    Ok(())
}

/// project id -> titles of the included mods that require it.
fn needed_deps(plan: &Plan) -> HashMap<String, Vec<String>> {
    let mut m: HashMap<String, Vec<String>> = HashMap::new();
    for e in plan.entries.iter().filter(|e| e.include) {
        if let Some(v) = e.chosen_version() {
            for r in &v.requires { m.entry(r.clone()).or_default().push(e.title()); }
        }
    }
    m
}

/// Sets status, default inclusion and notes for every entry. Safe to call after any user change.
pub fn classify(plan: &mut Plan) {
    let vanilla = plan.target.loader.is_none();
    // duplicates: two jars of the same project
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut dup = vec![false; plan.entries.len()];
    for (i, e) in plan.entries.iter().enumerate() {
        if let Some(id) = e.project_id() {
            if let Some(&j) = seen.get(id) { dup[i] = true; dup[j] = true; } else { seen.insert(id.to_string(), i); }
        }
    }
    let included_ids: HashSet<String> = plan.entries.iter().filter(|e| e.include).filter_map(|e| e.project_id().map(String::from)).collect();
    let titles: HashMap<String, String> = plan.entries.iter().filter_map(|e| e.project_id().map(|id| (id.to_string(), e.title()))).collect();
    let mut first_of: HashSet<String> = HashSet::new();
    for i in 0..plan.entries.len() {
        let e = &plan.entries[i];
        let (status, default_include, note): (Status, bool, String) = if vanilla {
            (Status::Unavailable, false, "Vanilla cannot load mods".into())
        } else if !e.certain() {
            if e.candidates.is_empty() { (Status::Unavailable, false, if e.note.is_empty() { "not found on Modrinth or CurseForge".into() } else { e.note.clone() }) }
            else { (Status::Manual, false, "matched by name only: confirm the project".into()) }
        } else if e.versions.is_empty() {
            (Status::Unavailable, false, e.note.clone())
        } else if dup[i] {
            let id = e.project_id().unwrap_or("").to_string();
            let keep = first_of.insert(id);
            (Status::Conflict, keep, "the same mod is installed more than once; only one copy is kept".into())
        } else if let Some(bad) = e.chosen_version().and_then(|v| v.incompatible.iter().find(|x| included_ids.contains(*x))) {
            (Status::Conflict, false, format!("declared incompatible with {}", titles.get(bad).cloned().unwrap_or_else(|| bad.clone())))
        } else if e.ident == Ident::Dependency {
            (Status::Dependency, true, format!("required by {}", e.required_by.join(", ")))
        } else if e.chosen_version().map_or(false, |v| v.version_type != "release") && e.versions.iter().all(|v| v.version_type != "release") {
            (Status::Manual, false, "only beta/alpha versions exist for the target: choose one to include it".into())
        } else if e.orig_version_id.is_some() && e.chosen_version().map(|v| Some(&v.version_id) == e.orig_version_id.as_ref()).unwrap_or(false) {
            (Status::Compatible, true, String::new())
        } else if e.chosen_version().zip(Some(&e.sha1)).map_or(false, |(v, h)| v.sha1.as_deref() == Some(h.as_str())) {
            (Status::Compatible, true, String::new())
        } else {
            (Status::UpdateRequired, true, String::new())
        };
        let e = &mut plan.entries[i];
        e.status = status;
        if !e.user_set { e.include = default_include; }
        // never include something that cannot be downloaded
        if !e.installable() { e.include = false; }
        if !note.is_empty() || matches!(status, Status::Compatible | Status::UpdateRequired) { e.note = note; }
    }
    // excluded dependencies: tell the mods that need them
    let excluded: HashMap<String, String> = plan.entries.iter().filter(|e| !e.include).filter_map(|e| e.project_id().map(|id| (id.to_string(), e.title()))).collect();
    for e in plan.entries.iter_mut().filter(|e| e.include) {
        let missing: Vec<String> = e.chosen_version().map(|v| v.requires.iter().filter_map(|r| excluded.get(r).cloned()).collect()).unwrap_or_default();
        if !missing.is_empty() && !e.note.contains("needs") { e.note = format!("needs {} (excluded)", missing.join(", ")); }
    }
}

/// The user confirmed (or changed) the project of an uncertain entry.
pub async fn confirm_project<A: Api>(api: &A, plan: &mut Plan, i: usize, c: Candidate, cancel: &AtomicBool) -> Result<()> {
    {
        let e = &mut plan.entries[i];
        e.ident = Ident::Confirmed;
        e.project = Some(c);
        e.user_set = false;
        e.chosen = None;
    }
    resolve_entry(api, plan, i, cancel).await?;
    plan.entries[i].include = plan.entries[i].installable();
    plan.entries[i].user_set = true;
    resolve_dependencies(api, plan, cancel).await?;
    classify(plan);
    Ok(())
}

// ============================================================================ installation

/// What actually installs Minecraft/loaders and downloads files (a trait so tests run offline).
pub trait Backend: Send + Sync {
    fn install_game<'a>(&'a self, paths: &'a Paths, mc: &'a str, loader: Option<&'a str>) -> BoxFuture<'a, Result<Option<Loader>>>;
    /// Downloads to `dest`, verifying the SHA-1 when given.
    fn download<'a>(&'a self, url: &'a str, dest: &'a Path, sha1: Option<&'a str>) -> BoxFuture<'a, Result<()>>;
}

/// STClient's real installers and downloader.
pub struct RealBackend {
    pub http: reqwest::Client,
}

impl Backend for RealBackend {
    fn install_game<'a>(&'a self, paths: &'a Paths, mc: &'a str, loader: Option<&'a str>) -> BoxFuture<'a, Result<Option<Loader>>> {
        Box::pin(async move {
            crate::install::install_version(paths, &self.http, mc, false).await?;
            match loader.and_then(crate::loader::LoaderKind::parse) {
                Some(k) => Ok(Some(crate::loader::install_loader(paths, &self.http, k, mc, None, None).await?)),
                None => Ok(None),
            }
        })
    }
    fn download<'a>(&'a self, url: &'a str, dest: &'a Path, sha1: Option<&'a str>) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let name = dest.file_name().and_then(|n| n.to_str()).unwrap_or("mod").to_string();
            download_all(&self.http, vec![Job { url: url.into(), dest: dest.to_path_buf(), sha1: sha1.map(String::from), size: None }], false, &name).await
        })
    }
}

/// Checks a downloaded file against Modrinth's hashes (SHA-512 and SHA-1 when present). A file with
/// no hash at all is refused: nothing unverified goes into an instance.
pub fn verify_file(path: &Path, sha1: Option<&str>, sha512: Option<&str>, size: u64) -> Result<()> {
    if sha1.is_none() && sha512.is_none() { bail!("Modrinth gave no hash for this file, so it cannot be verified"); }
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    if size > 0 && bytes.len() as u64 != size { bail!("size mismatch ({} bytes, expected {size})", bytes.len()); }
    if let Some(h) = sha1 { if !sha1_hex(&bytes).eq_ignore_ascii_case(h) { bail!("SHA-1 mismatch"); } }
    if let Some(h) = sha512 { if !hex::encode(sha2::Sha512::digest(&bytes)).eq_ignore_ascii_case(h) { bail!("SHA-512 mismatch"); } }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct ModResult {
    pub name: String,
    pub file: String,
    pub from: String,
    pub to: String,
    pub outcome: String, // migrated | unavailable | skipped | failed | dependency
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Report {
    pub source: String,
    pub name: String,
    pub mc: String,
    pub loader: Option<String>,
    pub migrated: usize,
    pub dependencies: usize,
    pub unavailable: usize,
    pub skipped: usize,
    pub failed: usize,
    pub warnings: Vec<String>,
    pub mods: Vec<ModResult>,
    pub log: Vec<String>,
    /// migration-report.txt inside the new instance
    pub report_path: PathBuf,
}

fn locks() -> &'static Mutex<HashSet<String>> {
    static L: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Holds the target name while a migration runs, so it cannot be started twice.
struct Lock(String);
impl Lock {
    fn take(name: &str) -> Result<Self> {
        let key = name.to_lowercase();
        if !locks().lock().unwrap().insert(key.clone()) { bail!("a migration to '{name}' is already running"); }
        Ok(Self(key))
    }
}
impl Drop for Lock { fn drop(&mut self) { locks().lock().unwrap().remove(&self.0); } }

pub fn staging_dir(paths: &Paths, name: &str) -> PathBuf { paths.instances().join(format!(".migrating-{name}")) }

/// Copies the instance folder for the migration: everything the user made (settings, configs, worlds,
/// resource/shader packs, screenshots, options, other files), but not the old mod jars, logs or
/// leftover partial downloads. Symlinks are skipped (never followed out of the instance).
pub fn copy_instance_files(src: &Path, dst: &Path) -> Result<u64> {
    fn walk(src: &Path, dst: &Path, rel: &Path, n: &mut u64) -> Result<()> {
        std::fs::create_dir_all(dst.join(rel))?;
        for e in std::fs::read_dir(src.join(rel))? {
            let e = e?;
            let ft = e.file_type()?;
            if ft.is_symlink() { continue; }
            let r = rel.join(e.file_name());
            let rs = r.to_string_lossy().replace('\\', "/");
            let fname = e.file_name().to_string_lossy().to_string();
            if rs == "game/logs" || rs == "game/crash-reports" || fname.ends_with(".part") { continue; }
            if ft.is_dir() { walk(src, dst, &r, n)?; continue; }
            // old mod jars are replaced by versions for the target
            if rel.to_string_lossy().replace('\\', "/") == "game/mods" && (fname.ends_with(".jar") || fname.ends_with(".jar.disabled")) { continue; }
            if rs == "instance.json" || rs.starts_with("migration-report") { continue; }
            std::fs::copy(e.path(), dst.join(&r)).with_context(|| format!("copying {rs}"))?;
            *n += 1;
        }
        Ok(())
    }
    let mut n = 0;
    walk(src, dst, Path::new(""), &mut n)?;
    Ok(n)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && name.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '(' | ')'))
}

/// Suggested name for the copy: "<source> <mc>", made unique.
pub fn suggest_name(paths: &Paths, source: &str, mc: &str) -> String {
    let base = if source.contains(mc) { source.to_string() } else { format!("{source} {mc}") };
    Instance::unique_name(paths, &base)
}

/// Problems with the target before anything happens (empty = fine).
pub fn validate_target(paths: &Paths, source: &str, t: &Target) -> Option<String> {
    let name = t.name.trim();
    if name.is_empty() { return Some("Enter a name for the new instance.".into()); }
    if !valid_name(name) { return Some("Use letters, numbers, spaces and - _ . ( ) in the name.".into()); }
    if name.eq_ignore_ascii_case(source) { return Some("The new instance needs a different name than the original.".into()); }
    if Instance::dir(paths, name).exists() { return Some(format!("An instance named '{name}' already exists.")); }
    if t.mc.is_empty() { return Some("Choose a Minecraft version.".into()); }
    if locks().lock().unwrap().contains(&name.to_lowercase()) { return Some(format!("A migration to '{name}' is already running.")); }
    None
}

/// Creates the new instance from the plan. The original is only read. On cancel or any failure before
/// the final step the staging folder is removed and no instance appears.
pub async fn execute<B: Backend>(backend: &B, paths: &Paths, plan: &Plan, progress: &SharedProgress, cancel: &AtomicBool) -> Result<Report> {
    let t = &plan.target;
    if let Some(problem) = validate_target(paths, &plan.source, t) { bail!(problem); }
    let _lock = Lock::take(&t.name)?;
    let staging = staging_dir(paths, &t.name);
    let res = build(backend, paths, plan, &staging, progress, cancel).await;
    match res {
        Ok(mut report) => {
            // final move into place; refuse to overwrite anything that appeared meanwhile
            let dst = Instance::dir(paths, &t.name);
            if dst.exists() {
                let _ = std::fs::remove_dir_all(&staging);
                bail!("an instance named '{}' appeared while migrating; nothing was overwritten", t.name);
            }
            std::fs::rename(&staging, &dst).with_context(|| format!("moving the new instance into place ({})", dst.display()))?;
            report.report_path = dst.join("migration-report.txt");
            crate::shared::setup_new_instance(paths, &t.name);
            log(progress, format!("Created '{}'", t.name));
            Ok(report)
        }
        Err(e) => {
            log(progress, if is_cancelled(&e) { "Cancelled: removing the unfinished copy".to_string() } else { format!("Failed: {e:#}") });
            let _ = std::fs::remove_dir_all(&staging);
            Err(e)
        }
    }
}

async fn build<B: Backend>(backend: &B, paths: &Paths, plan: &Plan, staging: &Path, progress: &SharedProgress, cancel: &AtomicBool) -> Result<Report> {
    let t = &plan.target;
    let src_inst = Instance::load(paths, &plan.source)?;
    // a leftover staging folder can only be from an interrupted migration to the same name
    if staging.exists() { std::fs::remove_dir_all(staging).context("removing an old unfinished migration")?; }

    stage(progress, "Copying worlds, settings and files", 0);
    let (src_dir, dst_dir) = (Instance::dir(paths, &plan.source), staging.to_path_buf());
    let copied = tokio::task::spawn_blocking(move || copy_instance_files(&src_dir, &dst_dir)).await??;
    log(progress, format!("Copied {copied} files from '{}'", plan.source));
    check(cancel)?;

    // the new instance's settings: same RAM/Java/JVM/icon, new version, fresh stats
    let mut inst = src_inst.clone();
    inst.name = t.name.trim().to_string();
    inst.mc_version = t.mc.clone();
    inst.loader = None;
    inst.installed.retain(|m| m.kind != "mod");
    inst.playtime_secs = 0;
    inst.last_played = 0;
    inst.created = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    inst.library_id = None;
    inst.imported_from = Some(format!("Copy of '{}' (Minecraft {}{})", plan.source, plan.source_mc, plan.source_loader.as_deref().map(|l| format!(" {}", crate_cap(l))).unwrap_or_default()));
    if let Some(l) = &t.loader {
        if crate::loader::LoaderKind::parse(l).is_none() { bail!("unknown mod loader '{l}'"); }
    }
    std::fs::create_dir_all(staging.join("game/mods"))?;
    std::fs::write(staging.join("instance.json"), serde_json::to_vec_pretty(&inst)?)?;

    stage(progress, format!("Installing Minecraft {}{}", t.mc, t.loader.as_deref().map(|l| format!(" with {}", crate_cap(l))).unwrap_or_default()), 0);
    inst.loader = cancellable(cancel, backend.install_game(paths, &t.mc, t.loader.as_deref())).await?;
    std::fs::write(staging.join("instance.json"), serde_json::to_vec_pretty(&inst)?)?;

    // downloads: only what the user confirmed
    let jobs: Vec<&Entry> = plan.selected().collect();
    stage(progress, format!("Downloading {} mods", jobs.len()), jobs.len() as u64);
    let mods_dir = staging.join("game/mods");
    let mut taken: HashSet<String> = HashSet::new();
    let mut results: Vec<(usize, Result<String>)> = vec![];
    let work: Vec<(usize, &Entry, PathBuf)> = jobs.iter().enumerate().filter_map(|(i, e)| {
        let v = e.chosen_version()?;
        if !taken.insert(v.filename.to_lowercase()) { return None; }
        Some((i, *e, mods_dir.join(&v.filename)))
    }).collect();
    let tasks: Vec<BoxFuture<'_, (usize, Result<String>)>> = work.into_iter().map(|(i, e, dest)| {
        let v = e.chosen_version().expect("installable").clone();
        let disabled = e.disabled;
        let fut: BoxFuture<'_, (usize, Result<String>)> = Box::pin(async move { (i, download_one(backend, v, disabled, dest).await) });
        fut
    }).collect();
    let mut s = stream::iter(tasks).buffer_unordered(4);
    loop {
        check(cancel)?;
        tokio::select! {
            next = s.next() => match next {
                Some((i, r)) => {
                    match &r { Ok(f) => log(progress, format!("Downloaded {f}")), Err(e) => log(progress, format!("Failed {}: {e:#}", jobs[i].title())) }
                    tick(progress);
                    results.push((i, r));
                }
                None => break,
            },
            _ = tokio::time::sleep(Duration::from_millis(100)) => {}
        }
    }
    drop(s);
    check(cancel)?;

    // record what was installed, build the report
    let mut report = Report { source: plan.source.clone(), name: inst.name.clone(), mc: t.mc.clone(), loader: t.loader.clone(), warnings: plan.warnings.clone(), ..Default::default() };
    let ok: HashMap<usize, String> = results.iter().filter_map(|(i, r)| r.as_ref().ok().map(|f| (*i, f.clone()))).collect();
    let failed: HashMap<usize, String> = results.iter().filter_map(|(i, r)| r.as_ref().err().map(|e| (*i, format!("{e:#}")))).collect();
    let mut records = vec![];
    for (i, e) in jobs.iter().enumerate() {
        let v = e.chosen_version().expect("installable");
        let (outcome, detail) = if let Some(f) = ok.get(&i) {
            let pid = e.project_id().unwrap_or("");
            let mut m = match pid.strip_prefix(CF) { Some(id) => InstalledMod::new("curseforge", id, "mod", f), None => InstalledMod::new("modrinth", pid, "mod", f) };
            m.title = e.title();
            m.version = v.version_number.clone();
            m.enabled = !e.disabled;
            records.push(m);
            if e.ident == Ident::Dependency { report.dependencies += 1; ("dependency", format!("required by {}", e.required_by.join(", "))) }
            else { report.migrated += 1; ("migrated", String::new()) }
        } else if let Some(err) = failed.get(&i) {
            report.failed += 1;
            ("failed", err.clone())
        } else {
            report.skipped += 1;
            ("skipped", "same file as another mod".into())
        };
        report.mods.push(ModResult { name: e.title(), file: e.file.clone(), from: e.orig_version.clone(), to: v.version_number.clone(), outcome: outcome.into(), detail });
    }
    for e in plan.entries.iter().filter(|e| !(e.include && e.installable())) {
        // Unavailable = nothing exists for the target; anything else left out was the user's choice
        let unavailable = e.status == Status::Unavailable;
        if e.ident == Ident::Dependency && !unavailable { continue; } // an excluded dependency is just not installed
        if unavailable { report.unavailable += 1 } else { report.skipped += 1 }
        report.mods.push(ModResult { name: e.title(), file: e.file.clone(), from: e.orig_version.clone(), to: String::new(),
            outcome: if unavailable { "unavailable" } else { "skipped" }.into(), detail: e.note.clone() });
    }
    if report.failed > 0 { report.warnings.push(format!("{} mod(s) failed to download; see the report", report.failed)); }
    inst.installed.extend(records);
    std::fs::write(staging.join("instance.json"), serde_json::to_vec_pretty(&inst)?)?;
    report.log = progress.lock().map(|p| p.log.clone()).unwrap_or_default();
    std::fs::write(staging.join("migration-report.txt"), report_text(&report))?;
    std::fs::write(staging.join("migration-report.json"), serde_json::to_vec_pretty(&report)?)?;
    Ok(report)
}

/// Downloads one mod file, verifies it and applies the disabled state. A bad file is removed.
async fn download_one<B: Backend>(backend: &B, v: TargetVersion, disabled: bool, dest: PathBuf) -> Result<String> {
    backend.download(&v.url, &dest, v.sha1.as_deref()).await?;
    let (d2, s1, s5, size) = (dest.clone(), v.sha1.clone(), v.sha512.clone(), v.size);
    if let Err(err) = tokio::task::spawn_blocking(move || verify_file(&d2, s1.as_deref(), s5.as_deref(), size)).await? {
        let _ = std::fs::remove_file(&dest);
        return Err(err);
    }
    if disabled {
        let mut off = dest.clone().into_os_string();
        off.push(".disabled");
        std::fs::rename(&dest, PathBuf::from(off))?;
    }
    Ok(v.filename)
}

/// Human-readable migration report.
pub fn report_text(r: &Report) -> String {
    let loader = r.loader.as_deref().map(crate_cap).unwrap_or_else(|| "Vanilla".into());
    let mut s = format!(
        "STClient migration report\n=========================\n\nFrom:   {}\nTo:     {} (Minecraft {} {})\n\nMigrated mods:     {}\nDependencies added: {}\nUnavailable:       {}\nSkipped:           {}\nFailed:            {}\n",
        r.source, r.name, r.mc, loader, r.migrated, r.dependencies, r.unavailable, r.skipped, r.failed
    );
    if !r.warnings.is_empty() {
        s.push_str("\nWarnings\n--------\n");
        for w in &r.warnings { s.push_str(&format!("- {w}\n")); }
    }
    s.push_str("\nMods\n----\n");
    for m in &r.mods {
        let ver = if m.to.is_empty() { m.from.clone() } else if m.from.is_empty() || m.from == m.to { m.to.clone() } else { format!("{} -> {}", m.from, m.to) };
        s.push_str(&format!("[{:<11}] {} {}{}\n", m.outcome, m.name, ver, if m.detail.is_empty() { String::new() } else { format!("  ({})", m.detail) }));
    }
    s.push_str("\nLog\n---\n");
    for l in &r.log { s.push_str(&format!("{l}\n")); }
    s
}

#[cfg(test)]
mod tests;
