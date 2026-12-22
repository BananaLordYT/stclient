use crate::{download::{download_all, Job}, install, instance::Loader, java, paths::Paths};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::{collections::{HashMap, HashSet}, path::{Path, PathBuf}, process::Command};

#[derive(clap::ValueEnum, Clone, Copy, PartialEq)]
pub enum LoaderKind {
    Fabric,
    Quilt,
    Forge,
    Neoforge,
}

impl LoaderKind {
    pub const ALL: [LoaderKind; 4] = [Self::Fabric, Self::Quilt, Self::Forge, Self::Neoforge];
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fabric => "fabric",
            Self::Quilt => "quilt",
            Self::Forge => "forge",
            Self::Neoforge => "neoforge",
        }
    }
}

const FABRIC_META: &str = "https://meta.fabricmc.net/v2";
const QUILT_META: &str = "https://meta.quiltmc.org/v3";
const FORGE_PROMOS: &str = "https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json";
const NEOFORGE_VERSIONS: &str = "https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge";

/// Installs a mod loader on top of vanilla `mc` and returns what the instance should launch.
pub async fn install_loader(
    paths: &Paths,
    http: &reqwest::Client,
    kind: LoaderKind,
    mc: &str,
    version: Option<&str>,
    java_override: Option<PathBuf>,
) -> Result<Loader> {
    let vanilla = install::install_version(paths, http, mc, false).await?;
    let (version_id, loader_version) = match kind {
        LoaderKind::Fabric => install_meta_loader(paths, http, FABRIC_META, "Fabric", mc, version).await?,
        LoaderKind::Quilt => install_meta_loader(paths, http, QUILT_META, "Quilt", mc, version).await?,
        LoaderKind::Forge | LoaderKind::Neoforge => {
            let required = vanilla.java_version.as_ref().map_or(8, |j| j.major_version);
            let java = match java_override {
                Some(p) => p,
                None => {
                    let all = java::detect(paths);
                    java::pick(&all, required).map(|j| j.path.clone()).with_context(|| format!("Java {required} is needed to run the installer"))?
                }
            };
            install_with_installer(paths, http, kind, mc, version, java).await?
        }
    };
    install::finalize(paths, http, &version_id, false).await?;
    Ok(Loader { kind: kind.as_str().into(), version: loader_version, version_id })
}

// ---------- Fabric / Quilt: a ready-made profile json from the meta API ----------

#[derive(Deserialize)]
struct MetaItem {
    loader: MetaLoader,
}
#[derive(Deserialize)]
struct MetaLoader {
    version: String,
    stable: Option<bool>,
}

async fn install_meta_loader(
    paths: &Paths,
    http: &reqwest::Client,
    base: &str,
    name: &str,
    mc: &str,
    version: Option<&str>,
) -> Result<(String, String)> {
    let lv = match version {
        Some(v) => v.to_string(),
        None => {
            let items: Vec<MetaItem> = http.get(format!("{base}/versions/loader/{mc}")).send().await?.error_for_status()?.json().await?;
            items
                .iter()
                .map(|i| &i.loader)
                .find(|l| l.stable.unwrap_or(true) && !l.version.contains('-'))
                .or_else(|| items.first().map(|i| &i.loader))
                .with_context(|| format!("{name} does not support Minecraft {mc}"))?
                .version
                .clone()
        }
    };
    let text = http
        .get(format!("{base}/versions/loader/{mc}/{lv}/profile/json"))
        .send()
        .await?
        .error_for_status()
        .with_context(|| format!("{name} {lv} is not available for {mc}"))?
        .text()
        .await?;
    let v: serde_json::Value = serde_json::from_str(&text)?;
    let id = v["id"].as_str().context("loader profile has no id")?.to_string();
    let dir = paths.version_dir(&id);
    tokio::fs::create_dir_all(&dir).await?;
    tokio::fs::write(dir.join(format!("{id}.json")), &text).await?;
    Ok((id, lv))
}

// ---------- Forge / NeoForge: run the official installer headless ----------

