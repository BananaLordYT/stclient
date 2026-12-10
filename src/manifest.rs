use crate::paths::Paths;
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::{collections::{HashMap, HashSet}, time::Duration};

pub const MANIFEST_URL: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

#[derive(Deserialize)]
pub struct VersionManifest {
    pub latest: Latest,
    pub versions: Vec<VersionEntry>,
}
#[derive(Deserialize)]
pub struct Latest {
    pub release: String,
    pub snapshot: String,
}
#[derive(Deserialize, Clone)]
pub struct VersionEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
    pub sha1: Option<String>,
}

// ---- per-version metadata ----
/// A version JSON exactly as published. Loader profiles (Fabric, Forge...) only fill part of it
/// and point at a vanilla parent through `inheritsFrom`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawMeta {
    pub id: String,
    pub inherits_from: Option<String>,
    pub main_class: Option<String>,
    pub asset_index: Option<AssetIndexRef>,
    pub downloads: Option<Downloads>,
    #[serde(default)]
    pub libraries: Vec<Library>,
    pub arguments: Option<Arguments>,
    pub minecraft_arguments: Option<String>, // legacy (<1.13)
    pub java_version: Option<JavaVersion>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
}

/// Fully resolved version (parents merged in).
pub struct VersionMeta {
    pub id: String,
    pub jar_id: String, // vanilla version that owns the client jar + natives
    pub main_class: String,
    pub asset_index: AssetIndexRef,
    pub downloads: Downloads,
    pub libraries: Vec<Library>,
    pub arguments: Option<Arguments>,
    pub minecraft_arguments: Option<String>,
    pub java_version: Option<JavaVersion>,
    pub kind: String,
}

impl RawMeta {
    fn into_base(self) -> Result<VersionMeta> {
        Ok(VersionMeta {
            jar_id: self.id.clone(),
            id: self.id,
            main_class: self.main_class.context("version has no mainClass")?,
            asset_index: self.asset_index.context("version has no assetIndex")?,
            downloads: self.downloads.context("version has no downloads")?,
            libraries: self.libraries,
            arguments: self.arguments,
            minecraft_arguments: self.minecraft_arguments,
            java_version: self.java_version,
            kind: self.kind.unwrap_or_else(|| "release".into()),
        })
    }

    fn merge_onto(self, parent: VersionMeta) -> VersionMeta {
        let RawMeta { id, main_class, asset_index, downloads, libraries, arguments, minecraft_arguments, java_version, kind, .. } = self;
        // Child libraries win over parent ones with the same group:artifact[:classifier].
        let child_keys: HashSet<String> = libraries.iter().map(|l| l.key()).collect();
        let mut libs = libraries;
        libs.extend(parent.libraries.into_iter().filter(|l| !child_keys.contains(&l.key())));
        let arguments = match (parent.arguments, arguments) {
            (None, None) => None,
            (Some(p), None) => Some(p),
            (None, Some(c)) => Some(c),
            (Some(mut p), Some(c)) => {
                p.jvm.extend(c.jvm);
                p.game.extend(c.game);
                Some(p)
            }
        };
        VersionMeta {
            id,
            jar_id: parent.jar_id,
            main_class: main_class.unwrap_or(parent.main_class),
            asset_index: asset_index.unwrap_or(parent.asset_index),
            downloads: downloads.unwrap_or(parent.downloads),
            libraries: libs,
            arguments,
            minecraft_arguments: minecraft_arguments.or(parent.minecraft_arguments),
            java_version: java_version.or(parent.java_version),
            kind: kind.unwrap_or(parent.kind),
        }
    }
}

/// Load an installed version from disk, following `inheritsFrom` chains.
pub fn resolve(paths: &Paths, id: &str) -> Result<VersionMeta> {
    resolve_depth(paths, id, 0)
}
fn resolve_depth(paths: &Paths, id: &str, depth: u32) -> Result<VersionMeta> {
    if depth > 5 { bail!("version inheritance loop at '{id}'"); }
    let p = paths.version_dir(id).join(format!("{id}.json"));
    let bytes = std::fs::read(&p).with_context(|| format!("version '{id}' is not installed"))?;
    let raw: RawMeta = serde_json::from_slice(&bytes).with_context(|| format!("bad version json for '{id}'"))?;
    match raw.inherits_from.clone() {
        None => raw.into_base(),
        Some(pid) => Ok(raw.merge_onto(resolve_depth(paths, &pid, depth + 1)?)),
    }
}

