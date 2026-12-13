//! Finds Minecraft launchers and instances on this computer and converts them to STClient instances.
//!
//! Detection is structural, not a fixed list: any folder that looks like a Minecraft game directory
//! (mods / saves / resourcepacks / options.txt ...) or carries a known instance metadata file is found.
//! Known formats get exact metadata: MultiMC/Prism (instance.cfg + mmc-pack.json), ATLauncher,
//! GDLauncher, CurseForge app (minecraftinstance.json), OneClient-style .instance.json, the official
//! launcher (launcher_profiles.json) and FastClient (profiles.json). Unknown ones are still listed
//! under their folder name, with the version guessed from logs when possible.
//!
//! Importing COPIES files. The original launcher folders are never modified or deleted.
use crate::{instance::{copy_dir, Instance}, paths::Paths};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct Candidate {
    pub name: String,
    pub game_dir: PathBuf,
    pub mc_version: Option<String>,
    pub loader: Option<String>, // fabric | quilt | forge | neoforge
    pub loader_version: Option<String>,
    pub format: String,         // how it was recognised
    pub counts: Vec<(String, usize)>, // ("mods", 12), ("saves", 3) ...
    pub problem: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Detected {
    pub launcher: String,
    pub root: PathBuf,
    /// One of the launchers STClient knows by name (others go under "Detected Minecraft Launchers").
    pub known: bool,
    pub instances: Vec<Candidate>,
}

const MARKERS: [&str; 9] = ["mods", "saves", "resourcepacks", "shaderpacks", "config", "options.txt", "screenshots", "datapacks", "worlds"];
const CONTAINERS: [&str; 4] = ["instances", "clusters", "profiles", "modpacks"];
/// Never descended into while scanning (big or irrelevant).
const SKIP_DIRS: [&str; 40] = [
    "node_modules", ".git", ".cache", ".cargo", ".rustup", ".npm", ".m2", ".gradle", ".sdkman", ".nvm", ".pyenv",
    "Trash", ".Trash", "snap", "proc", ".wine", ".steam", "Steam", "steamapps", "VirtualBox VMs", ".vscode", ".mozilla",
    "WebKitCache", "CacheStorage", "Cache", "GPUCache", "Code Cache", "assets", "libraries", "versions", "natives",
    "runtime", "runtimes", "java", "jre", "logs", "crash-reports", "webcache2", "__pycache__", "site-packages",
];
/// Launcher-internal entries that are not copied into an STClient instance.
const NO_COPY: [&str; 22] = [
    "versions", "libraries", "assets", "natives", "logs", "crash-reports", "launcher", "webcache2", "webcache", "runtime",
    "cache", "bin", ".mixin.out", ".fabric", "quickPlay", "staging", "update_files", "downloads", "instance.json",
    ".instance.json", "usercache.json", "usernamecache.json",
];
const MAX_DIRS: usize = 80_000;

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}
fn str_of(v: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| v.get(*k).and_then(|x| x.as_str()).map(String::from)).filter(|s| !s.is_empty())
}

pub fn normalize_loader(s: &str) -> Option<String> {
    let l = s.to_ascii_lowercase();
    if l.contains("neoforge") || l.contains("neoforged") { Some("neoforge".into()) }
    else if l.contains("quilt") { Some("quilt".into()) }
    else if l.contains("fabric") { Some("fabric".into()) }
    else if l.contains("forge") { Some("forge".into()) }
    else { None }
}

