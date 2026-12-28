use anyhow::{Context, Result};
use directories::ProjectDirs;
use std::path::PathBuf;

/// All launcher data lives under one root (shared libs/assets, per-instance game dirs).
#[derive(Clone)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    /// STCLIENT_DATA_DIR overrides the location (portable installs, tests).
    pub fn new() -> Result<Self> {
        if let Some(d) = std::env::var_os("STCLIENT_DATA_DIR").filter(|d| !d.is_empty()) {
            return Ok(Self { root: std::path::PathBuf::from(d) });
        }
        let dirs = ProjectDirs::from("", "", "STClient").context("no home directory found")?;
        Ok(Self { root: dirs.data_dir().to_path_buf() })
    }
    pub fn versions(&self) -> PathBuf { self.root.join("versions") }
    pub fn version_dir(&self, id: &str) -> PathBuf { self.versions().join(id) }
    pub fn libraries(&self) -> PathBuf { self.root.join("libraries") }
    pub fn assets(&self) -> PathBuf { self.root.join("assets") }
    pub fn instances(&self) -> PathBuf { self.root.join("instances") }
    pub fn java(&self) -> PathBuf { self.root.join("java") }
    pub fn cache(&self) -> PathBuf { self.root.join("cache") }
    /// A temporary folder no other running task uses (two imports at once must not share one).
    pub fn scratch(&self, what: &str) -> PathBuf { self.cache().join(format!("{what}-{}-{}", std::process::id(), unique())) }
}

/// A number used once per run of the program.
pub fn unique() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}
