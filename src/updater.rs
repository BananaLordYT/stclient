//! Automatic updates from GitHub Releases.
//!
//! Each release carries `stclient-manifest.json` (version + one asset per OS/arch with SHA-256 and size)
//! and `stclient-manifest.json.sig` (Ed25519 signature of the manifest bytes). The launcher trusts only
//! manifests signed by the key in RELEASE_PUBKEY, then checks the SHA-256 of the downloaded build.
//!
//! Flow: check -> download (resumable) -> verify -> stage. A staged update is installed on "Restart now"
//! or with "Update" in the small window at the next start. The running build is renamed to a backup (never overwritten
//! before the new one is verified) and restored if the new build fails to start three times.
use crate::paths::Paths;
use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;

/// Ed25519 public key that signs release manifests (base64). Generated with `stclient release keygen`.
pub const RELEASE_PUBKEY: &str = include_str!("../release-pubkey.txt");
pub const DEFAULT_REPO: &str = "BananaLordYT/stclient";
pub const MANIFEST: &str = "stclient-manifest.json";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Asset {
    pub os: String,   // linux | windows
    pub arch: String, // x86_64 | aarch64
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Manifest {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    pub assets: Vec<Asset>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Staged {
    pub version: String,
    pub file: PathBuf,
    pub sha256: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Applied {
    version: String,
    target: PathBuf,
    backup: PathBuf,
    boots: u32,
}

#[derive(Clone, Debug)]
pub struct Available {
    pub version: String,
    pub notes: String,
    pub asset: Asset,
}

/// Installed from the .deb (dpkg owns /usr/bin/stclient): updates are new .deb packages,
/// installed with the system's password prompt.
pub fn deb_install() -> bool {
    !flatpak() && install_target().map(|t| t == Path::new("/usr/bin/stclient")).unwrap_or(false)
        && Path::new("/var/lib/dpkg/info/stclient.list").exists()
}

/// Which build in the release manifest this install uses ("linux-deb" for .deb installs).
pub fn target_os() -> &'static str { if deb_install() { "linux-deb" } else { os() } }

pub fn os() -> &'static str { if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "macos" } else { "linux" } }
pub fn arch() -> &'static str { std::env::consts::ARCH }

/// "1.2.3", "v1.2.3", "1.2.3-beta.1" -> comparable triple + pre-release flag (pre-release sorts lower).
pub fn semver(v: &str) -> Option<(u64, u64, u64, bool)> {
    let v = v.trim().trim_start_matches('v');
    let (core, pre) = match v.split_once('-') { Some((c, _)) => (c, true), None => (v, false) };
    let mut it = core.split('.').map(|x| x.parse::<u64>());
    let (a, b, c) = (it.next()?.ok()?, it.next().unwrap_or(Ok(0)).ok()?, it.next().unwrap_or(Ok(0)).ok()?);
    Some((a, b, c, !pre))
}
pub fn newer(candidate: &str, current: &str) -> bool {
    match (semver(candidate), semver(current)) { (Some(a), Some(b)) => a > b, _ => false }
}

fn dir(paths: &Paths) -> PathBuf { paths.root.join("updates") }
fn staged_path(paths: &Paths) -> PathBuf { dir(paths).join("staged.json") }
fn applied_path(paths: &Paths) -> PathBuf { dir(paths).join("applied.json") }

/// The GitHub repository releases come from.
pub fn repo_of(paths: &Paths) -> String { repo(paths) }

/// SHA-256 of a file, lowercase hex.
pub fn sha256_of(p: &Path) -> Result<String> { sha256_file(p) }

fn repo(paths: &Paths) -> String {
    std::fs::read(paths.root.join("config.json")).ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v["update_repo"].as_str().map(String::from))
        .filter(|r| r.split('/').count() == 2)
        .unwrap_or_else(|| DEFAULT_REPO.into())
}

fn sha256_file(p: &Path) -> Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h)?;
    Ok(hex::encode(h.finalize()))
}

pub fn verify_manifest(bytes: &[u8], sig_b64: &str) -> Result<Manifest> {
    let key: [u8; 32] = B64.decode(RELEASE_PUBKEY.trim())?.try_into().map_err(|_| anyhow::anyhow!("bad built-in release key"))?;
    let key = VerifyingKey::from_bytes(&key)?;
    let sig: [u8; 64] = B64.decode(sig_b64.trim()).context("bad signature encoding")?.try_into().map_err(|_| anyhow::anyhow!("bad signature length"))?;
    key.verify(bytes, &Signature::from_bytes(&sig)).context("the release manifest signature is INVALID; update refused")?;
    serde_json::from_slice(bytes).context("unreadable release manifest")
}

