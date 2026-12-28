use crate::{auth, install, instance::Instance, java, manifest::*, paths::Paths};
use anyhow::{Context, Result};
use sha1::{Digest, Sha1};
use std::{collections::HashMap, path::{Path, PathBuf}, process::{Command, Stdio}};

pub struct Account {
    pub username: String,
    pub uuid: String,
    pub access_token: String,
    pub user_type: String,
}

impl Account {
    /// Offline account with a stable UUID. Microsoft login replaces this.
    pub fn offline(name: &str) -> Self {
        let mut b: [u8; 16] = Sha1::digest(format!("OfflinePlayer:{name}"))[..16].try_into().unwrap();
        b[6] = (b[6] & 0x0f) | 0x30;
        b[8] = (b[8] & 0x3f) | 0x80;
        let h = hex::encode(b);
        Self {
            username: name.into(),
            uuid: format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32]),
            access_token: "0".into(),
            user_type: "legacy".into(),
        }
    }
}

fn flatten(args: &[Arg]) -> Vec<String> {
    let mut out = vec![];
    for a in args {
        match a {
            Arg::Plain(s) => out.push(s.clone()),
            Arg::Conditional { rules, value } if rules_allow(rules) => match value {
                OneOrMany::One(s) => out.push(s.clone()),
                OneOrMany::Many(v) => out.extend(v.iter().cloned()),
            },
            _ => {}
        }
    }
    out
}

fn subst(s: &str, vars: &HashMap<&str, String>) -> String {
    let mut s = s.to_string();
    for (k, v) in vars { s = s.replace(&format!("${{{k}}}"), v); }
    s
}

/// Forge and NeoForge load Minecraft themselves and skip the vanilla jar on the classpath by its file
/// name, which they expect to be "<their version id>.jar". Here it is "<Minecraft version>.jar"; without
/// this the game stops with "Module minecraft contains package ..., module _1._18._2 exports package ...".
fn skip_vanilla_jar(arg: String, jar_id: &str) -> String {
    if arg.starts_with("-DignoreList=") { format!("{arg},{jar_id}.jar") } else { arg }
}

pub fn build_command(paths: &Paths, inst: &Instance, meta: &VersionMeta, acct: &Account, java: &Path) -> Result<Command> {
    let vdir = paths.version_dir(&meta.jar_id);
    let sep = if cfg!(windows) { ";" } else { ":" };
    let game_dir = inst.game_dir(paths);
    std::fs::create_dir_all(&game_dir)?;

    let mut cp: Vec<String> = meta
        .libraries
        .iter()
        .filter(|l| l.allowed())
        .filter_map(|l| l.artifact())
        .map(|a| paths.libraries().join(&a.path).to_string_lossy().into_owned())
        .collect();
    cp.push(vdir.join(format!("{}.jar", meta.jar_id)).to_string_lossy().into_owned());

    let s = |p: &Path| p.to_string_lossy().into_owned();
    let vars: HashMap<&str, String> = HashMap::from([
        ("auth_player_name", acct.username.clone()),
        ("auth_uuid", acct.uuid.clone()),
        ("auth_access_token", acct.access_token.clone()),
        ("auth_session", acct.access_token.clone()),
        ("user_type", acct.user_type.clone()),
        ("user_properties", "{}".into()),
        ("clientid", "0".into()),
        ("auth_xuid", "0".into()),
        ("version_name", meta.id.clone()),
        ("version_type", meta.kind.clone()),
        ("game_directory", s(&game_dir)),
        ("assets_root", s(&paths.assets())),
        ("game_assets", s(&paths.assets())),
        ("assets_index_name", meta.asset_index.id.clone()),
        ("natives_directory", s(&vdir.join("natives"))),
        ("library_directory", s(&paths.libraries())),
        ("classpath_separator", sep.into()),
        ("classpath", cp.join(sep)),
        ("launcher_name", "STClient".into()),
        ("launcher_version", env!("CARGO_PKG_VERSION").into()),
    ]);

    let (jvm, game) = match (&meta.arguments, &meta.minecraft_arguments) {
        (Some(a), _) => (flatten(&a.jvm), flatten(&a.game)),
        (None, Some(legacy)) => (
            vec!["-Djava.library.path=${natives_directory}".into(), "-cp".into(), "${classpath}".into()],
            legacy.split_whitespace().map(String::from).collect(),
        ),
        _ => anyhow::bail!("version has no launch arguments"),
    };

    let mut cmd = Command::new(java);
    crate::hide_console(&mut cmd);
    cmd.current_dir(&game_dir)
        .arg(format!("-Xms{}M", inst.min_ram_mb))
        .arg(format!("-Xmx{}M", inst.max_ram_mb))
        .args(&inst.jvm_args)
        .args(jvm.iter().map(|a| skip_vanilla_jar(subst(a, &vars), &meta.jar_id)))
        .arg(&meta.main_class)
        .args(game.iter().map(|a| subst(a, &vars)));
    Ok(cmd)
}

