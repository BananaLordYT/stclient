use crate::paths::Paths;
use std::path::PathBuf;
use std::process::Command;

pub struct JavaInstall {
    pub path: PathBuf,
    pub major: u32,
}

const EXE: &str = if cfg!(windows) { "java.exe" } else { "java" };

fn probe(path: &PathBuf) -> Option<u32> {
    let out = crate::hide_console(Command::new(path).arg("-version")).output().ok()?;
    let s = String::from_utf8_lossy(&out.stderr).into_owned();
    let v = s.split('"').nth(1)?;
    let mut parts = v.split(|c| matches!(c, '.' | '_' | '-' | '+'));
    let first: u32 = parts.next()?.parse().ok()?;
    if first == 1 { parts.next()?.parse().ok() } else { Some(first) } // "1.8.0" -> 8
}

fn candidates(paths: &Paths) -> Vec<PathBuf> {
    let mut c: Vec<PathBuf> = vec![PathBuf::from(EXE)]; // whatever is on PATH
    if let Ok(h) = std::env::var("JAVA_HOME") { c.push(PathBuf::from(h).join("bin").join(EXE)); }
    let mut roots: Vec<(PathBuf, Vec<&str>)> = vec![
        (paths.java(), vec!["bin"]),
        (PathBuf::from("/usr/lib/jvm"), vec!["bin"]),
        (PathBuf::from("/Library/Java/JavaVirtualMachines"), vec!["Contents", "Home", "bin"]),
    ];
    for r in ["Java", "Eclipse Adoptium", "Microsoft", "Zulu", "BellSoft"] {
        roots.push((PathBuf::from(r"C:\Program Files").join(r), vec!["bin"]));
    }
    for (root, sub) in roots {
        let Ok(rd) = std::fs::read_dir(&root) else { continue };
        for e in rd.flatten() {
            let mut p = e.path();
            for s in &sub { p = p.join(s); }
            c.push(p.join(EXE));
        }
    }
    c
}

pub fn detect(paths: &Paths) -> Vec<JavaInstall> {
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for c in candidates(paths) {
        if let Some(major) = probe(&c) {
            let key = std::fs::canonicalize(&c).unwrap_or_else(|_| c.clone());
            if seen.insert((key, major)) { out.push(JavaInstall { path: c, major }); }
        }
    }
    out.sort_by_key(|j| j.major);
    out
}

/// Exact major match first, otherwise the smallest newer one.
pub fn pick(installs: &[JavaInstall], required: u32) -> Option<&JavaInstall> {
    installs.iter().find(|j| j.major == required).or_else(|| installs.iter().find(|j| j.major > required))
}

/// An installed Java for `required`, or a built-in one that is downloaded now. With `exact`, a newer
/// Java is only used when the right one cannot be downloaded: Forge often breaks on newer versions.
pub async fn find_or_download(paths: &Paths, http: &reqwest::Client, required: u32, exact: bool) -> anyhow::Result<PathBuf> {
    let all = detect(paths);
    let found = pick(&all, required);
    if let Some(j) = found.filter(|j| good_enough(j.major, required, exact)) { return Ok(j.path.clone()); }
    eprintln!("Java {required} not found; downloading a built-in Java {required}");
    match (download_runtime(paths, http, required, None).await, found) {
        (Err(e), Some(j)) => { eprintln!("Java {required}: {e:#}; using Java {}", j.major); Ok(j.path.clone()) }
        (r, _) => r,
    }
}

fn good_enough(major: u32, required: u32, exact: bool) -> bool { major == required || (!exact && major > required) }

// ---------------- settings (Settings -> Java) ----------------

/// Global Java preferences, stored in java.json in the data folder.
#[derive(serde::Serialize, serde::Deserialize, Clone, Default, Debug, PartialEq)]
pub struct Settings {
    /// Major version -> Java executable to use for it (overrides auto-detection).
    #[serde(default)]
    pub overrides: std::collections::BTreeMap<u32, PathBuf>,
    /// Extra JVM arguments for instances that have none of their own.
    #[serde(default)]
    pub jvm_args: String,
    /// Default memory for new instances (MB); 0 = launcher default.
    #[serde(default)]
    pub default_min_ram_mb: u32,
    #[serde(default)]
    pub default_max_ram_mb: u32,
}

impl Settings {
    fn file(paths: &Paths) -> PathBuf { paths.root.join("java.json") }
    pub fn load(paths: &Paths) -> Self {
        std::fs::read(Self::file(paths)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub fn save(&self, paths: &Paths) -> anyhow::Result<()> {
        std::fs::create_dir_all(&paths.root)?;
        std::fs::write(Self::file(paths), serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }
    pub fn path_for(&self, major: u32) -> Option<PathBuf> {
        self.overrides.get(&major).filter(|p| p.exists() || p.components().count() == 1).cloned()
    }
}

/// Java versions Minecraft needs: 8 (≤1.16), 17 (1.17–1.20.4), 21 (1.20.5–1.21.x), 25 (26.x).
pub const MAJORS: [u32; 4] = [8, 17, 21, 25];

/// Built-in runtimes STClient downloaded (folders under java/).
pub fn builtin(paths: &Paths) -> Vec<JavaInstall> {
    detect(paths).into_iter().filter(|j| j.path.starts_with(paths.java())).collect()
}

pub fn version_of(path: &PathBuf) -> Option<u32> { probe(path) }

fn adoptium_os() -> &'static str {
    if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "mac" } else { "linux" }
}
fn adoptium_arch() -> &'static str {
    match std::env::consts::ARCH { "aarch64" => "aarch64", "x86" => "x32", _ => "x64" }
}