/// "fabric-loader-0.15.11-1.20.1", "1.20.1-forge-47.2.0", "neoforge-21.1.77", "1.21.1" -> (mc, loader, loader version)
pub fn parse_version_id(id: &str) -> (Option<String>, Option<String>, Option<String>) {
    if id.starts_with("latest-") || id.is_empty() { return (None, None, None); }
    if let Some(rest) = id.strip_prefix("fabric-loader-").or_else(|| id.strip_prefix("quilt-loader-")) {
        let loader = if id.starts_with("fabric") { "fabric" } else { "quilt" };
        if let Some((lv, mc)) = rest.split_once('-') { return (Some(mc.into()), Some(loader.into()), Some(lv.into())); }
    }
    if let Some((mc, lv)) = id.split_once("-forge-") { return (Some(mc.into()), Some("forge".into()), Some(lv.into())); }
    if let Some(lv) = id.strip_prefix("neoforge-") {
        // NeoForge 21.1.x targets MC 1.21.1; 20.4.x -> 1.20.4; 26.x targets the year-based versions
        let mut it = lv.split('.');
        let (a, b) = (it.next().unwrap_or(""), it.next().unwrap_or("0"));
        let mc = if a.parse::<u32>().map_or(false, |n| n < 25) { if b == "0" { format!("1.{a}") } else { format!("1.{a}.{b}") } } else { format!("{a}.{b}") };
        return (Some(mc), Some("neoforge".into()), Some(lv.into()));
    }
    if id.chars().next().map_or(false, |c| c.is_ascii_digit()) { (Some(id.into()), None, None) } else { (None, None, None) }
}

/// Reads "Loading Minecraft X with Fabric Loader Y" style lines from the game's latest log.
fn version_from_log(game: &Path) -> (Option<String>, Option<String>, Option<String>) {
    let Ok(text) = std::fs::read_to_string(game.join("logs").join("latest.log")) else { return (None, None, None) };
    for line in text.lines().take(400) {
        if let Some(i) = line.find("Loading Minecraft ") {
            let rest = &line[i + 18..];
            let mut w = rest.split_whitespace();
            let mc = w.next().map(String::from);
            if rest.contains("Fabric Loader") || rest.contains("Quilt Loader") {
                let loader = if rest.contains("Quilt") { "quilt" } else { "fabric" };
                let lv = rest.rsplit(' ').next().map(String::from);
                return (mc, Some(loader.into()), lv);
            }
            return (mc, None, None);
        }
        if let Some(i) = line.find("--fml.mcVersion, ") {
            let mc = line[i + 17..].split(|c: char| c == ',' || c.is_whitespace()).next().map(String::from);
            let loader = if line.contains("neoforge") || line.contains("--fml.neoForgeVersion") { "neoforge" } else { "forge" };
            return (mc, Some(loader.into()), None);
        }
        if let Some(i) = line.find("Minecraft Version: ") {
            return (line[i + 19..].split_whitespace().next().map(String::from), None, None);
        }
    }
    (None, None, None)
}

/// Player data that download caches never have.
const PLAYER_DATA: [&str; 5] = ["saves", "worlds", "options.txt", "screenshots", "servers.dat"];
/// Path segments that never name a launcher.
const GENERIC: [&str; 16] = [".local", "share", ".config", "data", "app", ".var", "roaming", "appdata", "local", "games", "documents", "desktop", "downloads", "programs", "library", "application support"];

fn is_game_dir(d: &Path) -> bool {
    let markers = MARKERS.iter().filter(|m| d.join(m).exists()).count();
    let player = PLAYER_DATA.iter().any(|m| d.join(m).exists());
    (markers >= 2 && player) || markers >= 4
}

fn count_dir(d: &Path) -> usize {
    std::fs::read_dir(d).map(|r| r.flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).count()).unwrap_or(0)
}

fn counts(game: &Path) -> Vec<(String, usize)> {
    let mut v = vec![];
    for (label, dirs) in [("mods", &["mods"][..]), ("resource packs", &["resourcepacks"]), ("shaders", &["shaderpacks"]), ("worlds", &["saves", "worlds"]), ("screenshots", &["screenshots"])] {
        let n: usize = dirs.iter().map(|d| count_dir(&game.join(d))).sum();
        if n > 0 { v.push((label.to_string(), n)); }
    }
    v
}

