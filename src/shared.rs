//! Shared Storage: folders and files that several instances use together.
//!
//! Every shared entry has one real copy in `<data>/shared/<id>/`. Participating instances get a link
//! at the entry's path inside their game folder:
//! - Linux: a symbolic link (folders and files);
//! - Windows: a junction for folders (no admin rights needed), a symbolic link for files when Windows
//!   allows it, otherwise "copy sync" (the file is copied in before the game starts and back after it
//!   closes). Hard links are not used: games often replace files by renaming, which silently splits a
//!   hard link into two different files.
//! - `assets`, `libraries` and `versions` are already kept once for all instances by STClient itself
//!   (native path configuration), so they need no links at all.
//!
//! Safety: data is moved, never deleted; files that differ between instances are never overwritten
//! but kept in `game/.stclient-shared-conflicts/`; every step can be rolled back; deleting an
//! instance only removes its links; account/authentication files can never be shared.
use crate::{instance::Instance, paths::Paths};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind { Folder, File }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Method {
    /// Kept once by STClient for every instance; nothing to link.
    Native,
    Symlink,
    Junction,
    /// Windows files without symlink rights: copied in before launch and back after the game closes.
    CopySync,
}

impl Method {
    pub fn label(self) -> &'static str {
        match self { Self::Native => "STClient folder", Self::Symlink => "Symbolic link", Self::Junction => "Junction", Self::CopySync => "Copy sync" }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    /// Path inside an instance's game folder, with forward slashes ("config", "options.txt").
    pub rel: String,
    pub kind: Kind,
    pub enabled: bool,
    pub builtin: bool,
    /// Where a custom entry was picked from.
    #[serde(default)]
    pub origin: Option<String>,
}

impl Entry {
    /// assets/libraries/versions live in STClient's data folder, shared by design.
    pub fn native(&self) -> bool { self.builtin && matches!(self.rel.as_str(), "assets" | "libraries" | "versions") }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Config {
    pub entries: Vec<Entry>,
    /// instance name -> entry id -> on/off (overrides the entry's global setting)
    #[serde(default)]
    pub overrides: BTreeMap<String, BTreeMap<String, bool>>,
}

const DEFAULTS: [(&str, &str, Kind); 10] = [
    ("assets", "Assets (sounds, languages)", Kind::Folder),
    ("libraries", "Libraries", Kind::Folder),
    ("versions", "Game versions", Kind::Folder),
    ("mods", "Mods", Kind::Folder),
    ("config", "Mod configs", Kind::Folder),
    ("resourcepacks", "Resource packs", Kind::Folder),
    ("shaderpacks", "Shader packs", Kind::Folder),
    ("saves", "Worlds", Kind::Folder),
    ("screenshots", "Screenshots", Kind::Folder),
    ("options.txt", "Game options", Kind::File),
];

fn config_path(paths: &Paths) -> PathBuf { paths.root.join("shared-storage.json") }
pub fn shared_root(paths: &Paths) -> PathBuf { paths.root.join("shared") }

impl Config {
    pub fn defaults() -> Self {
        let entries = DEFAULTS.iter().map(|(rel, name, kind)| Entry {
            id: rel.replace('.', "-"), name: name.to_string(), rel: rel.to_string(), kind: *kind,
            // native ones are always shared; everything else is opt-in
            enabled: matches!(*rel, "assets" | "libraries" | "versions"), builtin: true, origin: None,
        }).collect();
        Self { entries, overrides: BTreeMap::new() }
    }

    pub fn load(paths: &Paths) -> Self {
        let mut c: Self = std::fs::read(config_path(paths)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_else(Self::defaults);
        // new built-in entries appear for existing configs too
        for d in Self::defaults().entries {
            if !c.entries.iter().any(|e| e.id == d.id) { c.entries.push(d); }
        }
        c
    }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        let tmp = config_path(paths).with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, config_path(paths))?;
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&Entry> { self.entries.iter().find(|e| e.id == id) }