#[derive(Deserialize)]
pub struct AssetIndexRef {
    pub id: String,
    pub sha1: String,
    pub size: u64,
    pub url: String,
}
#[derive(Deserialize)]
pub struct Downloads {
    pub client: FileRef,
}
#[derive(Deserialize)]
pub struct FileRef {
    pub sha1: String,
    pub size: u64,
    pub url: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaVersion {
    pub major_version: u32,
}
#[derive(Deserialize, Clone)]
pub struct Artifact {
    pub path: String,
    pub sha1: Option<String>,
    pub size: Option<u64>,
    #[serde(default)]
    pub url: String, // empty = provided by a loader installer, not downloadable
}
#[derive(Deserialize)]
pub struct LibDownloads {
    pub artifact: Option<Artifact>,
    pub classifiers: Option<HashMap<String, Artifact>>,
}
#[derive(Deserialize)]
pub struct Library {
    pub name: String,
    pub downloads: Option<LibDownloads>,
    pub rules: Option<Vec<Rule>>,
    pub natives: Option<HashMap<String, String>>, // legacy natives
    pub url: Option<String>,                      // maven base url (Fabric/Quilt style libs)
}
#[derive(Deserialize, Default)]
pub struct Arguments {
    #[serde(default)]
    pub game: Vec<Arg>,
    #[serde(default)]
    pub jvm: Vec<Arg>,
}
#[derive(Deserialize)]
#[serde(untagged)]
pub enum Arg {
    Plain(String),
    Conditional { rules: Vec<Rule>, value: OneOrMany },
}
#[derive(Deserialize)]
#[serde(untagged)]
pub enum OneOrMany {
    One(String),
    Many(Vec<String>),
}
#[derive(Deserialize)]
pub struct Rule {
    pub action: String,
    pub os: Option<OsRule>,
    pub features: Option<HashMap<String, bool>>,
}
#[derive(Deserialize)]
pub struct OsRule {
    pub name: Option<String>,
    pub arch: Option<String>,
}

pub fn current_os() -> &'static str {
    if cfg!(target_os = "windows") { "windows" } else if cfg!(target_os = "macos") { "osx" } else { "linux" }
}
fn current_arch() -> &'static str {
    if cfg!(target_arch = "x86") { "x86" } else if cfg!(target_arch = "aarch64") { "arm64" } else { "x86_64" }
}

impl Rule {
    fn matches(&self) -> bool {
        if let Some(os) = &self.os {
            if os.name.as_deref().is_some_and(|n| n != current_os()) { return false; }
            if os.arch.as_deref().is_some_and(|a| a != current_arch()) { return false; }
        }
        // We enable no optional features (demo mode, custom resolution, ...).
        if let Some(f) = &self.features {
            if f.values().any(|v| *v) { return false; }
        }
        true
    }
}

/// Mojang rule semantics: no rules = allowed; otherwise last matching rule wins, default deny.
pub fn rules_allow(rules: &[Rule]) -> bool {
    if rules.is_empty() { return true; }
    let mut allowed = false;
    for r in rules {
        if r.matches() { allowed = r.action == "allow"; }
    }
    allowed
}

/// "group:artifact:version[:classifier][@ext]" -> maven repository path.
pub fn maven_path(name: &str) -> Option<String> {
    let (coords, ext) = name.split_once('@').unwrap_or((name, "jar"));
    let p: Vec<&str> = coords.split(':').collect();
    if p.len() < 3 { return None; }
    let (g, a, v) = (p[0].replace('.', "/"), p[1], p[2]);
    let file = match p.get(3) {
        Some(c) => format!("{a}-{v}-{c}.{ext}"),
        None => format!("{a}-{v}.{ext}"),
    };
    Some(format!("{g}/{a}/{v}/{file}"))
}

impl Library {
    pub fn allowed(&self) -> bool {
        self.rules.as_deref().map_or(true, rules_allow)
    }
    /// group:artifact[:classifier] without the version, for de-duplication.
    pub fn key(&self) -> String {
        let p: Vec<&str> = self.name.split(':').collect();
        match p.len() {
            0..=2 => self.name.clone(),
            3 => format!("{}:{}", p[0], p[1]),
            _ => format!("{}:{}:{}", p[0], p[1], p[3]),
        }
    }
    pub fn artifact(&self) -> Option<Artifact> {
        if let Some(a) = self.downloads.as_ref().and_then(|d| d.artifact.clone()) { return Some(a); }
        let path = maven_path(&self.name)?;
        let base = self.url.as_deref()?.trim_end_matches('/');
        Some(Artifact { url: format!("{base}/{path}"), path, sha1: None, size: None })
    }
    /// Legacy (pre-1.13) native jar for this OS, if any.
    pub fn native_artifact(&self) -> Option<Artifact> {
        let key = self.natives.as_ref()?.get(current_os())?;
        let key = key.replace("${arch}", if cfg!(target_pointer_width = "64") { "64" } else { "32" });
        self.downloads.as_ref()?.classifiers.as_ref()?.get(&key).cloned()
    }
}

pub async fn fetch_manifest(paths: &Paths, http: &reqwest::Client) -> Result<VersionManifest> {
    let cache = paths.cache().join("version_manifest.json");
    // Fresh cache (< 1h) is used as-is.
    if let Ok(meta) = tokio::fs::metadata(&cache).await {
        let fresh = meta.modified().ok().and_then(|m| m.elapsed().ok()).is_some_and(|a| a < Duration::from_secs(3600));
        if fresh {
            if let Ok(b) = tokio::fs::read(&cache).await {
                if let Ok(m) = serde_json::from_slice(&b) { return Ok(m); }
            }
        }
    }
    let net = async {
        let bytes = http.get(MANIFEST_URL).send().await?.error_for_status()?.bytes().await?;
        let m: VersionManifest = serde_json::from_slice(&bytes)?;
        tokio::fs::create_dir_all(paths.cache()).await?;
        tokio::fs::write(&cache, &bytes).await?;
        anyhow::Ok(m)
    }
    .await;
    match net {
        Ok(m) => Ok(m),
        // Offline? fall back to a stale cache.
        Err(e) => match tokio::fs::read(&cache).await.ok().and_then(|b| serde_json::from_slice(&b).ok()) {
            Some(m) => Ok(m),
            None => Err(e),
        },
    }
}