fn list_versions(paths: &Paths) -> HashSet<String> {
    std::fs::read_dir(paths.versions())
        .map(|rd| rd.flatten().filter_map(|e| e.file_name().into_string().ok()).collect())
        .unwrap_or_default()
}

async fn forge_version(http: &reqwest::Client, mc: &str) -> Result<String> {
    #[derive(Deserialize)]
    struct Promos {
        promos: HashMap<String, String>,
    }
    let p: Promos = http.get(FORGE_PROMOS).send().await?.error_for_status()?.json().await?;
    p.promos
        .get(&format!("{mc}-recommended"))
        .or_else(|| p.promos.get(&format!("{mc}-latest")))
        .cloned()
        .with_context(|| format!("Forge does not support Minecraft {mc}"))
}

async fn neoforge_version(http: &reqwest::Client, mc: &str) -> Result<String> {
    #[derive(Deserialize)]
    struct Vers {
        versions: Vec<String>,
    }
    // MC 1.21.1 -> NeoForge 21.1.x ; MC 1.21 -> 21.0.x
    let mut it = mc.split('.');
    let _one = it.next();
    let minor = it.next().context("unexpected Minecraft version")?;
    let prefix = format!("{minor}.{}.", it.next().unwrap_or("0"));
    let v: Vers = http.get(NEOFORGE_VERSIONS).send().await?.error_for_status()?.json().await?;
    let matching: Vec<&String> = v.versions.iter().filter(|x| x.starts_with(&prefix)).collect();
    matching
        .iter()
        .rev()
        .find(|x| !x.contains("beta"))
        .or_else(|| matching.last())
        .map(|x| x.to_string())
        .with_context(|| format!("NeoForge does not support Minecraft {mc}"))
}

fn run_installer(java: &Path, jar: &Path, root: &Path) -> Result<()> {
    std::fs::create_dir_all(root)?;
    let lp = root.join("launcher_profiles.json"); // installers refuse to run without it
    if !lp.exists() { std::fs::write(&lp, r#"{"profiles":{},"version":3}"#)?; }
    let st = crate::hide_console(&mut Command::new(java)).arg("-jar").arg(jar).arg("--installClient").arg(root).status().context("could not start Java")?;
    if !st.success() { bail!("loader installer failed ({st})"); }
    Ok(())
}

async fn install_with_installer(
    paths: &Paths,
    http: &reqwest::Client,
    kind: LoaderKind,
    mc: &str,
    version: Option<&str>,
    java: PathBuf,
) -> Result<(String, String)> {
    let (lv, url, expected) = if kind == LoaderKind::Forge {
        let fv = match version { Some(v) => v.to_string(), None => forge_version(http, mc).await? };
        let full = format!("{mc}-{fv}");
        (fv, format!("https://maven.minecraftforge.net/net/minecraftforge/forge/{full}/forge-{full}-installer.jar"), format!("{mc}-forge-{}", full.trim_start_matches(&format!("{mc}-"))))
    } else {
        let nv = match version { Some(v) => v.to_string(), None => neoforge_version(http, mc).await? };
        (nv.clone(), format!("https://maven.neoforged.net/releases/net/neoforged/neoforge/{nv}/neoforge-{nv}-installer.jar"), format!("neoforge-{nv}"))
    };

    let jar = paths.cache().join("installers").join(format!("{}-{lv}-installer.jar", kind.as_str()));
    download_all(http, vec![Job { url, dest: jar.clone(), sha1: None, size: None }], false, "installer").await?;

    let before = list_versions(paths);
    let root = paths.root.clone();
    tokio::task::spawn_blocking(move || run_installer(&java, &jar, &root)).await??;
    let after = list_versions(paths);

    let id = if after.contains(&expected) {
        expected
    } else {
        after
            .difference(&before)
            .find(|n| n.to_lowercase().contains(kind.as_str()))
            .cloned()
            .context("installer finished but no new version appeared")?
    };
    Ok((id, lv))
}