    /// Should `inst` use entry `id`? The instance override wins over the global switch.
    pub fn effective(&self, inst: &str, id: &str) -> bool {
        let Some(e) = self.get(id) else { return false };
        if e.native() { return true; }
        self.overrides.get(inst).and_then(|m| m.get(id)).copied().unwrap_or(e.enabled)
    }

    pub fn set_override(&mut self, inst: &str, id: &str, value: Option<bool>) {
        match value {
            Some(v) => { self.overrides.entry(inst.to_string()).or_default().insert(id.to_string(), v); }
            None => {
                if let Some(m) = self.overrides.get_mut(inst) { m.remove(id); if m.is_empty() { self.overrides.remove(inst); } }
            }
        }
    }
}

// ================================================================================ validation

/// Names that may hold account or login data: never shared.
const SENSITIVE: [&str; 9] = ["account", "auth", "token", "session", "credential", "password", "secret", "launcher_profiles", ".key"];

pub fn is_sensitive(rel: &str) -> bool {
    let l = rel.to_lowercase();
    SENSITIVE.iter().any(|s| l.contains(s))
}

/// Cleans a path inside the game folder ("./Config/" -> "Config"); refuses anything that leaves it.
pub fn normalize_rel(rel: &str) -> Result<String> {
    let rel = rel.replace('\\', "/");
    let mut parts = vec![];
    for p in rel.split('/') {
        match p {
            "" | "." => continue,
            ".." => bail!("the path must stay inside the game folder"),
            _ => parts.push(p),
        }
    }
    if rel.starts_with('/') || rel.contains(':') { bail!("use a path inside the game folder"); }
    if parts.is_empty() { bail!("the whole game folder cannot be shared"); }
    if parts.iter().any(|p| p.starts_with(".stclient")) { bail!("that folder belongs to STClient"); }
    Ok(parts.join("/"))
}

fn overlaps(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    a == b || a.starts_with(&format!("{b}/")) || b.starts_with(&format!("{a}/"))
}

/// Adds a custom entry from a picked folder or file. Inside an instance's game folder it becomes that
/// relative path; outside, its name is used and its contents seed the shared copy (the original stays).
pub fn add_custom(paths: &Paths, cfg: &mut Config, picked: &Path, kind: Kind) -> Result<Entry> {
    let meta = std::fs::metadata(picked).with_context(|| format!("{} not found", picked.display()))?;
    if kind == Kind::Folder && !meta.is_dir() { bail!("that is not a folder"); }
    if kind == Kind::File && !meta.is_file() { bail!("that is not a file"); }
    let picked_c = picked.canonicalize()?;
    let mut rel = None;
    for inst in Instance::list(paths)? {
        let game = inst.game_dir(paths);
        if let Ok(g) = game.canonicalize() {
            if let Ok(r) = picked_c.strip_prefix(&g) { rel = Some(r.to_string_lossy().to_string()); break; }
        }
    }
    let external = rel.is_none();
    let rel = normalize_rel(&rel.unwrap_or_else(|| picked.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()))?;
    if is_sensitive(&rel) { bail!("'{rel}' may contain account or login data, so it cannot be shared"); }
    if picked_c.starts_with(paths.root.canonicalize().unwrap_or_else(|_| paths.root.clone()).join("shared")) { bail!("that is already in shared storage"); }
    if let Some(o) = cfg.entries.iter().find(|e| overlaps(&e.rel, &rel)) { bail!("'{rel}' overlaps the shared entry '{}'", o.name); }
    let mut id: String = rel.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    id = format!("custom-{}", id.trim_matches('-'));
    while cfg.get(&id).is_some() { id.push('2'); }
    let e = Entry { id, name: rel.rsplit('/').next().unwrap_or(&rel).to_string(), rel, kind, enabled: false, builtin: false, origin: Some(picked.display().to_string()) };
    // an outside folder/file seeds the shared copy; the original is only read
    if external {
        let d = dest(paths, &e);
        if !d.exists() {
            match kind {
                Kind::Folder => crate::instance::copy_dir(picked, &d)?,
                Kind::File => { std::fs::create_dir_all(d.parent().unwrap())?; std::fs::copy(picked, &d)?; }
            }
        }
    }
    cfg.entries.push(e.clone());
    Ok(e)
}

/// The shared copy of an entry.
pub fn dest(paths: &Paths, e: &Entry) -> PathBuf {
    if e.native() { return paths.root.join(&e.rel); }
    let base = shared_root(paths).join(&e.id);
    match e.kind { Kind::Folder => base.join("data"), Kind::File => base.join(e.rel.rsplit('/').next().unwrap_or(&e.rel)) }
}

fn target(paths: &Paths, inst: &str, e: &Entry) -> PathBuf { Instance::dir(paths, inst).join("game").join(&e.rel) }
fn conflicts_dir(paths: &Paths, inst: &str, e: &Entry) -> PathBuf { Instance::dir(paths, inst).join("game").join(".stclient-shared-conflicts").join(&e.id) }

// ============================================================================= links

pub fn is_link(p: &Path) -> bool {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.file_type().is_symlink() => true,
        // junctions are not "symlinks" to Rust, but read_link understands them
        Ok(_) if cfg!(windows) => std::fs::read_link(p).is_ok(),
        _ => false,
    }
}