/// Checks GitHub for a newer signed release for this OS/architecture.
pub async fn check(paths: &Paths, http: &reqwest::Client) -> Result<Option<Available>> {
    let repo = repo(paths);
    let resp = http
        .get(format!("https://api.github.com/repos/{repo}/releases/latest"))
        .header("Accept", "application/vnd.github+json")
        .send().await?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        bail!("no release has been published on GitHub ({repo}) yet");
    }
    let (tag, mu, su) = if matches!(resp.status().as_u16(), 403 | 429) {
        // GitHub allows 60 of these requests an hour per internet connection (a school or a shared network runs
        // out quickly). The newest release's files can always be downloaded; the signature is checked all the same.
        let url = format!("https://github.com/{repo}/releases/latest/download/{MANIFEST}");
        (None, url.clone(), format!("{url}.sig"))
    } else {
        let rel: serde_json::Value = resp.error_for_status().context("could not reach GitHub releases")?.json().await?;
        let tag = rel["tag_name"].as_str().unwrap_or("").to_string();
        if !newer(&tag, CURRENT) { return Ok(None); }
        let url_of = |n: &str| rel["assets"].as_array().into_iter().flatten()
            .find(|a| a["name"] == n).and_then(|a| a["browser_download_url"].as_str()).map(String::from);
        let (Some(mu), Some(su)) = (url_of(MANIFEST), url_of(&format!("{MANIFEST}.sig"))) else {
            bail!("release {tag} has no signed manifest; it cannot be installed automatically");
        };
        (Some(tag), mu, su)
    };
    let mbytes = http.get(&mu).send().await?.error_for_status()?.bytes().await?;
    let sig = http.get(&su).send().await?.error_for_status()?.text().await?;
    let m = verify_manifest(&mbytes, &sig)?;
    if !newer(&m.version, CURRENT) { return Ok(None); }
    if let Some(tag) = tag {
        if semver(&m.version) != semver(&tag) { bail!("release tag {tag} does not match its signed manifest ({})", m.version); }
    }
    // .deb installs take the .deb; releases without one fall back to the plain build (shown, not installed)
    let asset = m.assets.iter().find(|a| a.os == target_os() && a.arch == arch())
        .or_else(|| m.assets.iter().find(|a| a.os == os() && a.arch == arch())).cloned()
        .with_context(|| format!("release {} has no build for {} {}", m.version, os(), arch()))?;
    if !asset.url.starts_with("https://") { bail!("refusing a non-HTTPS download URL"); }
    Ok(Some(Available { version: m.version, notes: m.notes, asset }))
}

pub fn staged(paths: &Paths) -> Option<Staged> {
    let s: Staged = serde_json::from_slice(&std::fs::read(staged_path(paths)).ok()?).ok()?;
    if newer(&s.version, CURRENT) && s.file.exists() { Some(s) } else { None }
}

/// Downloads (resuming a previous partial download) and verifies the build, then stages it.
pub async fn download(paths: &Paths, http: &reqwest::Client, a: &Available) -> Result<Staged> {
    let d = dir(paths).join(&a.version);
    tokio::fs::create_dir_all(&d).await?;
    let name = Path::new(&a.asset.name).file_name().context("bad asset name")?.to_owned();
    let file = d.join(&name);
    let part = d.join(format!("{}.part", name.to_string_lossy()));
    let task = crate::progress::start(format!("Downloading STClient {}", a.version), a.asset.size);

    if !(file.exists() && sha256_file(&file)? == a.asset.sha256) {
        let mut have = tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
        if have > a.asset.size { tokio::fs::remove_file(&part).await?; have = 0; }
        let mut req = http.get(&a.asset.url).timeout(std::time::Duration::from_secs(3600));
        if have > 0 { req = req.header("Range", format!("bytes={have}-")); }
        let mut resp = req.send().await?.error_for_status()?;
        let resumed = resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
        let mut out = if resumed {
            tokio::fs::OpenOptions::new().append(true).open(&part).await?
        } else { have = 0; tokio::fs::File::create(&part).await? };
        while let Some(chunk) = resp.chunk().await? {
            have += chunk.len() as u64;
            if have > a.asset.size { bail!("the download is larger than the signed size; refused"); }
            out.write_all(&chunk).await?;
            task.set(have, a.asset.size);
        }
        out.flush().await?;
        drop(out);
        let got = sha256_file(&part)?;
        if got != a.asset.sha256 {
            let _ = tokio::fs::remove_file(&part).await; // corrupted: start over next time
            bail!("the downloaded update is corrupted (SHA-256 mismatch); it was discarded");
        }
        tokio::fs::rename(&part, &file).await?;
    }
    let s = Staged { version: a.version.clone(), file, sha256: a.asset.sha256.clone() };
    std::fs::write(staged_path(paths), serde_json::to_vec_pretty(&s)?)?;
    Ok(s)
}