/// Minecraft 1.20+ lists the Quick Play arguments in its version file.
pub fn supports_quick_play(meta: &VersionMeta) -> bool {
    let Some(a) = &meta.arguments else { return false };
    a.game.iter().any(|x| match x {
        Arg::Plain(s) => s.contains("quickPlay"),
        Arg::Conditional { value, .. } => match value {
            OneOrMany::One(s) => s.contains("quickPlay"),
            OneOrMany::Many(v) => v.iter().any(|s| s.contains("quickPlay")),
        },
    })
}

/// Where to go right after the game starts (Minecraft 1.20+ "Quick Play").
#[derive(Clone, Debug, PartialEq)]
pub enum QuickPlay {
    Server(String), // host[:port]
    World(String),  // folder name under saves/
}

/// Shared, live game output (stdout + stderr), capped.
#[derive(Default)]
pub struct GameOutput {
    pub lines: Vec<String>,
    pub dropped: usize,
    /// Server the game is connected to right now (None in menus/singleplayer, as far as the log tells).
    pub server: Option<String>,
}
impl GameOutput {
    pub const CAP: usize = 20_000;
    pub fn push(&mut self, line: String) {
        if self.lines.len() >= Self::CAP {
            self.lines.drain(..1000);
            self.dropped += 1000;
        }
        if let Some(addr) = crate::recent::parse_connect(&line) { self.server = Some(addr); }
        else if line.contains("Starting integrated minecraft server") || line.contains("Stopping!") { self.server = None; }
        self.lines.push(line);
    }
}
pub type SharedOutput = std::sync::Arc<std::sync::Mutex<GameOutput>>;

#[derive(Default, Clone)]
pub struct LaunchOpts {
    /// Setting this stops the game (or skips launching it if it has not started yet).
    pub kill: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Receives the game's output line by line.
    pub output: Option<SharedOutput>,
    pub quick_play: Option<QuickPlay>,
    /// Keep the STClient Social mod in Fabric/Quilt instances (Some(false) removes it, None leaves mods alone).
    pub social_mod: Option<bool>,
}

/// What happened when the game exited.
pub struct GameExit {
    pub status: std::process::ExitStatus,
    pub killed: bool,
    pub secs: u64,
    /// Newest crash report written during this run, if any.
    pub crash_report: Option<PathBuf>,
}

/// Prepares (installing anything missing) and runs an instance. Blocks until the game exits.
pub async fn run_instance(paths: &Paths, http: &reqwest::Client, name: &str, offline: bool, username: &str) -> Result<std::process::ExitStatus> {
    Ok(run_instance_with(paths, http, name, offline, username, LaunchOpts::default()).await?.status)
}