fn same_place(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) { (Ok(x), Ok(y)) => x == y, _ => false }
}

fn make_link(dest: &Path, at: &Path, kind: Kind) -> Result<Method> {
    if let Some(p) = at.parent() { std::fs::create_dir_all(p)?; }
    #[cfg(unix)]
    {
        let _ = kind;
        std::os::unix::fs::symlink(dest, at).with_context(|| format!("creating a link at {}", at.display()))?;
        Ok(Method::Symlink)
    }
    #[cfg(windows)]
    {
        match kind {
            Kind::Folder => {
                if std::os::windows::fs::symlink_dir(dest, at).is_ok() { return Ok(Method::Symlink); }
                use std::os::windows::process::CommandExt;
                let st = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(at).arg(dest).creation_flags(0x0800_0000).output()?;
                if !st.status.success() || !at.exists() { bail!("could not create a junction at {}", at.display()); }
                Ok(Method::Junction)
            }
            Kind::File => {
                if std::os::windows::fs::symlink_file(dest, at).is_ok() { return Ok(Method::Symlink); }
                std::fs::copy(dest, at)?;
                Ok(Method::CopySync)
            }
        }
    }
}

/// Removes a link without touching what it points to.
fn remove_link(at: &Path) -> Result<()> {
    if !is_link(at) { bail!("{} is not a link", at.display()); }
    #[cfg(windows)]
    {
        // the link's own attribute, not its target: a folder link stays one when its target is gone
        use std::os::windows::fs::MetadataExt;
        const DIRECTORY: u32 = 0x10;
        if std::fs::symlink_metadata(at).map(|m| m.file_attributes() & DIRECTORY != 0).unwrap_or(false) {
            return std::fs::remove_dir(at).with_context(|| format!("removing the link {}", at.display()));
        }
    }
    std::fs::remove_file(at).with_context(|| format!("removing the link {}", at.display()))
}