/// The file that is actually installed: the AppImage itself when running from one.
pub fn install_target() -> Result<PathBuf> {
    if let Some(a) = std::env::var_os("APPIMAGE") { return Ok(PathBuf::from(a)); }
    Ok(std::env::current_exe()?.canonicalize()?)
}

/// True when STClient was installed by a system package (.deb into /usr/bin): it cannot replace
/// itself, so updates come as a new package instead.
/// True inside the Flathub package: Flatpak updates the app, so the launcher never updates itself there.
pub fn flatpak() -> bool { std::env::var_os("FLATPAK_ID").is_some() || Path::new("/.flatpak-info").exists() }

pub fn system_package() -> bool {
    if flatpak() { return true; }
    let Ok(t) = install_target() else { return false };
    if std::env::var_os("APPIMAGE").is_some() { return false; }
    let Some(dir) = t.parent() else { return false };
    let probe = dir.join(format!(".stclient-write-test-{}", std::process::id()));
    match std::fs::File::create(&probe) {
        Ok(_) => { let _ = std::fs::remove_file(&probe); false }
        Err(_) => true,
    }
}

/// Windows: keeps the version in Settings > Apps current after the launcher updated itself.
/// Only touches the entry the STClient installer created (per user), never creates one.
#[cfg(windows)]
pub fn sync_windows_uninstall_entry() {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\STClient";
    let version = env!("CARGO_PKG_VERSION");
    let reg = |args: &[&str]| std::process::Command::new("reg").args(args).creation_flags(NO_WINDOW).output();
    let Ok(out) = reg(&["query", KEY, "/v", "DisplayVersion"]) else { return };
    if !out.status.success() { return; } // not installed with the installer (portable .exe)
    if String::from_utf8_lossy(&out.stdout).split_whitespace().last() == Some(version) { return; }
    let _ = reg(&["add", KEY, "/v", "DisplayVersion", "/t", "REG_SZ", "/d", version, "/f"]);
}
#[cfg(not(windows))]
pub fn sync_windows_uninstall_entry() {}

fn backup_of(target: &Path) -> PathBuf {
    let mut s = target.as_os_str().to_owned();
    s.push(".old");
    PathBuf::from(s)
}

/// Installs a staged update into place. The current build is kept as a backup and restored on failure.
/// Returns the path to start. Must run before the GUI opens windows or right before restarting.
pub fn install_staged(paths: &Paths) -> Result<Option<PathBuf>> {
    let Some(s) = staged(paths) else { return Ok(None) };
    if sha256_file(&s.file)? != s.sha256 {
        let _ = std::fs::remove_file(staged_path(paths));
        bail!("the staged update failed verification and was discarded");
    }
    let target = install_target()?;
    let backup = backup_of(&target);
    let _ = std::fs::remove_file(&backup);
    // Renaming a running executable is allowed on Linux and Windows; overwriting it is not.
    std::fs::rename(&target, &backup).with_context(|| format!("cannot replace {} (no write permission?)", target.display()))?;
    let res = (|| -> Result<()> {
        std::fs::copy(&s.file, &target)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))?;
        }
        if sha256_file(&target)? != s.sha256 { bail!("the installed file does not match the verified update"); }
        Ok(())
    })();
    if let Err(e) = res {
        let _ = std::fs::remove_file(&target);
        std::fs::rename(&backup, &target).context("restoring the previous build failed")?;
        return Err(e.context("update installation failed; the previous version was restored"));
    }
    let applied = Applied { version: s.version.clone(), target: target.clone(), backup, boots: 0 };
    std::fs::write(applied_path(paths), serde_json::to_vec_pretty(&applied)?)?;
    let _ = std::fs::remove_file(staged_path(paths));
    let _ = std::fs::remove_dir_all(s.file.parent().unwrap_or(&s.file));
    Ok(Some(target))
}

/// Installs a staged .deb with `pkexec apt-get` (the desktop asks for the password).
/// Runs in the background; returns when apt is done.
pub async fn install_staged_deb(paths: &Paths) -> Result<()> {
    let s = staged(paths).context("no update is downloaded")?;
    if s.file.extension().and_then(|e| e.to_str()) != Some("deb") { bail!("the downloaded update is not a .deb package"); }
    if sha256_file(&s.file)? != s.sha256 {
        let _ = std::fs::remove_file(staged_path(paths));
        bail!("the downloaded update failed verification and was discarded");
    }
    let st = tokio::process::Command::new("pkexec")
        .args(["apt-get", "install", "-y", "--allow-downgrades"]).arg(&s.file)
        .status().await.context("could not start pkexec (install the .deb by opening it instead)")?;
    match st.code() {
        Some(0) => {}
        Some(126) | Some(127) => bail!("the password prompt was cancelled"),
        _ => bail!("installing the package failed ({st})"),
    }
    let _ = std::fs::remove_file(staged_path(paths));
    let _ = std::fs::remove_dir_all(s.file.parent().unwrap_or(&s.file));
    Ok(())
}