/// Like [`run_instance`]; setting `kill` stops the game (or skips launching it if it has not started yet).
pub async fn run_instance_killable(paths: &Paths, http: &reqwest::Client, name: &str, offline: bool, username: &str,
                                   kill: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Result<std::process::ExitStatus> {
    Ok(run_instance_with(paths, http, name, offline, username, LaunchOpts { kill, ..Default::default() }).await?.status)
}

/// Java for a version: the instance's own setting, then the user's per-version choice, then any
/// installed Java, and finally a built-in one that STClient downloads.
pub async fn java_for(paths: &Paths, http: &reqwest::Client, inst: &Instance, required: u32) -> Result<PathBuf> {
    if let Some(p) = &inst.java_path { return Ok(p.clone()); }
    let settings = java::Settings::load(paths);
    if let Some(p) = settings.path_for(required) { return Ok(p); }
    let exact = inst.loader.as_ref().map_or(false, |l| matches!(l.kind.as_str(), "forge" | "neoforge"));
    java::find_or_download(paths, http, required, exact).await
}

pub async fn run_instance_with(paths: &Paths, http: &reqwest::Client, name: &str, offline: bool, username: &str, opts: LaunchOpts) -> Result<GameExit> {
    use std::sync::atomic::Ordering;
    let inst = Instance::load(paths, name)?;
    let id = inst.loader.as_ref().map_or_else(|| inst.mc_version.clone(), |l| l.version_id.clone());
    let installed = paths.version_dir(&id).join(format!("{id}.json")).exists();
    let meta = if installed {
        resolve(paths, &id)? // works offline
    } else if inst.loader.is_some() {
        anyhow::bail!("loader '{id}' is missing; install the loader again");
    } else {
        install::install_version(paths, http, &id, false).await?
    };
    let required = meta.java_version.as_ref().map_or(8, |j| j.major_version);
    let java = java_for(paths, http, &inst, required).await?;
    let acct = if offline {
        Account::offline(username)
    } else {
        match auth::active_account(paths, http).await {
            Ok(Some(a)) => a,
            Ok(None) => {
                eprintln!("no account selected; launching offline as {username}");
                Account::offline(username)
            }
            // No internet (or Microsoft is down): singleplayer still works with the cached identity.
            Err(e) => match auth::cached_identity(paths) {
                Some((name, uuid)) => {
                    eprintln!("could not refresh the Microsoft session ({e:#}); launching offline as {name}");
                    Account { username: name, uuid, access_token: "0".into(), user_type: "msa".into() }
                }
                None => return Err(e),
            },
        }
    };
    if acct.user_type != "msa" {
        if let Err(e) = crate::skin::prepare_local_pack(paths, &inst, &acct.username) { eprintln!("local skin: {e:#}"); }
    }
    let mut cmd = build_command(paths, &inst, &meta, &acct, &java)?;
    // global JVM arguments from Settings -> Java (instance arguments are already in the command)
    let settings = java::Settings::load(paths);
    if !settings.jvm_args.trim().is_empty() && inst.jvm_args.is_empty() {
        // must come before the main class, so rebuild with them in front
        let mut c = Command::new(&java);
        crate::hide_console(&mut c);
        c.current_dir(inst.game_dir(paths));
        c.args(settings.jvm_args.split_whitespace());
        c.args(cmd.get_args());
        cmd = c;
    }
    match &opts.quick_play {
        Some(QuickPlay::Server(addr)) if supports_quick_play(&meta) => { cmd.arg("--quickPlayMultiplayer").arg(addr); }
        Some(QuickPlay::Server(addr)) => {
            // before 1.20: the old --server/--port arguments
            let (host, port) = addr.rsplit_once(':').filter(|(_, p)| p.parse::<u16>().is_ok()).unwrap_or((addr.as_str(), "25565"));
            cmd.arg("--server").arg(host).arg("--port").arg(port);
        }
        Some(QuickPlay::World(w)) if supports_quick_play(&meta) => { cmd.arg("--quickPlaySingleplayer").arg(w); }
        Some(QuickPlay::World(_)) => eprintln!("this Minecraft version cannot open a world directly; starting at the title screen"),
        None => {}
    }
    if opts.kill.load(Ordering::SeqCst) { anyhow::bail!("stopped before the game started"); }
    // the STClient Social mod (never blocks the game: a failure is only logged)
    match opts.social_mod {
        Some(true) if crate::social_mod::supported(&inst) => match tokio::time::timeout(std::time::Duration::from_secs(20), crate::social_mod::ensure(paths, http, &inst)).await {
            Ok(Ok(Some(p))) => eprintln!("STClient Social mod: {}", p.display()),
            Ok(Ok(None)) => {}
            Ok(Err(e)) => eprintln!("STClient Social mod not installed: {e:#}"),
            Err(_) => eprintln!("STClient Social mod not installed: timed out"),
        },
        Some(false) => crate::social_mod::remove(paths, &inst),
        _ => {}
    }
    // Shared Storage: check/repair links and copy in copy-synced files
    crate::shared::before_launch(paths, &inst.name);
    let started = std::time::Instant::now();
    let started_at = std::time::SystemTime::now();
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().context("could not start Java")?;
    // Keep this run's output (for crash screens / the Logs tab) and also write it to disk.
    let out: SharedOutput = opts.output.clone().unwrap_or_default();
    let log_path = Instance::dir(paths, &inst.name).join("last-launch.log");
    let log_file = std::sync::Arc::new(std::sync::Mutex::new(std::fs::File::create(&log_path).ok()));
    let mut readers = vec![];
    let tracker = std::sync::Arc::new(std::sync::Mutex::new(crate::recent::Tracker::default()));
    for pipe in [child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>), child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>)].into_iter().flatten() {
        let out = out.clone();
        let file = log_file.clone();
        let tracker = tracker.clone();
        readers.push(std::thread::spawn(move || {
            use std::io::{BufRead, Write};
            let mut r = std::io::BufReader::new(pipe);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match r.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string();
                        if let Ok(mut f) = file.lock() { if let Some(f) = f.as_mut() { let _ = writeln!(f, "{line}"); } }
                        if let Ok(mut t) = tracker.lock() { t.observe(&line); }
                        if let Ok(mut o) = out.lock() { o.push(line); }
                    }
                }
            }
        }));
    }
    let mut killed = false;
    let status = loop {
        if let Some(st) = child.try_wait()? { break st; }
        if opts.kill.load(Ordering::SeqCst) {
            killed = true;
            let _ = child.kill();
            break child.wait()?;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    };
    for r in readers { let _ = r.join(); }
    crate::shared::after_exit(paths, &inst.name);
    // the STClient Social mod's sign-in ends with the game
    crate::community::remove_game_session(&inst.game_dir(paths));
    let secs = started.elapsed().as_secs();
    let _ = Instance::add_playtime(paths, &inst.name, secs);
    let seen = tracker.lock().map(|t| t.servers.clone()).unwrap_or_default();
    let _ = crate::recent::record_run(paths, &inst, &seen, started_at);
    let crash_report = std::fs::read_dir(inst.game_dir(paths).join("crash-reports")).ok().and_then(|rd| {
        rd.flatten()
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .filter(|(t, _)| *t >= started_at)
            .max_by_key(|(t, _)| *t)
            .map(|(_, p)| p)
    });
    Ok(GameExit { status, killed, secs, crash_report })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forge_skips_the_vanilla_jar_under_its_real_name() {
        assert_eq!(skip_vanilla_jar("-DignoreList=asm,1.18.2-forge-40.3.0.jar".into(), "1.18.2"), "-DignoreList=asm,1.18.2-forge-40.3.0.jar,1.18.2.jar");
        assert_eq!(skip_vanilla_jar("-Xss1M".into(), "1.18.2"), "-Xss1M");
    }
}