// Copy-sync bookkeeping (Windows files): game/.stclient-shared.json  { rel: sha1 at last sync }
fn sync_file(paths: &Paths, inst: &str) -> PathBuf { Instance::dir(paths, inst).join("game").join(".stclient-shared.json") }
fn load_sync(paths: &Paths, inst: &str) -> BTreeMap<String, String> {
    std::fs::read(sync_file(paths, inst)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
fn save_sync(paths: &Paths, inst: &str, m: &BTreeMap<String, String>) -> Result<()> {
    if m.is_empty() { let _ = std::fs::remove_file(sync_file(paths, inst)); return Ok(()); }
    std::fs::write(sync_file(paths, inst), serde_json::to_vec_pretty(m)?)?;
    Ok(())
}
fn hash(p: &Path) -> Option<String> { std::fs::read(p).ok().map(|b| crate::download::sha1_hex(&b)) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkState {
    /// Uses the shared copy.
    Linked(Method),
    /// Has its own data (not shared).
    Own,
    /// Nothing at that path.
    Absent,
    /// A link whose shared copy is missing.
    Broken,
    /// A link to somewhere else: left alone.
    Foreign,
}

pub fn link_state(paths: &Paths, inst: &str, e: &Entry) -> LinkState {
    if e.native() { return LinkState::Linked(Method::Native); }
    let t = target(paths, inst, e);
    let d = dest(paths, e);
    if is_link(&t) {
        if !d.exists() { return LinkState::Broken; }
        if same_place(&t, &d) {
            let m = if cfg!(windows) && e.kind == Kind::Folder && !std::fs::symlink_metadata(&t).map(|m| m.file_type().is_symlink()).unwrap_or(false) { Method::Junction } else { Method::Symlink };
            return LinkState::Linked(m);
        }
        return LinkState::Foreign;
    }
    if e.kind == Kind::File && load_sync(paths, inst).contains_key(&e.rel) { return LinkState::Linked(Method::CopySync); }
    if t.exists() { LinkState::Own } else { LinkState::Absent }
}

// ============================================================================= share / unshare

#[derive(Debug, Default, Clone)]
pub struct Outcome {
    pub method: Option<Method>,
    pub moved: usize,
    pub duplicates_removed: usize,
    /// Files that differ from the shared copy: kept in .stclient-shared-conflicts/<id>/.
    pub conflicts: Vec<String>,
}

fn files_under(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    fn walk(base: &Path, d: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() { continue; }
            if ft.is_dir() { walk(base, &e.path(), out); } else if let Ok(r) = e.path().strip_prefix(base) { out.push(r.to_path_buf()); }
        }
    }
    walk(root, root, &mut out);
    out.sort();
    out
}

fn same_content(a: &Path, b: &Path) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) if x.len() == y.len() => hash(a) == hash(b),
        _ => false,
    }
}

fn move_file(from: &Path, to: &Path) -> Result<()> {
    if let Some(p) = to.parent() { std::fs::create_dir_all(p)?; }
    if std::fs::rename(from, to).is_err() {
        // another drive: copy, check, then remove the original
        std::fs::copy(from, to).with_context(|| format!("copying {}", from.display()))?;
        if !same_content(from, to) { let _ = std::fs::remove_file(to); bail!("copy of {} did not verify", from.display()); }
        std::fs::remove_file(from)?;
    }
    Ok(())
}

/// Moves of one share operation, so a failure can put every file back.
#[derive(Default)]
struct Journal(Vec<(PathBuf, PathBuf)>);
impl Journal {
    fn mv(&mut self, from: &Path, to: &Path) -> Result<()> { move_file(from, to)?; self.0.push((from.into(), to.into())); Ok(()) }
    fn rollback(self) { for (from, to) in self.0.into_iter().rev() { let _ = move_file(&to, &from); } }
}