fn candidate(name: String, game: PathBuf, (mc, loader, lv): (Option<String>, Option<String>, Option<String>), format: &str) -> Candidate {
    let (mc, loader, lv) = if mc.is_none() {
        let (m2, l2, v2) = version_from_log(&game);
        (m2, loader.or(l2), lv.or(v2))
    } else { (mc, loader, lv) };
    let problem = if !game.is_dir() { Some("the game folder does not exist (never launched?)".into()) }
        else if mc.is_none() { Some("Minecraft version not detected; choose it before importing".into()) }
        else { None };
    Candidate { name, counts: if game.is_dir() { counts(&game) } else { vec![] }, game_dir: game, mc_version: mc, loader, loader_version: lv, format: format.into(), problem }
}

// ------------------------------------------------------------------ format readers

/// MultiMC / Prism / PolyMC: <inst>/instance.cfg + mmc-pack.json, game in .minecraft or minecraft.
fn read_mmc(d: &Path) -> Option<Candidate> {
    let cfg = std::fs::read_to_string(d.join("instance.cfg")).ok()?;
    let name = cfg.lines().find_map(|l| l.strip_prefix("name=")).map(String::from)
        .unwrap_or_else(|| d.file_name().unwrap_or_default().to_string_lossy().into_owned());
    let game = [".minecraft", "minecraft"].iter().map(|g| d.join(g)).find(|p| p.is_dir()).unwrap_or_else(|| d.join(".minecraft"));
    let (mut mc, mut loader, mut lv) = (None, None, None);
    if let Some(pack) = read_json(&d.join("mmc-pack.json")) {
        for c in pack["components"].as_array().into_iter().flatten() {
            let uid = c["uid"].as_str().unwrap_or("");
            let ver = c["version"].as_str().map(String::from);
            match uid {
                "net.minecraft" => mc = ver,
                "net.fabricmc.fabric-loader" => { loader = Some("fabric".into()); lv = ver; }
                "org.quiltmc.quilt-loader" => { loader = Some("quilt".into()); lv = ver; }
                "net.minecraftforge" => { loader = Some("forge".into()); lv = ver; }
                "net.neoforged" => { loader = Some("neoforge".into()); lv = ver; }
                _ => {}
            }
        }
    }
    if mc.is_none() { mc = cfg.lines().find_map(|l| l.strip_prefix("IntendedVersion=")).map(String::from); }
    Some(candidate(name, game, (mc, loader, lv), "MultiMC/Prism instance"))
}

/// Generic JSON metadata used by many launchers (OneClient, ATLauncher, GDLauncher, CurseForge app, ...).
fn read_json_meta(d: &Path) -> Option<Candidate> {
    for (file, fmt) in [(".instance.json", "instance metadata"), ("minecraftinstance.json", "CurseForge instance"), ("instance.json", "launcher instance"), ("config.json", "launcher instance")] {
        let Some(v) = read_json(&d.join(file)) else { continue };
        if file == "instance.json" && v.get("max_ram_mb").is_some() { return None; } // an STClient instance
        // CurseForge app
        if let Some(gv) = str_of(&v, &["gameVersion"]) {
            let ml = v["baseModLoader"]["name"].as_str().unwrap_or("");
            let (_, l, lv) = parse_version_id(ml);
            let l = l.or_else(|| normalize_loader(ml));
            let name = str_of(&v, &["name"]).unwrap_or_else(|| d.file_name().unwrap_or_default().to_string_lossy().into_owned());
            return Some(candidate(name, d.to_path_buf(), (Some(gv), l, lv), fmt));
        }
        // GDLauncher: { loader: { mcVersion, loaderType, loaderVersion } }
        if let Some(mcv) = v["loader"]["mcVersion"].as_str() {
            let l = v["loader"]["loaderType"].as_str().and_then(normalize_loader);
            let name = str_of(&v, &["name"]).unwrap_or_else(|| d.file_name().unwrap_or_default().to_string_lossy().into_owned());
            return Some(candidate(name, d.to_path_buf(), (Some(mcv.into()), l, v["loader"]["loaderVersion"].as_str().map(String::from)), fmt));
        }
        // ATLauncher: { id: "1.20.1", launcher: { name, loaderVersion: { type, version } } }
        if v.get("launcher").is_some() && v["id"].is_string() {
            let name = v["launcher"]["name"].as_str().map(String::from).unwrap_or_else(|| d.file_name().unwrap_or_default().to_string_lossy().into_owned());
            let l = v["launcher"]["loaderVersion"]["type"].as_str().and_then(normalize_loader);
            let lv = v["launcher"]["loaderVersion"]["version"].as_str().map(String::from);
            let game = if d.join(".minecraft").is_dir() { d.join(".minecraft") } else { d.to_path_buf() };
            return Some(candidate(name, game, (v["id"].as_str().map(String::from), l, lv), "ATLauncher instance"));
        }
        // OneClient and similar: mc_version / minecraft_version / version + loader
        if let Some(mcv) = str_of(&v, &["mc_version", "minecraft_version", "minecraftVersion", "gameVersion", "version"]) {
            if !mcv.chars().next().map_or(false, |c| c.is_ascii_digit()) { continue; }
            let l = str_of(&v, &["mc_loader", "loader", "modLoader", "mod_loader"]).and_then(|x| normalize_loader(&x));
            let lv = str_of(&v, &["mc_loader_version", "loader_version", "loaderVersion"]);
            let name = str_of(&v, &["name", "title"]).unwrap_or_else(|| d.file_name().unwrap_or_default().to_string_lossy().into_owned());
            let game = if d.join(".minecraft").is_dir() { d.join(".minecraft") } else { d.to_path_buf() };
            return Some(candidate(name, game, (Some(mcv), l, lv), fmt));
        }
    }
    None
}