/// Starts `exe` with the current arguments (used after installing an update).
pub fn restart_into(exe: &Path) -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::Command::new(exe).args(args).spawn().context("could not start the updated STClient")?;
    Ok(())
}

/// Call first thing at startup. Tracks the boot health of a freshly installed update and rolls it back
/// after three failed starts (returns the restored exe to restart into).
pub fn on_startup(paths: &Paths) -> Option<PathBuf> {
    if let Ok(b) = std::fs::read(applied_path(paths)) {
        if let Ok(mut a) = serde_json::from_slice::<Applied>(&b) {
            if a.version == CURRENT {
                a.boots += 1;
                if a.boots >= 3 && a.backup.exists() {
                    // the new build keeps failing before it reaches mark_healthy(): restore the old one
                    let _ = std::fs::remove_file(&a.target);
                    if std::fs::rename(&a.backup, &a.target).is_ok() {
                        let _ = std::fs::remove_file(applied_path(paths));
                        return Some(a.target);
                    }
                }
                let _ = std::fs::write(applied_path(paths), serde_json::to_vec_pretty(&a).unwrap_or_default());
            } else {
                let _ = std::fs::remove_file(applied_path(paths));
            }
        }
    }
    None
}

/// Call once the app is up and running: the update is good, the backup can go.
pub fn mark_healthy(paths: &Paths) {
    if let Ok(b) = std::fs::read(applied_path(paths)) {
        if let Ok(a) = serde_json::from_slice::<Applied>(&b) {
            if a.version == CURRENT {
                let _ = std::fs::remove_file(&a.backup);
                let _ = std::fs::remove_file(applied_path(paths));
            }
        }
    }
}

// ------------------------------------------------------------------ release tooling (maintainers)

pub fn keygen(out: &Path) -> Result<String> {
    use ed25519_dalek::SigningKey;
    if out.exists() { bail!("{} already exists; refusing to overwrite a signing key", out.display()); }
    let mut seed = [0u8; 32];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut seed);
    let sk = SigningKey::from_bytes(&seed);
    if let Some(p) = out.parent() { std::fs::create_dir_all(p)?; }
    std::fs::write(out, B64.encode(sk.to_bytes()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(out, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(B64.encode(sk.verifying_key().to_bytes()))
}

/// Builds and signs a manifest for `files` = [(os, arch, path)] uploaded to release tag v<version>.
pub fn prepare_release(key_file: &Path, repo: &str, version: &str, notes: &str, files: &[(String, String, PathBuf)], out_dir: &Path) -> Result<()> {
    use ed25519_dalek::{Signer, SigningKey};
    if semver(version).is_none() { bail!("version must look like 1.2.3"); }
    let key: [u8; 32] = B64.decode(std::fs::read_to_string(key_file)?.trim())?.try_into().map_err(|_| anyhow::anyhow!("bad key file"))?;
    let sk = SigningKey::from_bytes(&key);
    if B64.encode(sk.verifying_key().to_bytes()) != RELEASE_PUBKEY.trim() {
        bail!("this signing key does not match the public key built into STClient");
    }
    let mut assets = vec![];
    for (os, arch, p) in files {
        let name = p.file_name().context("bad file")?.to_string_lossy().into_owned();
        assets.push(Asset {
            os: os.clone(), arch: arch.clone(),
            url: format!("https://github.com/{repo}/releases/download/v{version}/{name}"),
            sha256: sha256_file(p)?, size: std::fs::metadata(p)?.len(), name,
        });
    }
    let m = Manifest { version: version.into(), notes: notes.into(), assets };
    let bytes = serde_json::to_vec_pretty(&m)?;
    std::fs::create_dir_all(out_dir)?;
    std::fs::write(out_dir.join(MANIFEST), &bytes)?;
    std::fs::write(out_dir.join(format!("{MANIFEST}.sig")), B64.encode(sk.sign(&bytes).to_bytes()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions() {
        assert!(newer("0.3.0", "0.2.0"));
        assert!(newer("v1.0.0", "0.9.9"));
        assert!(!newer("0.2.0", "0.2.0"));
        assert!(!newer("0.3.0-beta.1", "0.3.0"));
        assert!(newer("0.3.0", "0.3.0-beta.1"));
        assert!(!newer("garbage", "0.1.0"));
    }
    #[test]
    fn tampered_manifest_rejected() {
        let m = br#"{"version":"9.9.9","assets":[]}"#;
        assert!(verify_manifest(m, &B64.encode([0u8; 64])).is_err());
    }
}