/// Makes `inst` use the shared copy of `e`. Its own data is moved into shared storage when the shared
/// copy does not have it yet; identical duplicates are dropped; differing files are kept aside.
pub fn share(paths: &Paths, inst: &str, e: &Entry) -> Result<Outcome> {
    if e.native() { return Ok(Outcome { method: Some(Method::Native), ..Default::default() }); }
    if is_sensitive(&e.rel) { bail!("'{}' may contain account data and cannot be shared", e.rel); }
    let t = target(paths, inst, e);
    let d = dest(paths, e);
    match link_state(paths, inst, e) {
        LinkState::Linked(m) => return Ok(Outcome { method: Some(m), ..Default::default() }),
        LinkState::Foreign => bail!("{} is already a link to somewhere else; STClient leaves it alone", t.display()),
        LinkState::Broken => { remove_link(&t)?; }
        _ => {}
    }
    let mut out = Outcome::default();
    let mut j = Journal::default();
    let res = (|| -> Result<Method> {
        match e.kind {
            Kind::Folder => {
                if t.is_file() { bail!("{} is a file, but '{}' is a shared folder", t.display(), e.name); }
                std::fs::create_dir_all(&d)?;
                if t.is_dir() {
                    for f in files_under(&t) {
                        let (src, dst) = (t.join(&f), d.join(&f));
                        if !dst.exists() { j.mv(&src, &dst)?; out.moved += 1; }
                        else if same_content(&src, &dst) { std::fs::remove_file(&src)?; out.duplicates_removed += 1; }
                        else {
                            j.mv(&src, &conflicts_dir(paths, inst, e).join(&f))?;
                            out.conflicts.push(f.to_string_lossy().replace('\\', "/"));
                        }
                    }
                    // only empty folders (and skipped links) may remain
                    if !files_under(&t).is_empty() { bail!("could not move everything out of {}", t.display()); }
                    std::fs::remove_dir_all(&t).with_context(|| format!("clearing {}", t.display()))?;
                }
                make_link(&d, &t, Kind::Folder)
            }
            Kind::File => {
                if t.is_dir() { bail!("{} is a folder, but '{}' is a shared file", t.display(), e.name); }
                if t.is_file() {
                    if !d.exists() { j.mv(&t, &d)?; out.moved += 1; }
                    else if same_content(&t, &d) { std::fs::remove_file(&t)?; out.duplicates_removed += 1; }
                    else {
                        let name = d.file_name().unwrap().to_owned();
                        j.mv(&t, &conflicts_dir(paths, inst, e).join(name))?;
                        out.conflicts.push(e.rel.clone());
                    }
                } else if !d.exists() {
                    std::fs::create_dir_all(d.parent().unwrap())?;
                    std::fs::write(&d, b"")?; // the game fills it on first start
                }
                let m = make_link(&d, &t, Kind::File)?;
                if m == Method::CopySync {
                    let mut s = load_sync(paths, inst);
                    s.insert(e.rel.clone(), hash(&d).unwrap_or_default());
                    save_sync(paths, inst, &s)?;
                }
                Ok(m)
            }
        }
    })();
    match res {
        Ok(m) => { out.method = Some(m); Ok(out) }
        Err(err) => {
            // put everything back exactly as it was
            if is_link(&t) { let _ = remove_link(&t); }
            if e.kind == Kind::Folder && !j.0.is_empty() { let _ = std::fs::create_dir_all(&t); }
            j.rollback();
            Err(err.context(format!("sharing '{}' for '{inst}' was undone", e.name)))
        }
    }
}

/// Gives `inst` its own copy back (of the shared data), restoring files that were kept aside.
pub fn unshare(paths: &Paths, inst: &str, e: &Entry) -> Result<()> {
    if e.native() { return Ok(()); }
    let t = target(paths, inst, e);
    let d = dest(paths, e);
    match link_state(paths, inst, e) {
        LinkState::Linked(Method::CopySync) => {
            let mut s = load_sync(paths, inst);
            sync_back(paths, inst, e, &s);
            s.remove(&e.rel);
            save_sync(paths, inst, &s)?;
        }
        LinkState::Linked(_) | LinkState::Broken => {
            remove_link(&t)?;
            if d.exists() {
                let r = match e.kind { Kind::Folder => crate::instance::copy_dir(&d, &t), Kind::File => std::fs::copy(&d, &t).map(|_| ()).map_err(Into::into) };
                if let Err(err) = r {
                    // roll back to the link rather than leave a half copy
                    if e.kind == Kind::Folder { let _ = std::fs::remove_dir_all(&t); } else { let _ = std::fs::remove_file(&t); }
                    make_link(&d, &t, e.kind)?;
                    return Err(err.context("making a private copy failed; the instance still uses the shared copy"));
                }
            }
        }
        _ => {}
    }
    // files that differed when sharing started come back
    let c = conflicts_dir(paths, inst, e);
    if c.exists() {
        match e.kind {
            Kind::Folder => { for f in files_under(&c) { move_file(&c.join(&f), &t.join(&f))?; } }
            Kind::File => { if let Some(f) = files_under(&c).first() { move_file(&c.join(f), &t)?; } }
        }
        let _ = std::fs::remove_dir_all(&c);
        let parent = c.parent().unwrap().to_path_buf();
        if std::fs::read_dir(&parent).map(|mut r| r.next().is_none()).unwrap_or(false) { let _ = std::fs::remove_dir(&parent); }
    }
    Ok(())
}