/// Official launcher: profiles in launcher_profiles.json. Profiles with their own gameDir are separate
/// instances; the rest share the root folder, which is offered once if it holds game data.
fn read_official(root: &Path) -> Vec<Candidate> {
    let Some(v) = read_json(&root.join("launcher_profiles.json")) else { return vec![] };
    let mut out = vec![];
    let mut root_version: Option<(String, String)> = None; // (lastUsed, version id)
    for (_, p) in v["profiles"].as_object().into_iter().flatten() {
        let vid = p["lastVersionId"].as_str().unwrap_or("");
        match p["gameDir"].as_str().filter(|g| !g.is_empty()) {
            Some(g) => {
                let name = p["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(vid).to_string();
                out.push(candidate(name, PathBuf::from(g), parse_version_id(vid), "Minecraft Launcher profile"));
            }
            None => {
                let used = p["lastUsed"].as_str().unwrap_or("").to_string();
                let concrete = !vid.starts_with("latest-");
                if concrete && root_version.as_ref().map_or(true, |(u, _)| used > *u) { root_version = Some((used, vid.to_string())); }
            }
        }
    }
    if is_game_dir(root) {
        let ids = root_version.map(|(_, v)| parse_version_id(&v)).unwrap_or((None, None, None));
        out.push(candidate("Minecraft Launcher (default)".into(), root.to_path_buf(), ids, "Minecraft Launcher folder"));
    }
    out
}

/// FastClient-style: profiles.json { profiles: [{ id, name, version, modLoader }] } + settings.json gameDirectory.
fn read_profiles_json(root: &Path) -> Vec<Candidate> {
    let Some(v) = read_json(&root.join("profiles.json")) else { return vec![] };
    let list = v["profiles"].as_array().cloned().unwrap_or_default();
    if list.is_empty() || list[0].get("version").is_none() { return vec![]; }
    let base = read_json(&root.join("settings.json")).and_then(|s| str_of(&s, &["gameDirectory", "gameDir", "instancesDir"])).map(PathBuf::from);
    list.iter().map(|p| {
        let id = p["id"].as_str().unwrap_or("profile").to_string();
        let name = p["name"].as_str().unwrap_or(&id).to_string();
        let game = base.as_ref().and_then(|b| {
            [b.join("profiles").join(&id), b.join("instances").join(&id), b.join(&id), b.clone()].into_iter().find(|g| is_game_dir(g))
        }).unwrap_or_else(|| base.clone().unwrap_or_else(|| root.join(&id)));
        let l = p["modLoader"].as_str().and_then(normalize_loader);
        candidate(name, game, (p["version"].as_str().map(String::from), l, None), "launcher profile")
    }).collect()
}

// ------------------------------------------------------------------ naming

fn launcher_name(root: &Path) -> (String, bool) {
    let n = root.file_name().unwrap_or_default().to_string_lossy().to_string();
    let l = root.to_string_lossy().to_ascii_lowercase();
    let known = [
        ("prismlauncher", "Prism Launcher"), ("polymc", "PolyMC"), ("multimc", "MultiMC"), ("fastclient", "FastClient"),
        ("sklauncher", "SKLauncher"), ("atlauncher", "ATLauncher"), ("gdlauncher", "GDLauncher"), ("curseforge", "CurseForge"),
        ("modrinthapp", "Modrinth App"), ("com.modrinth.theseus", "Modrinth App"), ("tlauncher", "TLauncher"),
        ("lunarclient", "Lunar Client"), ("feather", "Feather Client"), ("oneclient", "OneClient"), ("pollymc", "PollyMC"),
        ("hmcl", "HMCL"), ("xmcl", "X Minecraft Launcher"), ("technic", "Technic Launcher"), ("labymod", "LabyMod"), ("badlion", "Badlion Client"),
    ];
    if let Some((_, label)) = known.iter().find(|(k, _)| l.contains(k)) { return (label.to_string(), true); }
    if n == ".minecraft" && root.join("launcher_profiles.json").exists() { return ("Minecraft Launcher".into(), true); }
    let pretty = n.trim_start_matches('.');
    let mut c = pretty.chars();
    let pretty = match c.next() { Some(f) => f.to_uppercase().collect::<String>() + c.as_str(), None => n.clone() };
    (pretty, false)
}

// ------------------------------------------------------------------ scanning

/// Where to look: Windows %APPDATA% (hidden and visible folders), Linux the home folder.
pub fn scan_roots() -> Vec<PathBuf> {
    let mut v = vec![];
    if cfg!(windows) {
        if let Ok(a) = std::env::var("APPDATA") { v.push(PathBuf::from(a)); }
    } else if let Some(h) = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf()) {
        v.push(h);
    }
    v
}

