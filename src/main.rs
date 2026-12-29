use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use stclient::{auth, community::Community, importer, library, http_client, install, instance::Instance, java, launch, loader::{self, LoaderKind}, manifest, mods::{self, Kind, Source}, paths::Paths, updater};

/// Passwords come from STCLIENT_PASSWORD or one line on stdin (never from the command line, which leaks into history).
fn read_password() -> Result<String> {
    if let Ok(p) = std::env::var("STCLIENT_PASSWORD") { return Ok(p); }
    eprint!("password: ");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

#[derive(Parser)]
#[command(name = "stclient", version, about = "STClient: fast Rust Minecraft launcher")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List Minecraft versions
    Versions {
        #[arg(long)]
        snapshots: bool,
    },
    /// Download a version (client, libraries, assets)
    Install { version: String },
    /// Re-verify every file's hash and re-download anything broken
    Repair { version: String },
    /// Manage instances
    Instance {
        #[command(subcommand)]
        cmd: InstanceCmd,
    },
    /// Search and install mods, resource packs and shaders
    Mods {
        #[command(subcommand)]
        cmd: ModsCmd,
    },
    /// Library: instances published by staff and creators
    Library {
        #[command(subcommand)]
        cmd: LibraryCmd,
    },
    /// Community: profiles, uploads, friends, messages
    Community {
        #[command(subcommand)]
        cmd: CommunityCmd,
    },
    /// List detected Java installs
    Java,
    /// Microsoft accounts
    Account {
        #[command(subcommand)]
        cmd: AccountCmd,
    },
    /// Find and import instances from other launchers
    Import {
        #[command(subcommand)]
        cmd: ImportCmd,
    },
    /// Check for and install STClient updates (GitHub Releases, signed)
    Update {
        #[command(subcommand)]
        cmd: UpdateCmd,
    },
    /// Maintainers: sign releases
    Release {
        #[command(subcommand)]
        cmd: ReleaseCmd,
    },
    /// Launch an instance (signed-in Microsoft account, or offline)
    Launch {
        name: String,
        #[arg(long)]
        offline: bool,
        #[arg(long, default_value = "Player")]
        username: String,
    },
}