fn sync_back(paths: &Paths, inst: &str, e: &Entry, s: &BTreeMap<String, String>) {
    let (t, d) = (target(paths, inst, e), dest(paths, e));
    let (Some(now), Some(at_sync)) = (hash(&t), s.get(&e.rel)) else { return };
    if &now != at_sync { let _ = std::fs::copy(&t, &d); } // the game changed it: the shared copy gets it
}

// ============================================================================= whole instances

/// Brings an instance in line with the configuration. Returns problems (one line each).
pub fn apply_instance(paths: &Paths, cfg: &Config, inst: &str) -> Vec<String> {
    let mut problems = vec![];
    for e in cfg.entries.iter().filter(|e| !e.native()) {
        let want = cfg.effective(inst, &e.id);
        let state = link_state(paths, inst, e);
        let r = match (want, state) {
            (true, LinkState::Linked(_)) => Ok(()),
            (true, _) => share(paths, inst, e).map(|o| {
                if !o.conflicts.is_empty() { problems.push(format!("{inst}: {} file(s) in {} differed and were kept aside", o.conflicts.len(), e.rel)); }
            }),
            (false, LinkState::Linked(_) | LinkState::Broken) => unshare(paths, inst, e),
            (false, _) => Ok(()),
        };
        if let Err(err) = r { problems.push(format!("{inst}: {err:#}")); }
    }
    problems
}

/// Applies the configuration to every instance.
pub fn apply_all(paths: &Paths, cfg: &Config) -> Vec<String> {
    Instance::list(paths).unwrap_or_default().iter().flat_map(|i| apply_instance(paths, cfg, &i.name)).collect()
}

/// A new instance (created, duplicated, imported or migrated) follows the configuration.
pub fn setup_new_instance(paths: &Paths, inst: &str) {
    if !config_path(paths).exists() { return; } // never configured: nothing is shared
    for p in apply_instance(paths, &Config::load(paths), inst) { eprintln!("shared storage: {p}"); }
}

/// Before an instance folder is deleted: remove its links so nothing shared can be deleted with it.
pub fn detach_links(paths: &Paths, inst: &str) {
    let game = Instance::dir(paths, inst).join("game");
    let root = shared_root(paths);
    let mut rels: Vec<String> = Config::load(paths).entries.iter().map(|e| e.rel.clone()).collect();
    // any other link into shared storage, at the top two levels
    for d in [game.clone(), game.join("config")] {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for en in rd.flatten() {
                if let Ok(r) = en.path().strip_prefix(&game) { rels.push(r.to_string_lossy().replace('\\', "/")); }
            }
        }
    }
    for rel in rels {
        let t = game.join(&rel);
        if is_link(&t) {
            let into_shared = std::fs::read_link(&t).map(|l| { let l = if l.is_absolute() { l } else { t.parent().unwrap().join(l) }; l.starts_with(&root) || l.canonicalize().map(|c| c.starts_with(root.canonicalize().unwrap_or(root.clone()))).unwrap_or(false) }).unwrap_or(false);
            if into_shared { let _ = remove_link(&t); }
        }
    }
}