/// Recognises a single folder (used by the scan and by "choose a folder manually").
fn recognise(d: &Path, out: &mut Vec<(PathBuf, Candidate)>) -> bool {
    if d.join("instance.cfg").is_file() {
        if let Some(c) = read_mmc(d) { out.push((d.to_path_buf(), c)); }
        return true;
    }
    if d.join("launcher_profiles.json").is_file() {
        for c in read_official(d) { out.push((d.to_path_buf(), c)); }
        return true;
    }
    if d.join("profiles.json").is_file() {
        let v = read_profiles_json(d);
        if !v.is_empty() { for c in v { out.push((d.to_path_buf(), c)); } return true; }
    }
    if let Some(c) = read_json_meta(d) { out.push((d.to_path_buf(), c)); return true; }
    if d.join("instance.json").is_file() && read_json(&d.join("instance.json")).map_or(false, |v| v.get("max_ram_mb").is_some()) {
        return true; // STClient's own instance: skip
    }
    if is_game_dir(d) {
        let own = d.file_name().unwrap_or_default().to_string_lossy().trim_start_matches('.').to_string();
        let name = if own.eq_ignore_ascii_case("minecraft") {
            // a shared .minecraft inside some launcher's folder: name it after the launcher
            let parent = d.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().trim_start_matches('.').to_string()).unwrap_or_default();
            if parent.is_empty() { "Minecraft".into() } else { format!("{parent} (shared .minecraft)") }
        } else { own };
        out.push((d.to_path_buf(), candidate(name, d.to_path_buf(), (None, None, None), "Minecraft game folder")));
        return true;
    }
    false
}

