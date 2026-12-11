use crate::{auth, install, instance::Instance, java, manifest::*, paths::Paths};
use anyhow::{Context, Result};
use sha1::{Digest, Sha1};
use std::{collections::HashMap, path::Path, process::Command};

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
    cmd.current_dir(&game_dir)
        .arg(format!("-Xms{}M", inst.min_ram_mb))
        .arg(format!("-Xmx{}M", inst.max_ram_mb))
        .args(&inst.jvm_args)
        .args(jvm.iter().map(|a| subst(a, &vars)))
        .arg(&meta.main_class)
        .args(game.iter().map(|a| subst(a, &vars)));
    Ok(cmd)
}

/// Prepares (installing anything missing) and runs an instance. Blocks until the game exits.
pub async fn run_instance(paths: &Paths, http: &reqwest::Client, name: &str, offline: bool, username: &str) -> Result<std::process::ExitStatus> {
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
    let java = match &inst.java_path {
        Some(p) => p.clone(),
        None => {
            let all = java::detect(paths);
            java::pick(&all, required)
                .map(|j| j.path.clone())
                .with_context(|| format!("Java {required} not found; install it or set java_path in instance.json"))?
        }
    };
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
    let started = std::time::Instant::now();
    let status = tokio::task::spawn_blocking(move || cmd.status()).await??;
    let _ = Instance::add_playtime(paths, &inst.name, started.elapsed().as_secs());
    Ok(status)
}
