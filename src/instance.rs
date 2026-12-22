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
    /// Built-in icon id (see the GUI icon set); None = generated from the name.
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub created: u64,
    /// "Prism Launcher: /home/me/.local/share/PrismLauncher/instances/x" when imported.
    #[serde(default)]
    pub imported_from: Option<String>,
    /// Library entry this instance was installed from.
    #[serde(default)]
    pub library_id: Option<String>,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub const BANNER_EXTS: [&str; 3] = ["png", "jpg", "jpeg"];

fn validate(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '(' | ')'));
    if !ok { bail!("invalid instance name '{name}' (use letters, numbers, space, - _ . ( ))"); }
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
        // defaults from Settings -> Java
        let js = crate::java::Settings::load(paths);
        let ram_mb = if js.default_max_ram_mb >= 512 { js.default_max_ram_mb } else { ram_mb };
        let min_default = if js.default_min_ram_mb >= 256 { js.default_min_ram_mb.min(ram_mb) } else { 512.min(ram_mb) };
        let i = Self {
            name: name.into(),
            mc_version: mc_version.into(),
            loader: None,
            java_path: None,
            min_ram_mb: min_default,
            max_ram_mb: ram_mb,
            jvm_args: vec![],
            installed: vec![],
            playtime_secs: 0,
            last_played: 0,
            icon: None,
            created: now(),
            imported_from: None,
            library_id: None,
        };
        i.save(paths)?;
        crate::shared::setup_new_instance(paths, name);
        Ok(i)
    }

    /// Custom banner image, if the user uploaded one.
    pub fn banner_path(&self, paths: &Paths) -> Option<PathBuf> {
        BANNER_EXTS.iter().map(|e| Self::dir(paths, &self.name).join(format!("banner.{e}"))).find(|p| p.exists())
    }

    /// Copies an image in as the instance banner (validated as PNG/JPEG, max 8 MB).
    pub fn set_banner(paths: &Paths, name: &str, src: &Path) -> Result<()> {
        let inst = Self::load(paths, name)?;
        let ext = src.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
        if !BANNER_EXTS.contains(&ext.as_str()) { bail!("banners must be PNG or JPEG images"); }
        let len = std::fs::metadata(src)?.len();
        if len > 8 << 20 { bail!("banner image is too large (max 8 MB)"); }
        let mut head = [0u8; 4];
        use std::io::Read;
        std::fs::File::open(src)?.read_exact(&mut head)?;
        let ok = head == [0x89, b'P', b'N', b'G'] || head[..3] == [0xff, 0xd8, 0xff];
        if !ok { bail!("that file is not a PNG or JPEG image"); }
        Self::clear_banner(paths, &inst.name)?;
        std::fs::copy(src, Self::dir(paths, &inst.name).join(format!("banner.{ext}")))?;
        Ok(())
    }

    pub fn clear_banner(paths: &Paths, name: &str) -> Result<()> {
        validate(name)?;
        for e in BANNER_EXTS { let _ = std::fs::remove_file(Self::dir(paths, name).join(format!("banner.{e}"))); }
        Ok(())
    }

    pub fn set_icon(paths: &Paths, name: &str, icon: Option<String>) -> Result<()> {
        let mut i = Self::load(paths, name)?;
        i.icon = icon;
        i.save(paths)
    }

    pub fn rename(paths: &Paths, from: &str, to: &str) -> Result<Self> {
        validate(to)?;
        let mut i = Self::load(paths, from)?;
        if from == to { return Ok(i); }
        let dst = Self::dir(paths, to);
        // case-only renames on case-insensitive file systems: the target "exists" but is the same folder
        if dst.exists() && !from.eq_ignore_ascii_case(to) { bail!("an instance named '{to}' already exists"); }
        std::fs::rename(Self::dir(paths, from), &dst).with_context(|| format!("renaming '{from}'"))?;
        i.name = to.into();
        i.save(paths)?;
        Ok(i)
    }

    /// Exports the whole instance (settings, game files, banner) as a ZIP that STClient can import.
    pub fn export_zip(paths: &Paths, name: &str, out: &Path) -> Result<u64> {
        let inst = Self::load(paths, name)?;
        let root = Self::dir(paths, &inst.name);
        let skip = |r: &Path| {
            let s = r.to_string_lossy().replace('\\', "/");
            s == "game/logs" || s == "game/crash-reports" || s.ends_with(".part") || crate::social_mod::is_ours_rel(r)
        };
        let files = crate::archive::list_files(&root, &skip)?;
        let total: u64 = files.iter().map(|f| f.1).sum();
        let task = crate::progress::start(format!("Exporting {}", inst.name), total);
        crate::archive::write_zip(&root, &files, out, Some(&task))?;
        Ok(total)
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
            if e.file_name().to_string_lossy().starts_with('.') { continue; } // staging folders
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
        i.created = now();
        i.playtime_secs = 0;
        i.last_played = 0;
        i.save(paths)?;
        crate::shared::setup_new_instance(paths, dst);
        Ok(i)
    }

    /// A free instance name based on `base` ("Name", "Name (2)", ...), cleaned to allowed characters.
    pub fn unique_name(paths: &Paths, base: &str) -> String {
        let mut b: String = base.chars().map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '(' | ')') { c } else { '_' }).collect();
        b = b.trim().trim_start_matches('.').chars().take(40).collect();
        if b.is_empty() { b = "Instance".into(); }
        let mut name = b.clone();
        let mut n = 2;
        while Self::dir(paths, &name).exists() { name = format!("{b} ({n})"); n += 1; }
        name
    }

    pub fn delete(paths: &Paths, name: &str) -> Result<()> {
        validate(name)?;
        // links into Shared Storage go first, so nothing other instances use can be deleted with it
        crate::shared::detach_links(paths, name);
        std::fs::remove_dir_all(Self::dir(paths, name)).with_context(|| format!("instance '{name}' not found"))
    }
}

/// Recursive copy that skips symlinks (never follows them out of the source tree).
pub fn copy_dir(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let to = dst.join(e.file_name());
        let ft = e.file_type()?;
        if ft.is_symlink() { continue; }
        if ft.is_dir() { copy_dir(&e.path(), &to)?; } else { std::fs::copy(e.path(), to)?; }
    }
    Ok(())
}