/// The launcher a found folder belongs to: the folder itself when it holds launcher files, the parent of an
/// instances/clusters/... container, otherwise the nearest ancestor with a meaningful (non-generic) name.
fn launcher_root(found: &Path, scan_root: &Path) -> PathBuf {
    if found.join("profiles.json").is_file() || found.join("launcher_profiles.json").is_file() { return found.to_path_buf(); }
    if let Some(parent) = found.parent() {
        let pn = parent.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        if CONTAINERS.contains(&pn.as_str()) { if let Some(gp) = parent.parent() { return gp.to_path_buf(); } }
    }
    let mut p = found.parent();
    while let Some(a) = p {
        if a == scan_root || !a.starts_with(scan_root) { break; }
        let n = a.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        if !GENERIC.contains(&n.as_str()) { return a.to_path_buf(); }
        p = a.parent();
    }
    found.to_path_buf()
}

/// Scans the usual locations. Runs on a blocking thread; bounded by depth and folder count.
pub fn scan(paths: &Paths) -> Vec<Detected> {
    let task = crate::progress::start("Scanning for Minecraft launchers", 0);
    let mut found: Vec<(PathBuf, PathBuf, Candidate)> = vec![]; // (scan root, folder, candidate)
    let own = paths.root.clone();
    for root in scan_roots() {
        let mut q: VecDeque<(PathBuf, usize)> = VecDeque::from([(root.clone(), 0)]);
        let mut visited = 0usize;
        while let Some((d, depth)) = q.pop_front() {
            visited += 1;
            if visited > MAX_DIRS { break; }
            if visited % 500 == 0 { task.set(visited as u64, 0); }
            if d == own || d.starts_with(&own) { continue; }
            if depth > 0 {
                let mut local = vec![];
                if recognise(&d, &mut local) {
                    for (dir, c) in local { found.push((root.clone(), dir, c)); }
                    continue; // don't descend into an instance
                }
            }
            // flatpak apps keep launchers deeper (~/.var/app/<id>/data/<Launcher>/instances/<x>)
            let limit = if d.starts_with(root.join(".var")) { 8 } else { 6 };
            if depth >= limit { continue; }
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let Ok(ft) = e.file_type() else { continue };
                if !ft.is_dir() || ft.is_symlink() { continue; }
                let n = e.file_name().to_string_lossy().into_owned();
                if SKIP_DIRS.iter().any(|s| s.eq_ignore_ascii_case(&n)) { continue; }
                // inside a game folder only containers can hold more instances
                q.push_back((e.path(), depth + 1));
            }
        }
    }
    group(found)
}

fn group(found: Vec<(PathBuf, PathBuf, Candidate)>) -> Vec<Detected> {
    let mut by_root: BTreeMap<PathBuf, Vec<Candidate>> = BTreeMap::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for (scan_root, dir, c) in found {
        if !seen.insert(c.game_dir.clone()) { continue; } // same game folder reached twice
        by_root.entry(launcher_root(&dir, &scan_root)).or_default().push(c);
    }
    let mut out: Vec<Detected> = by_root.into_iter().map(|(root, mut instances)| {
        instances.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        let (launcher, known) = launcher_name(&root);
        Detected { launcher, root, known, instances }
    }).collect();
    out.sort_by(|a, b| b.known.cmp(&a.known).then(a.launcher.cmp(&b.launcher)));
    out
}

/// Inspects a folder the user picked by hand (a launcher folder, an instance, or a game folder).
pub fn inspect(dir: &Path) -> Result<Detected> {
    if !dir.is_dir() { bail!("{} is not a folder", dir.display()); }
    let mut found = vec![];
    if !recognise(dir, &mut found) {
        // maybe a launcher root: look one/two levels down (instances/<x>, <x>)
        for sub in std::fs::read_dir(dir)?.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
            if !recognise(&sub, &mut found) {
                let n = sub.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
                if CONTAINERS.contains(&n.as_str()) {
                    for inner in std::fs::read_dir(&sub)?.flatten().map(|e| e.path()).filter(|p| p.is_dir()) { recognise(&inner, &mut found); }
                }
            }
        }
    }
    if found.is_empty() {
        bail!("no Minecraft instance was recognised in {}. Choose the folder that contains mods/, saves/ or options.txt", dir.display());
    }
    let (launcher, known) = launcher_name(dir);
    let mut instances: Vec<Candidate> = found.into_iter().map(|(_, c)| c).collect();
    instances.dedup_by(|a, b| a.game_dir == b.game_dir);
    Ok(Detected { launcher, root: dir.to_path_buf(), known, instances })
}

