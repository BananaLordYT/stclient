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
    pub fn label(self) -> &'static str {
        match self { Self::Fabric => "Fabric", Self::Quilt => "Quilt", Self::Forge => "Forge", Self::Neoforge => "NeoForge" }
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
    // one at a time: two installers writing the same libraries make each other fail
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE.lock().await;
    let vanilla = install::install_version(paths, http, mc, false).await?;
    let (version_id, loader_version) = match kind {
        LoaderKind::Fabric => install_meta_loader(paths, http, FABRIC_META, "Fabric", mc, version).await?,
        LoaderKind::Quilt => install_meta_loader(paths, http, QUILT_META, "Quilt", mc, version).await?,
        LoaderKind::Forge | LoaderKind::Neoforge => {
            let required = vanilla.java_version.as_ref().map_or(8, |j| j.major_version);
            let java = match java_override {
                Some(p) => p,
                None => match java::Settings::load(paths).path_for(required) {
                    Some(p) => p,
                    None => java::find_or_download(paths, http, required, true).await.with_context(|| format!("Java {required} is needed to run the installer"))?,
                },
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

/// How NeoForge versions for a Minecraft version start: 1.21.1 -> "21.1.", 1.21 -> "21.0.",
/// 26.4.1 -> "26.4.1.", 26.4 -> "26.4.0.".
fn neoforge_prefix(mc: &str) -> Option<String> {
    let mut it = mc.split('.');
    let (first, minor, patch) = (it.next()?, it.next()?, it.next().unwrap_or("0"));
    Some(if first == "1" { format!("{minor}.{patch}.") } else { format!("{first}.{minor}.{patch}.") })
}

async fn neoforge_version(http: &reqwest::Client, mc: &str) -> Result<String> {
    #[derive(Deserialize)]
    struct Vers {
        versions: Vec<String>,
    }
    let prefix = neoforge_prefix(mc).context("unexpected Minecraft version")?;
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

/// Runs an official installer headless. Its output is kept next to the installer; on failure the
/// error says what the installer complained about.
fn run_installer(java: &Path, jar: &Path, root: &Path) -> Result<()> {
    std::fs::create_dir_all(root)?;
    let lp = root.join("launcher_profiles.json"); // installers refuse to run without it
    if !lp.exists() { std::fs::write(&lp, r#"{"profiles":{},"version":3}"#)?; }
    let mut cmd = Command::new(java);
    // installers write a log into the folder they run in
    if let Some(d) = jar.parent() { cmd.current_dir(d); }
    let out = crate::hide_console(&mut cmd).arg("-jar").arg(jar).arg("--installClient").arg(root).output().context("could not start Java")?;
    if out.status.success() { return Ok(()); }
    let text = [out.stdout, out.stderr].iter().map(|b| String::from_utf8_lossy(b).into_owned()).collect::<Vec<_>>().join("\n");
    let log = jar.with_extension("failed.log");
    let _ = std::fs::write(&log, &text);
    bail!("the loader's installer failed ({}): {}. Full log: {}", out.status, installer_reason(&text), log.display())
}

/// The lines of an installer's output that say why it failed (it prints thousands of file names too).
fn installer_reason(text: &str) -> String {
    let noise = |l: &str| l.ends_with(".class") || ["Cant Find", "Patching", "Data ", "at ", "Reading patch", "Considering", "Downloading library"].iter().any(|p| l.starts_with(p));
    let telling = |l: &str| { let l = l.to_lowercase(); ["exception", "error", "fail", "invalid", "no space", "denied"].iter().any(|w| l.contains(w)) };
    let mut lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !noise(l) && telling(l)).collect();
    lines.dedup();
    if lines.is_empty() { lines = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect(); }
    if lines.is_empty() { return "it did not say why".into(); }
    lines[lines.len().saturating_sub(3)..].join("; ").chars().take(400).collect()
}

/// The libraries an installer is going to download, from its install_profile.json and version.json.
fn installer_libraries(paths: &Paths, jar: &Path) -> Result<Vec<Job>> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(jar)?).context("the installer is damaged")?;
    let mut jobs = vec![];
    for name in ["install_profile.json", "version.json"] {
        let Ok(f) = zip.by_name(name) else { continue };
        let v: serde_json::Value = serde_json::from_reader(f)?;
        for l in v["libraries"].as_array().into_iter().flatten() {
            let a = &l["downloads"]["artifact"];
            // no URL: the file is inside the installer
            let (Some(path), Some(url)) = (a["path"].as_str(), a["url"].as_str().filter(|u| u.starts_with("https://"))) else { continue };
            let Some(rel) = crate::archive::safe_rel(path) else { continue };
            jobs.push(Job { url: url.into(), dest: paths.libraries().join(rel), sha1: a["sha1"].as_str().map(String::from), size: a["size"].as_u64() });
        }
    }
    Ok(jobs)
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
    // The installer gives up on the first failed download, so fetch its libraries here first (checked
    // and retried). Whatever is still missing, it downloads itself.
    match installer_libraries(paths, &jar) {
        Ok(jobs) => if let Err(e) = download_all(http, jobs, true, &format!("Downloading {} libraries", kind.label())).await { eprintln!("{e:#}"); },
        Err(e) => {
            let _ = std::fs::remove_file(&jar); // fetched again next time
            return Err(e);
        }
    }
    let _task = crate::progress::start(format!("Installing {} {lv} (can take a minute)", kind.label()), 0);
    const TRIES: u32 = 3;
    for n in 1..=TRIES {
        let (java, jar, root) = (java.clone(), jar.clone(), paths.root.clone());
        match tokio::task::spawn_blocking(move || run_installer(&java, &jar, &root)).await? {
            Ok(()) => break,
            Err(e) if n == TRIES => return Err(e),
            Err(e) => eprintln!("{e:#}; trying again"),
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn neoforge_version_numbers() {
        for (mc, p) in [("1.21.1", "21.1."), ("1.21", "21.0."), ("26.4", "26.4.0."), ("26.4.1", "26.4.1.")] { assert_eq!(neoforge_prefix(mc).as_deref(), Some(p)); }
        assert_eq!(neoforge_prefix("26"), None);
    }

    #[test]
    fn says_why_an_installer_failed() {
        let log = "Considering library a:b:1\n  Downloading library from https://x/error.jar\nCant Find Class: a/FooException\n  net/minecraft/ReportedException.class\nThese libraries failed to download. Try again.\norg.ow2.asm:asm:9.6\nThere was an error during installation\n";
        assert_eq!(installer_reason(log), "These libraries failed to download. Try again.; There was an error during installation");
        assert_eq!(installer_reason("one\ntwo\n"), "one; two");
        assert_eq!(installer_reason(""), "it did not say why");
    }

    #[test]
    fn reads_the_libraries_of_an_installer() {
        let root = std::env::temp_dir().join(format!("stclient-installer-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let paths = Paths { root: root.clone() };
        let jar = root.join("i.jar");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&jar).unwrap());
        z.start_file("install_profile.json", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(br#"{"libraries":[{"downloads":{"artifact":{"path":"a/a.jar","url":"https://maven.example/a.jar","sha1":"ab","size":3}}},
            {"downloads":{"artifact":{"path":"inside.jar","url":""}}},{"downloads":{"artifact":{"path":"../../evil.jar","url":"https://maven.example/e.jar"}}},{"name":"old"}]}"#).unwrap();
        z.finish().unwrap();
        let jobs = installer_libraries(&paths, &jar).unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!((jobs[0].dest.clone(), jobs[0].size), (paths.libraries().join("a/a.jar"), Some(3)));
        std::fs::write(&jar, "broken").unwrap();
        assert!(installer_libraries(&paths, &jar).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