#[derive(Subcommand)]
enum ImportCmd {
    /// List detected launchers and their instances (never modifies them)
    Scan,
    /// Import instance number N (from `import scan` order) or every instance found in --path
    Run {
        /// Folder of a launcher/instance (default: scan the usual locations)
        #[arg(long)]
        path: Option<std::path::PathBuf>,
        /// 1-based instance number as printed by `import scan` / with --path
        index: usize,
        name: String,
        /// Minecraft version, when it was not detected
        #[arg(long)]
        version: Option<String>,
        /// Also install the detected mod loader
        #[arg(long)]
        loader: bool,
        /// Only copy files; download Minecraft later (on first launch)
        #[arg(long)]
        skip_download: bool,
    },
    /// Import an exported STClient ZIP or a ZIP of a game folder
    Zip { file: std::path::PathBuf, name: String, #[arg(long)] version: Option<String> },
}

#[derive(Subcommand)]
enum UpdateCmd {
    Check,
    /// Download and verify the update; STClient offers it at the next start
    Download,
    /// Install a downloaded update now
    Apply,
}

#[derive(Subcommand)]
enum ReleaseCmd {
    /// Create a new signing key (prints the public key to put in release-pubkey.txt)
    Keygen { out: std::path::PathBuf },
    /// Write and sign stclient-manifest.json for files given as os:arch:path
    Prepare {
        #[arg(long)]
        key: std::path::PathBuf,
        #[arg(long, default_value = updater::DEFAULT_REPO)]
        repo: String,
        #[arg(long)]
        version: String,
        #[arg(long, default_value = "")]
        notes: String,
        #[arg(long, default_value = "dist")]
        out: std::path::PathBuf,
        files: Vec<String>,
    },
}

#[derive(Subcommand)]
enum AccountCmd {
    /// Sign in with Microsoft (opens your browser)
    Login {
        /// Use a code you type at microsoft.com/link instead (no browser on this machine)
        #[arg(long)]
        device: bool,
    },
    /// Add a local (offline) Minecraft profile
    AddLocal { name: String },
    List,
    Use { name: String },
    Remove { name: String },
}

#[derive(Subcommand)]
enum InstanceCmd {
    Create {
        name: String,
        version: String,
        #[arg(long, default_value_t = 4096)]
        ram: u32,
    },
    List,
    /// Install a mod loader into an instance
    Loader {
        name: String,
        #[arg(value_enum)]
        kind: LoaderKind,
        #[arg(long)]
        version: Option<String>,
    },
    Duplicate { src: String, dst: String },
    Rename { from: String, to: String },
    /// Export as a ZIP (settings + all game files) that STClient can import again
    Export { name: String, out: std::path::PathBuf },
    Delete { name: String },
}

#[derive(Subcommand)]
enum LibraryCmd {
    Search {
        query: Option<String>,
        /// Only official (staff-published) entries
        #[arg(long)]
        official: bool,
    },
    /// Create a new instance from a library entry
    Install { id: String, name: String },
    /// Publish one of your instances (creators and staff)
    Publish {
        instance: String,
        name: String,
        #[arg(long, default_value = "")]
        desc: String,
    },
}

#[derive(Subcommand)]
enum CommunityCmd {
    /// Create an STClient account (username + password; password read from stdin or STCLIENT_PASSWORD)
    Register { username: String },
    /// Sign in with an STClient username and password
    PasswordLogin { username: String },
    /// Sign in to the community with your Microsoft account
    Login,
    Logout,
    Whoami,
    /// online | offline | away | playing
    Status { status: String, activity: Option<String> },
    /// Ask to become an upload creator
    ApplyCreator { message: String },
    /// Search community uploads
    Search {
        query: Option<String>,
        /// mod | modpack | resourcepack | shader
        #[arg(long)]
        kind: Option<String>,
    },
    /// Publish a file (creators only)
    Publish {
        file: std::path::PathBuf,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "mod")]
        kind: String,
        #[arg(long, default_value = "")]
        desc: String,
        #[arg(long, default_value = "1.0.0")]
        version: String,
        #[arg(long = "mc")]
        mc_versions: Vec<String>,
        #[arg(long = "loader")]
        loaders: Vec<String>,
    },
    /// Download a community upload into an instance's mods folder (or --out)
    Get {
        id: String,
        #[arg(long)]
        instance: Option<String>,
        #[arg(long)]
        out: Option<std::path::PathBuf>,
    },
    Like { id: String },
    Comment { id: String, text: String },
    Rate { id: String, stars: u8 },
    Friends,
    FriendAdd { username: String },
    FriendAccept { username: String },
    FriendRemove { username: String },
    Block { username: String },
    Dm { username: String, text: String },
    Inbox,
    Notifications,
    /// Report a user or an upload
    Report {
        /// user | upload | comment
        target_type: String,
        target: String,
        reason: String,
    },
}