// ------------------------------------------------------------------ import

fn should_copy(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    !(NO_COPY.iter().any(|n| n.eq_ignore_ascii_case(name))
        || l.starts_with("launcher_") || l.starts_with("bootstrap_log") || l.starts_with("clientid")
        || l.ends_with(".log") || l == "treatment_tags.json" || l.starts_with("window_settings"))
}

/// Copies a detected instance into a new STClient instance (mods, resource packs, shaders, configs,
/// worlds, screenshots, options, servers ...). Never touches the source. Blocking: run off the UI thread.
pub fn import(paths: &Paths, c: &Candidate, name: &str, mc_version: &str, ram_mb: u32, launcher: &str) -> Result<Instance> {
    if !c.game_dir.is_dir() { bail!("the game folder {} does not exist", c.game_dir.display()); }
    if mc_version.trim().is_empty() { bail!("choose the Minecraft version first"); }
    let own = paths.root.canonicalize().unwrap_or_else(|_| paths.root.clone());
    if c.game_dir.canonicalize().map_or(false, |g| g.starts_with(&own)) { bail!("that folder is already managed by STClient"); }

    let mut inst = Instance::create(paths, name, mc_version.trim(), ram_mb)?;
    let game = inst.game_dir(paths);
    let entries: Vec<_> = std::fs::read_dir(&c.game_dir)?.flatten().collect();
    let task = crate::progress::start(format!("Importing {name}"), entries.len() as u64);
    let result = (|| -> Result<()> {
        for (i, e) in entries.iter().enumerate() {
            let n = e.file_name().to_string_lossy().into_owned();
            let ft = e.file_type()?;
            if ft.is_symlink() || !should_copy(&n) { continue; }
            task.label(format!("Importing {name}: {n}"));
            // some launchers call the worlds folder "worlds"; Minecraft expects "saves"
            let target = if n == "worlds" && !c.game_dir.join("saves").exists() { game.join("saves") } else { game.join(&n) };
            if ft.is_dir() { copy_dir(&e.path(), &target).with_context(|| format!("copying {n}"))?; }
            else { std::fs::copy(e.path(), &target).with_context(|| format!("copying {n}"))?; }
            task.set(i as u64 + 1, entries.len() as u64);
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = Instance::delete(paths, name); // don't leave half an instance behind
        return Err(e);
    }
    inst.imported_from = Some(format!("{launcher}: {}", c.game_dir.display()));
    inst.save(paths)?;
    Ok(inst)
}

/// Imports an STClient export ZIP (instance.json + game/) or a plain ZIP of a game folder.
pub fn import_zip(paths: &Paths, zip: &Path, name: &str, mc_version: Option<&str>) -> Result<Instance> {
    let tmp = paths.cache().join(format!("import-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let task = crate::progress::start(format!("Unpacking {}", zip.file_name().unwrap_or_default().to_string_lossy()), 0);
    let res = (|| -> Result<Instance> {
        crate::archive::extract(zip, &tmp, 8 << 30, |_| true, Some(&task))?;
        if let Some(mut meta) = read_json(&tmp.join("instance.json")).and_then(|v| serde_json::from_value::<Instance>(v).ok()) {
            let mut inst = Instance::create(paths, name, &meta.mc_version, meta.max_ram_mb)?;
            let game = inst.game_dir(paths);
            if tmp.join("game").is_dir() { copy_dir(&tmp.join("game"), &game)?; }
            for e in crate::instance::BANNER_EXTS {
                let b = tmp.join(format!("banner.{e}"));
                if b.exists() { std::fs::copy(&b, Instance::dir(paths, name).join(format!("banner.{e}")))?; }
            }
            meta.name = inst.name.clone();
            meta.java_path = None; // paths from another machine are meaningless here
            meta.created = inst.created;
            meta.imported_from = Some(format!("ZIP: {}", zip.display()));
            inst = meta;
            inst.save(paths)?;
            return Ok(inst);
        }
        let root = if is_game_dir(&tmp) { tmp.clone() } else {
            std::fs::read_dir(&tmp)?.flatten().map(|e| e.path()).find(|p| is_game_dir(p)).context("the ZIP does not contain a Minecraft instance")?
        };
        let (m, _, _) = version_from_log(&root);
        let mc = mc_version.map(String::from).or(m).context("choose the Minecraft version for this ZIP")?;
        let c = candidate(name.into(), root, (Some(mc.clone()), None, None), "ZIP");
        import(paths, &c, name, &mc, 4096, "ZIP")
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_ids() {
        assert_eq!(parse_version_id("fabric-loader-0.15.11-1.20.1"), (Some("1.20.1".into()), Some("fabric".into()), Some("0.15.11".into())));
        assert_eq!(parse_version_id("1.20.1-forge-47.2.0"), (Some("1.20.1".into()), Some("forge".into()), Some("47.2.0".into())));
        assert_eq!(parse_version_id("neoforge-21.1.77").0, Some("1.21.1".into()));
        assert_eq!(parse_version_id("neoforge-20.4.10").0, Some("1.20.4".into()));
        assert_eq!(parse_version_id("1.21.4"), (Some("1.21.4".into()), None, None));
        assert_eq!(parse_version_id("latest-release"), (None, None, None));
    }

    #[test]
    fn recognises_formats_and_imports_without_touching_source() {
        let base = std::env::temp_dir().join(format!("stc-import-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        // OneClient-style cluster
        let cl = base.join("home/.oneclient/clusters/26.2 Fabric");
        std::fs::create_dir_all(cl.join("mods")).unwrap();
        std::fs::create_dir_all(cl.join("worlds/MyWorld")).unwrap();
        std::fs::write(cl.join("mods/a.jar"), b"x").unwrap();
        std::fs::write(cl.join("worlds/MyWorld/level.dat"), b"w").unwrap();
        std::fs::write(cl.join(".instance.json"), br#"{"name":"26.2 Fabric","mc_version":"26.2","mc_loader":"Fabric"}"#).unwrap();
        // Prism instance
        let pr = base.join("home/.local/share/PrismLauncher/instances/Skyblock");
        std::fs::create_dir_all(pr.join(".minecraft/mods")).unwrap();
        std::fs::write(pr.join("instance.cfg"), "name=Skyblock\n").unwrap();
        std::fs::write(pr.join("mmc-pack.json"), br#"{"components":[{"uid":"net.minecraft","version":"1.20.1"},{"uid":"net.minecraftforge","version":"47.2.0"}]}"#).unwrap();

        let mut out = vec![];
        assert!(recognise(&cl, &mut out));
        assert!(recognise(&pr, &mut out));
        let scan_root = base.join("home");
        let g = group(out.into_iter().map(|(d, c)| (scan_root.clone(), d, c)).collect());
        let one = g.iter().find(|d| d.root.ends_with(".oneclient")).expect("oneclient grouped");
        assert!(one.known);
        assert_eq!(one.launcher, "OneClient");
        assert_eq!(one.instances[0].mc_version.as_deref(), Some("26.2"));
        assert_eq!(one.instances[0].loader.as_deref(), Some("fabric"));
        let prism = g.iter().find(|d| d.launcher == "Prism Launcher").expect("prism");
        assert_eq!(prism.instances[0].loader.as_deref(), Some("forge"));

        let paths = Paths { root: base.join("stclient") };
        let inst = import(&paths, &one.instances[0], "Imported", "26.2", 2048, "OneClient").unwrap();
        let game = inst.game_dir(&paths);
        assert!(game.join("mods/a.jar").exists());
        assert!(game.join("saves/MyWorld/level.dat").exists(), "worlds -> saves");
        assert!(!game.join(".instance.json").exists());
        assert!(cl.join("worlds/MyWorld/level.dat").exists(), "source untouched");
        std::fs::remove_dir_all(&base).unwrap();
    }
}