/// Copy-sync files are copied in before the game starts (and links are checked/repaired).
pub fn before_launch(paths: &Paths, inst: &str) {
    if !config_path(paths).exists() { return; }
    let cfg = Config::load(paths);
    for p in apply_instance(paths, &cfg, inst) { eprintln!("shared storage: {p}"); }
    let mut s = load_sync(paths, inst);
    if s.is_empty() { return; }
    let synced: Vec<&Entry> = cfg.entries.iter().filter(|e| s.contains_key(&e.rel)).collect();
    for e in synced {
        let (t, d) = (target(paths, inst, e), dest(paths, e));
        if d.exists() && std::fs::copy(&d, &t).is_ok() { s.insert(e.rel.clone(), hash(&t).unwrap_or_default()); }
    }
    let _ = save_sync(paths, inst, &s);
}

/// ...and copied back after it closes, when the game changed them.
pub fn after_exit(paths: &Paths, inst: &str) {
    let s = load_sync(paths, inst);
    if s.is_empty() { return; }
    for e in Config::load(paths).entries.iter().filter(|e| s.contains_key(&e.rel)) { sync_back(paths, inst, e, &s); }
}

/// Removes an entry: every instance gets its own copy back first. The shared copy is deleted only when
/// at least one instance received a copy of it; otherwise it is kept and its path returned.
pub fn remove_entry(paths: &Paths, cfg: &mut Config, id: &str) -> Result<Option<PathBuf>> {
    let e = cfg.get(id).cloned().context("no such entry")?;
    if e.builtin { bail!("built-in entries can be switched off but not removed"); }
    let mut copies = 0;
    for inst in Instance::list(paths)? {
        if matches!(link_state(paths, &inst.name, &e), LinkState::Linked(_) | LinkState::Broken) {
            unshare(paths, &inst.name, &e)?;
            copies += 1;
        }
    }
    cfg.entries.retain(|x| x.id != id);
    for m in cfg.overrides.values_mut() { m.remove(id); }
    cfg.overrides.retain(|_, m| !m.is_empty());
    let base = shared_root(paths).join(&e.id);
    if copies > 0 && base.exists() { std::fs::remove_dir_all(&base)?; return Ok(None); }
    Ok(base.exists().then_some(base))
}

// ============================================================================= conflicts

/// Warnings to show before an entry is switched on for these instances.
pub fn compat_warnings(paths: &Paths, e: &Entry, insts: &[Instance]) -> Vec<String> {
    let mut w = vec![];
    if e.native() { return w; }
    let combo = |i: &Instance| format!("{} {}", i.mc_version, i.loader.as_ref().map(|l| l.kind.clone()).unwrap_or_else(|| "vanilla".into()));
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for i in insts { groups.entry(combo(i)).or_default().push(i.name.clone()); }
    let mixed = groups.len() > 1;
    let list = groups.iter().map(|(k, v)| format!("{k}: {}", v.join(", "))).collect::<Vec<_>>().join("; ");
    match e.rel.as_str() {
        "mods" if mixed => w.push(format!("Mods only work for one Minecraft version and loader, but these instances differ ({list}). Mods for the wrong version can crash the game.")),
        "mods" => w.push("All these instances will load exactly the same mods.".into()),
        "config" if mixed => w.push(format!("Mod configs from different versions can conflict ({list}).")),
        "config" => w.push("Changing a mod setting in one instance changes it in all of them.".into()),
        "saves" if mixed => w.push(format!("These instances run different Minecraft versions ({list}). Opening a world in an older version can damage it. Back up your worlds first.")),
        "saves" => w.push("All these instances will open the same worlds.".into()),
        "resourcepacks" | "shaderpacks" if mixed => w.push(format!("Some packs only work on certain Minecraft versions ({list}).")),
        "options.txt" if mixed => w.push(format!("Options (key binds, video settings) differ between versions ({list}); some may reset.")),
        "options.txt" => w.push("Key binds and video settings will be the same everywhere.".into()),
        "screenshots" => {}
        _ if !e.builtin => w.push("Make sure every instance can use the same files.".into()),
        _ => {}
    }
    // how many files would be kept aside because they differ
    let d = dest(paths, e);
    let mut differing = 0;
    for i in insts {
        if matches!(link_state(paths, &i.name, e), LinkState::Linked(_)) { continue; }
        let t = target(paths, &i.name, e);
        match e.kind {
            Kind::Folder if t.is_dir() => differing += files_under(&t).iter().filter(|f| d.join(f).exists() && !same_content(&t.join(f), &d.join(f))).count(),
            Kind::File if t.is_file() && d.exists() && !same_content(&t, &d) => differing += 1,
            _ => {}
        }
    }
    // several instances bringing their own different copies of the same file
    if d.exists() || insts.len() > 1 {
        let mut seen: HashMap<PathBuf, String> = HashMap::new();
        for i in insts {
            let t = target(paths, &i.name, e);
            if is_link(&t) { continue; }
            let files: Vec<PathBuf> = match e.kind { Kind::Folder => files_under(&t), Kind::File if t.is_file() => vec![PathBuf::new()], _ => vec![] };
            for f in files {
                let p = if f.as_os_str().is_empty() { t.clone() } else { t.join(&f) };
                if d.join(&f).exists() && !f.as_os_str().is_empty() { continue; } // counted above
                if let Some(h) = hash(&p) {
                    match seen.get(&f) { Some(prev) if prev != &h => differing += 1, Some(_) => {}, None => { seen.insert(f, h); } }
                }
            }
        }
    }
    if differing > 0 {
        w.push(format!("{differing} file(s) differ between instances. Nothing is overwritten: the first copy is shared and the others are kept in each instance's .stclient-shared-conflicts folder (restored if you switch sharing off)."));
    }
    w
}

