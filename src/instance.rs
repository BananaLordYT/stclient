use crate::paths::Paths;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone)]
pub struct Loader {
    pub kind: String, // fabric | quilt | forge | neoforge
    pub version: String,
    pub version_id: String, // launchable id under versions/
}

/// Something STClient installed, so instances can be published to the Library.
#[derive(Serialize, Deserialize, Clone)]
pub struct InstalledMod {
    pub source: String, // modrinth | curseforge | community
    pub id: String,
    pub kind: String, // mod | resourcepack | shader
    pub name: String, // file name
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub playtime_secs: u64,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool { true }

impl InstalledMod {
    pub fn new(source: &str, id: &str, kind: &str, name: &str) -> Self {
        Self { source: source.into(), id: id.into(), kind: kind.into(), name: name.into(), title: String::new(), version: String::new(), playtime_secs: 0, enabled: true }
    }
}

pub fn kind_folder(kind: &str) -> &'static str {
    match kind { "resourcepack" => "resourcepacks", "shader" => "shaderpacks", _ => "mods" }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Instance {
    pub name: String,
    pub mc_version: String,
    pub loader: Option<Loader>,
    pub java_path: Option<PathBuf>,
    pub min_ram_mb: u32,
    pub max_ram_mb: u32,
    pub jvm_args: Vec<String>,
    #[serde(default)]
    pub installed: Vec<InstalledMod>,
    #[serde(default)]
    pub playtime_secs: u64,
    #[serde(default)]
    pub last_played: u64, // unix seconds
}

fn validate(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'));
    if !ok { bail!("invalid instance name '{name}' (use letters, numbers, space, - _ .)"); }
    Ok(())
}

impl Instance {
    pub fn dir(paths: &Paths, name: &str) -> PathBuf { paths.instances().join(name) }
    pub fn game_dir(&self, paths: &Paths) -> PathBuf { Self::dir(paths, &self.name).join("game") }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        let d = Self::dir(paths, &self.name);
        std::fs::create_dir_all(d.join("game"))?;
        std::fs::write(d.join("instance.json"), serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }

    pub fn create(paths: &Paths, name: &str, mc_version: &str, ram_mb: u32) -> Result<Self> {
        validate(name)?;
        if Self::dir(paths, name).exists() { bail!("instance '{name}' already exists"); }
        let i = Self {
            name: name.into(),
            mc_version: mc_version.into(),
            loader: None,
            java_path: None,
            min_ram_mb: 512.min(ram_mb),
            max_ram_mb: ram_mb,
            jvm_args: vec![],
            installed: vec![],
            playtime_secs: 0,
            last_played: 0,
        };
        i.save(paths)?;
        Ok(i)
    }

    /// Remember installed items. Updating a project keeps its playtime and removes the old file.
    pub fn record(paths: &Paths, name: &str, items: Vec<InstalledMod>) -> Result<()> {
        let mut i = Self::load(paths, name)?;
        let game = i.game_dir(paths);
        for mut it in items {
            if let Some(old) = i.installed.iter().find(|x| x.source == it.source && x.id == it.id && x.kind == it.kind) {
                it.playtime_secs = old.playtime_secs;
                if old.name != it.name {
                    let dir = game.join(kind_folder(&old.kind));
                    let _ = std::fs::remove_file(dir.join(&old.name));
                    let _ = std::fs::remove_file(dir.join(format!("{}.disabled", old.name)));
                }
            }
            i.installed.retain(|x| !(x.source == it.source && x.id == it.id && x.kind == it.kind));
            i.installed.push(it);
        }
        i.save(paths)
    }

    /// Adds a play session to the instance and to every enabled item.
    pub fn add_playtime(paths: &Paths, name: &str, secs: u64) -> Result<()> {
        let mut i = Self::load(paths, name)?;
        i.playtime_secs += secs;
        i.last_played = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        for m in i.installed.iter_mut().filter(|m| m.enabled) { m.playtime_secs += secs; }
        i.save(paths)
    }

    /// Disables an item by renaming it to <file>.disabled (loaders ignore it), or re-enables it.
    pub fn set_mod_enabled(paths: &Paths, name: &str, index: usize, enabled: bool) -> Result<()> {
        let mut i = Self::load(paths, name)?;
        let dir = i.game_dir(paths);
        let m = i.installed.get_mut(index).context("no such item")?;
        let dir = dir.join(kind_folder(&m.kind));
        let (on, off) = (dir.join(&m.name), dir.join(format!("{}.disabled", m.name)));
        let (from, to) = if enabled { (off, on) } else { (on, off) };
        if from.exists() { std::fs::rename(from, to)?; }
        m.enabled = enabled;
        i.save(paths)
    }

    pub fn load(paths: &Paths, name: &str) -> Result<Self> {
        validate(name)?;
        let b = std::fs::read(Self::dir(paths, name).join("instance.json")).with_context(|| format!("instance '{name}' not found"))?;
        Ok(serde_json::from_slice(&b)?)
    }

    pub fn list(paths: &Paths) -> Result<Vec<Self>> {
        let mut out = vec![];
        let Ok(rd) = std::fs::read_dir(paths.instances()) else { return Ok(out) };
        for e in rd.flatten() {
            if let Ok(b) = std::fs::read(e.path().join("instance.json")) {
                if let Ok(i) = serde_json::from_slice::<Self>(&b) { out.push(i); }
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    pub fn duplicate(paths: &Paths, src: &str, dst: &str) -> Result<Self> {
        validate(dst)?;
        let mut i = Self::load(paths, src)?;
        if Self::dir(paths, dst).exists() { bail!("instance '{dst}' already exists"); }
        copy_dir(&Self::dir(paths, src), &Self::dir(paths, dst))?;
        i.name = dst.into();
        i.save(paths)?;
        Ok(i)
    }

    pub fn delete(paths: &Paths, name: &str) -> Result<()> {
        validate(name)?;
        std::fs::remove_dir_all(Self::dir(paths, name)).with_context(|| format!("instance '{name}' not found"))
    }
}

fn copy_dir(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let to = dst.join(e.file_name());
        if e.file_type()?.is_dir() { copy_dir(&e.path(), &to)?; } else { std::fs::copy(e.path(), to)?; }
    }
    Ok(())
}