/// Downloads Eclipse Temurin (Adoptium) Java `major` into the data folder and returns its java executable.
pub async fn download_runtime(paths: &Paths, http: &reqwest::Client, major: u32, progress: Option<&crate::progress::Handle>) -> anyhow::Result<PathBuf> {
    use anyhow::Context;
    use sha2::Digest;
    let own;
    let h = match progress { Some(h) => h, None => { own = crate::progress::start(format!("Downloading Java {major}"), 0); &own } };
    let url = format!("https://api.adoptium.net/v3/assets/latest/{major}/hotspot");
    let list: serde_json::Value = http.get(&url)
        .query(&[("architecture", adoptium_arch()), ("image_type", "jre"), ("os", adoptium_os()), ("vendor", "eclipse")])
        .send().await?.error_for_status().context("Java download service")?.json().await?;
    let pkg = list.get(0).map(|a| &a["binary"]["package"]).filter(|p| p["link"].is_string())
        .with_context(|| format!("no Java {major} is available for this system"))?;
    let link = pkg["link"].as_str().unwrap_or_default().to_string();
    let name = pkg["name"].as_str().unwrap_or("java.tar.gz").to_string();
    let checksum = pkg["checksum"].as_str().unwrap_or_default().to_ascii_lowercase();
    let size = pkg["size"].as_u64().unwrap_or(0);
    h.label(format!("Downloading Java {major}"));
    let mut resp = http.get(&link).timeout(std::time::Duration::from_secs(900)).send().await?.error_for_status()?;
    let mut data = Vec::with_capacity(size as usize);
    while let Some(chunk) = resp.chunk().await? {
        data.extend_from_slice(&chunk);
        h.set(data.len() as u64, size);
    }
    if !checksum.is_empty() && hex::encode(sha2::Sha256::digest(&data)) != checksum {
        anyhow::bail!("the Java download is corrupted (checksum mismatch); try again");
    }
    h.label(format!("Installing Java {major}"));
    let root = paths.java();
    let staging = root.join(format!(".staging-{major}"));
    let final_dir = root.join(format!("java-{major}"));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;
    let tmp = staging.join(&name);
    std::fs::write(&tmp, &data)?;
    drop(data);
    let unpack = staging.join("x");
    if name.ends_with(".zip") {
        crate::archive::extract(&tmp, &unpack, 2 << 30, |_| true, None)?;
    } else {
        let f = std::fs::File::open(&tmp)?;
        let mut a = tar::Archive::new(flate2::read::GzDecoder::new(f));
        std::fs::create_dir_all(&unpack)?;
        for e in a.entries()? {
            let mut e = e?;
            let p = e.path()?.into_owned();
            if crate::archive::safe_rel(&p.to_string_lossy()).is_none() { anyhow::bail!("unsafe path in the Java archive"); }
            e.unpack_in(&unpack)?;
        }
    }
    // the archive holds one folder (jdk-21.0.5+11-jre); macOS adds Contents/Home
    let top = std::fs::read_dir(&unpack)?.flatten().map(|e| e.path()).find(|p| p.is_dir()).context("empty Java archive")?;
    let home = if top.join("Contents/Home").is_dir() { top.join("Contents/Home") } else { top };
    let _ = std::fs::remove_dir_all(&final_dir);
    std::fs::rename(&home, &final_dir).or_else(|_| crate::instance::copy_dir(&home, &final_dir))?;
    let _ = std::fs::remove_dir_all(&staging);
    let exe = final_dir.join("bin").join(EXE);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(rd) = std::fs::read_dir(final_dir.join("bin")) {
            for e in rd.flatten() { let _ = std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(0o755)); }
        }
        let _ = std::fs::set_permissions(final_dir.join("lib").join("jspawnhelper"), std::fs::Permissions::from_mode(0o755));
    }
    if probe(&exe).is_none() { anyhow::bail!("the downloaded Java does not start on this system"); }
    Ok(exe)
}

/// Removes a built-in runtime (only folders inside the data folder's java/).
pub fn remove_builtin(paths: &Paths, exe: &std::path::Path) -> anyhow::Result<()> {
    let root = paths.java();
    let dir = exe.parent().and_then(|b| b.parent()).filter(|d| d.starts_with(&root) && *d != root)
        .ok_or_else(|| anyhow::anyhow!("only built-in Java can be removed here"))?;
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forge_gets_exactly_the_java_it_needs() {
        assert!(good_enough(17, 17, true) && good_enough(17, 17, false));
        assert!(good_enough(25, 17, false), "vanilla and Fabric run on newer Java");
        assert!(!good_enough(25, 17, true), "Forge 1.18.2 does not get Java 25");
        assert!(!good_enough(8, 17, false));
    }
}