// ============================================================================= statistics

pub fn dir_size(p: &Path) -> u64 {
    let Ok(m) = std::fs::symlink_metadata(p) else { return 0 };
    if m.file_type().is_symlink() { return 0; }
    if m.is_file() { return m.len(); }
    std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| dir_size(&e.path())).sum()).unwrap_or(0)
}

#[derive(Clone, Debug, Default)]
pub struct EntryStatus {
    pub id: String,
    pub size: u64,
    /// instances using the shared copy
    pub users: Vec<String>,
    pub broken: Vec<String>,
    /// instances that should use it but do not (yet)
    pub pending: Vec<String>,
    pub missing: bool,
    pub method: Option<Method>,
    pub conflicts: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub total: u64,
    pub saved: u64,
    pub folders: usize,
    pub files: usize,
    pub instances: usize,
}

pub fn status(paths: &Paths, cfg: &Config) -> (Stats, Vec<EntryStatus>) {
    let insts = Instance::list(paths).unwrap_or_default();
    let mut stats = Stats::default();
    let mut connected = std::collections::BTreeSet::new();
    let mut out = vec![];
    for e in &cfg.entries {
        let mut s = EntryStatus { id: e.id.clone(), ..Default::default() };
        let d = dest(paths, e);
        s.size = dir_size(&d);
        for i in &insts {
            match link_state(paths, &i.name, e) {
                LinkState::Linked(m) => { s.users.push(i.name.clone()); s.method.get_or_insert(m); }
                LinkState::Broken => s.broken.push(i.name.clone()),
                _ if cfg.effective(&i.name, &e.id) => s.pending.push(i.name.clone()),
                _ => {}
            }
            if conflicts_dir(paths, &i.name, e).exists() { s.conflicts += files_under(&conflicts_dir(paths, &i.name, e)).len(); }
        }
        s.missing = !d.exists() && (!s.users.is_empty() || !s.broken.is_empty());
        if !s.users.is_empty() {
            match e.kind { Kind::Folder => stats.folders += 1, Kind::File => stats.files += 1 }
            stats.total += s.size;
            stats.saved += s.size * (s.users.len() as u64).saturating_sub(1);
            if !e.native() { connected.extend(s.users.iter().cloned()); }
        }
        out.push(s);
    }
    // instances linked to at least one shared folder or file (the built-in STClient folders aside)
    stats.instances = connected.len();
    (stats, out)
}

#[cfg(test)]
mod tests;