#[derive(Subcommand)]
enum ModsCmd {
    /// Search Modrinth and CurseForge (both unless --source is given)
    Search {
        query: String,
        #[arg(long, value_enum, default_value_t = Kind::Mod)]
        kind: Kind,
        #[arg(long, value_enum)]
        source: Option<Source>,
        /// Only show results compatible with this instance's version and loader
        #[arg(long)]
        instance: Option<String>,
    },
    /// Install by project id (from `mods search`), with required dependencies
    Install {
        instance: String,
        #[arg(value_enum)]
        source: Source,
        id: String,
        #[arg(long, value_enum, default_value_t = Kind::Mod)]
        kind: Kind,
    },
    /// List installed files
    List {
        instance: String,
        #[arg(long, value_enum, default_value_t = Kind::Mod)]
        kind: Kind,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let paths = Paths::new()?;
    let http = http_client()?;

    match cli.cmd {
        Cmd::Versions { snapshots } => {
            let m = manifest::fetch_manifest(&paths, &http).await?;
            println!("latest release: {}  snapshot: {}", m.latest.release, m.latest.snapshot);
            for v in m.versions.iter().filter(|v| snapshots || v.kind == "release").take(40) {
                println!("{:<16}{}", v.id, v.kind);
            }
        }
        Cmd::Install { version } => {
            install::install_version(&paths, &http, &version, false).await?;
            println!("installed {version}");
        }
        Cmd::Repair { version } => {
            install::install_version(&paths, &http, &version, true).await?;
            println!("verified {version}");
        }
        Cmd::Instance { cmd } => match cmd {
            InstanceCmd::Create { name, version, ram } => {
                Instance::create(&paths, &name, &version, ram)?;
                println!("created '{name}' ({version}, {ram} MB)");
            }
            InstanceCmd::List => {
                for i in Instance::list(&paths)? {
                    let l = i.loader.as_ref().map_or(String::new(), |l| format!("{} {}", l.kind, l.version));
                    println!("{:<24}{:<10}{:<22}{} MB", i.name, i.mc_version, l, i.max_ram_mb);
                }
            }
            InstanceCmd::Loader { name, kind, version } => {
                let mut inst = Instance::load(&paths, &name)?;
                let l = loader::install_loader(&paths, &http, kind, &inst.mc_version, version.as_deref(), inst.java_path.clone()).await?;
                println!("installed {} {} for {}", l.kind, l.version, inst.mc_version);
                inst.loader = Some(l);
                inst.save(&paths)?;
            }
            InstanceCmd::Duplicate { src, dst } => {
                Instance::duplicate(&paths, &src, &dst)?;
                println!("duplicated '{src}' -> '{dst}'");
            }
            InstanceCmd::Rename { from, to } => {
                Instance::rename(&paths, &from, &to)?;
                println!("renamed '{from}' -> '{to}'");
            }
            InstanceCmd::Export { name, out } => {
                let bytes = Instance::export_zip(&paths, &name, &out)?;
                println!("exported '{name}' ({} MB of files) to {}", bytes >> 20, out.display());
            }
            InstanceCmd::Delete { name } => {
                Instance::delete(&paths, &name)?;
                println!("deleted '{name}'");
            }
        },
        Cmd::Mods { cmd } => match cmd {
            ModsCmd::Search { query, kind, source, instance } => {
                let inst = instance.map(|n| Instance::load(&paths, &n)).transpose()?;
                let filter = mods::Filter {
                    query,
                    kind,
                    mc_version: inst.as_ref().map(|i| i.mc_version.clone()),
                    loader: inst.as_ref().and_then(|i| i.loader.as_ref().map(|l| l.kind.clone())),
                    category: None,
                };
                let key = mods::cf_key(&paths);
                let (results, warnings, _) = mods::search_all(&http, key.as_deref(), source, &filter, 0).await;
                for w in warnings { eprintln!("warning: {w}"); }
                for p in results {
                    println!("[{}] {} by {}  ({} downloads)", p.source.label(), p.title, p.author, mods::fmt_count(p.downloads));
                    println!("    id: {}   {}", p.id, p.url);
                    println!("    {}", p.description.chars().take(110).collect::<String>());
                }
            }
            ModsCmd::Install { instance, source, id, kind } => {
                let inst = Instance::load(&paths, &instance)?;
                let key = mods::cf_key(&paths);
                let files = mods::install(&paths, &http, key.as_deref(), source, &id, kind, &inst).await?;
                let names: Vec<String> = files.iter().map(|f| f.name.clone()).collect();
                Instance::record(&paths, &instance, files)?;
                println!("installed: {}", names.join(", "));
            }
            ModsCmd::List { instance, kind } => {
                let inst = Instance::load(&paths, &instance)?;
                for f in mods::list_installed(&paths, &inst, kind) { println!("{f}"); }
            }
        },
        Cmd::Library { cmd } => {
            let mut c = Community::new(&paths, http.clone());
            match cmd {
                LibraryCmd::Search { query, official } => {
                    let v = c.library_search(query.as_deref().unwrap_or(""), if official { Some(true) } else { None }, None).await?;
                    for e in v.as_array().into_iter().flatten() {
                        let badge = if e["official"] == true { " [OFFICIAL]" } else { "" };
                        println!("{}{} by {}  ({} {}, {} downloads)", e["name"].as_str().unwrap_or("?"), badge, e["creator_name"].as_str().unwrap_or("?"), e["mc_version"].as_str().unwrap_or("?"), e["loader"].as_str().unwrap_or("vanilla"), e["downloads"]);
                        println!("    id: {}", e["id"].as_str().unwrap_or("?"));
                    }
                }
                LibraryCmd::Install { id, name } => {
                    let key = mods::cf_key(&paths);
                    for w in library::install(&paths, &http, &mut c, key.as_deref(), &id, &name).await? { eprintln!("skipped: {w}"); }
                    println!("created instance '{name}'");
                }
                LibraryCmd::Publish { instance, name, desc } => {
                    let inst = Instance::load(&paths, &instance)?;
                    println!("published: {}", library::publish(&mut c, &inst, &name, &desc).await?);
                }
            }
        }
        Cmd::Community { cmd } => {
            let mut c = Community::new(&paths, http.clone());
            match cmd {
                CommunityCmd::Register { username } => {
                    let pw = read_password()?;
                    c.register(&username, &pw).await?;
                    println!("account created; signed in as {username}");
                }
                CommunityCmd::PasswordLogin { username } => {
                    let pw = read_password()?;
                    c.login_password(&username, &pw).await?;
                    println!("signed in as {username}");
                }
                CommunityCmd::Login => {
                    let acct = auth::active_account(&paths, &http).await?.context("sign in first: stclient account login")?;
                    c.sign_in_with_minecraft(&acct.access_token).await?;
                    let me = c.me().await?;
                    println!("signed in as {}", me["username"].as_str().unwrap_or("?"));
                }
                CommunityCmd::Logout => c.sign_out().await?,
                CommunityCmd::Whoami => {
                    let me = c.me().await?;
                    println!("{}", serde_json::to_string_pretty(&me)?);
                }
                CommunityCmd::Status { status, activity } => c.set_status(&status, activity.as_deref()).await?,
                CommunityCmd::ApplyCreator { message } => {
                    c.apply_creator(&message).await?;
                    println!("application sent");
                }
                CommunityCmd::Search { query, kind } => {
                    let v = c.search_uploads(query.as_deref().unwrap_or(""), kind.as_deref()).await?;
                    for u in v.as_array().into_iter().flatten() {
                        println!("{} v{} by {}  [{}]  {} downloads, {} likes", u["title"].as_str().unwrap_or("?"), u["version"].as_str().unwrap_or("?"), u["creator_name"].as_str().unwrap_or("?"), u["kind"].as_str().unwrap_or("?"), u["downloads"], u["likes"]);
                        println!("    id: {}", u["id"].as_str().unwrap_or("?"));
                    }
                }
                CommunityCmd::Publish { file, title, kind, desc, version, mc_versions, loaders } => {
                    let id = c.publish(&file, &kind, &title, &desc, &version, &mc_versions, &loaders).await?;
                    println!("published: {id}");
                }
                CommunityCmd::Get { id, instance, out } => {
                    let dir = match (instance, out) {
                        (Some(n), _) => Instance::load(&paths, &n)?.game_dir(&paths).join("mods"),
                        (None, Some(o)) => o,
                        (None, None) => std::env::current_dir()?,
                    };
                    let d = c.download(&id, |_| dir.clone()).await?;
                    println!("saved {}", d.path.display());
                }
                CommunityCmd::Like { id } => c.like(&id).await?,
                CommunityCmd::Comment { id, text } => c.comment(&id, &text).await?,
                CommunityCmd::Rate { id, stars } => c.rate(&id, stars).await?,
                CommunityCmd::Friends => {
                    let v = c.friends().await?;
                    for f in v.as_array().into_iter().flatten() {
                        let other = if f["req"]["username"].is_string() && f["requester"] != f["addressee"] { &f["req"] } else { &f["addr"] };
                        println!("{:<10}{} ({})", f["status"].as_str().unwrap_or(""), other["username"].as_str().unwrap_or("?"), other["status"].as_str().unwrap_or(""));
                    }
                }
                CommunityCmd::FriendAdd { username } => c.friend_request(&username).await?,
                CommunityCmd::FriendAccept { username } => c.friend_accept(&username).await?,
                CommunityCmd::FriendRemove { username } => c.friend_remove(&username).await?,
                CommunityCmd::Block { username } => c.block(&username).await?,
                CommunityCmd::Dm { username, text } => c.send_dm(&username, &text).await?,
                CommunityCmd::Inbox => {
                    for m in c.inbox().await?.as_array().into_iter().flatten() {
                        println!("{}: {}", m["sender"]["username"].as_str().unwrap_or("?"), m["body"].as_str().unwrap_or(""));
                    }
                }
                CommunityCmd::Notifications => println!("{}", serde_json::to_string_pretty(&c.notifications().await?)?),
                CommunityCmd::Report { target_type, target, reason } => {
                    c.report(&target_type, &target, &reason).await?;
                    println!("report sent");
                }
            }
        }
        Cmd::Java => {
            for j in java::detect(&paths) {
                println!("Java {:<4}{}", j.major, j.path.display());
            }
        }
        Cmd::Account { cmd } => match cmd {
            AccountCmd::Login { device } => {
                let name = auth::login(&paths, &http, device).await?;
                println!("signed in as {name}");
            }
            AccountCmd::AddLocal { name } => {
                auth::add_local(&paths, &name)?;
                println!("local profile '{name}' added and selected");
            }
            AccountCmd::List => {
                for (n, active) in auth::list(&paths) {
                    println!("{} {n}", if active { "*" } else { " " });
                }
            }
            AccountCmd::Use { name } => auth::set_active(&paths, &name)?,
            AccountCmd::Remove { name } => auth::remove(&paths, &name)?,
        },
        Cmd::Import { cmd } => match cmd {
            ImportCmd::Scan => {
                let p = paths.clone();
                let found = tokio::task::spawn_blocking(move || importer::scan(&p)).await?;
                let mut n = 0;
                for d in &found {
                    println!("{}{}  ({})", d.launcher, if d.known { "" } else { "  [detected]" }, d.root.display());
                    for c in &d.instances {
                        n += 1;
                        let v = c.mc_version.as_deref().unwrap_or("?");
                        let l = c.loader.as_deref().unwrap_or("vanilla");
                        let counts: Vec<String> = c.counts.iter().map(|(k, v)| format!("{v} {k}")).collect();
                        println!("  {n:>3}. {:<28} {v:<10} {l:<9} {}", c.name, counts.join(", "));
                        if let Some(pr) = &c.problem { println!("       ! {pr}"); }
                    }
                }
                if n == 0 { println!("no Minecraft instances found"); }
            }
            ImportCmd::Run { path, index, name, version, loader, skip_download } => {
                let p = paths.clone();
                let found = match path {
                    Some(dir) => vec![importer::inspect(&dir)?],
                    None => tokio::task::spawn_blocking(move || importer::scan(&p)).await?,
                };
                let (launcher, c) = found.iter().flat_map(|d| d.instances.iter().map(move |c| (d.launcher.clone(), c.clone())))
                    .nth(index.saturating_sub(1)).context("no instance with that number")?;
                let mc = version.or(c.mc_version.clone()).context("Minecraft version not detected; pass --version")?;
                let (p2, c2, n2, mc2, l2) = (paths.clone(), c.clone(), name.clone(), mc.clone(), launcher.clone());
                let mut inst = tokio::task::spawn_blocking(move || importer::import(&p2, &c2, &n2, &mc2, 4096, &l2)).await??;
                println!("imported '{}' from {launcher} ({})", inst.name, c.game_dir.display());
                if skip_download { return Ok(()); }
                install::install_version(&paths, &http, &mc, false).await?;
                if loader {
                    if let Some(kind) = c.loader.as_deref().and_then(LoaderKind::parse) {
                        let l = loader::install_loader(&paths, &http, kind, &mc, c.loader_version.as_deref(), None).await?;
                        println!("installed {} {}", l.kind, l.version);
                        inst.loader = Some(l);
                        inst.save(&paths)?;
                    }
                }
            }
            ImportCmd::Zip { file, name, version } => {
                let p = paths.clone();
                let inst = tokio::task::spawn_blocking(move || importer::import_zip(&p, &file, &name, version.as_deref())).await??;
                println!("imported '{}' (Minecraft {})", inst.name, inst.mc_version);
            }
        },
        Cmd::Update { cmd } => match cmd {
            UpdateCmd::Check => match updater::check(&paths, &http).await? {
                Some(a) => println!("update available: {} -> {} ({} MB)", updater::CURRENT, a.version, a.asset.size >> 20),
                None => println!("STClient {} is up to date", updater::CURRENT),
            },
            UpdateCmd::Download => match updater::check(&paths, &http).await? {
                Some(a) => { let s = updater::download(&paths, &http, &a).await?; println!("STClient {} downloaded and verified; STClient offers it at the next start", s.version); }
                None => println!("STClient {} is up to date", updater::CURRENT),
            },
            UpdateCmd::Apply => match updater::install_staged(&paths)? {
                Some(p) => println!("updated; installed at {}", p.display()),
                None => println!("no downloaded update"),
            },
        },
        Cmd::Release { cmd } => match cmd {
            ReleaseCmd::Keygen { out } => println!("public key: {}", updater::keygen(&out)?),
            ReleaseCmd::Prepare { key, repo, version, notes, out, files } => {
                let mut list = vec![];
                for f in files {
                    let mut it = f.splitn(3, ':');
                    let (os, arch, path) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""));
                    if os.is_empty() || arch.is_empty() || path.is_empty() { anyhow::bail!("files are os:arch:path, e.g. linux:x86_64:target/release/stclient-gui"); }
                    list.push((os.to_string(), arch.to_string(), std::path::PathBuf::from(path)));
                }
                updater::prepare_release(&key, &repo, &version, &notes, &list, &out)?;
                println!("wrote {} and its signature to {}; upload both plus the builds to release v{version}", updater::MANIFEST, out.display());
            }
        },
        Cmd::Launch { name, offline, username } => {
            let status = launch::run_instance(&paths, &http, &name, offline, &username).await.with_context(|| format!("could not launch '{name}'"))?;
            if !status.success() {
                eprintln!("game exited with {status}");
            }
        }
    }
    Ok(())
}
