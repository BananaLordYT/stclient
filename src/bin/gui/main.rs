//! STClient desktop GUI (egui). Build with: cargo build --release --features gui
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod art;
mod pages;
mod theme;
mod update_prompt;
mod widgets;
mod wizard;
#[cfg(test)]
mod tests;

use eframe::egui::{self, Color32, RichText};
use serde_json::{json, Value};
use std::{future::Future, sync::{mpsc, Arc}, time::{Duration, Instant}};
use stclient::{auth, community::Community, http_client, instance::Instance, manifest, paths::Paths, updater};
use theme::{NavPos, Palette, Settings};
use tokio::sync::Mutex;
use widgets::{Toast, ToastKind};

/// The only STClient account that can be Owner (enforced by the database, migration 7;
/// mirrored here so the launcher never shows owner tools to anyone else).
pub const OWNER_USERNAME: &str = "BananaLordCool";

pub const LOGO_256: &[u8] = include_bytes!("../../../assets/icon-256.png");
pub const LOGO_64: &[u8] = include_bytes!("../../../assets/icon-64.png");

pub const FORGOT_PASSWORD_URL: &str = "https://discord.gg/5QbVAT4gst";

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum Section { Home, Instances, Content, Library, Social, Admin, Settings }

type ApplyFn = Box<dyn FnOnce(&mut App) + Send>;

pub enum Msg {
    Log(String),
    /// A warning for the live log (failed background request etc.).
    Warn(String),
    Ok(String),
    Err(String),
    /// Error toast (short text) + the full technical detail for the live log.
    ErrDetail(String, String),
    Apply(ApplyFn),
    Image(String, Option<egui::ColorImage>),
    Many(Vec<Msg>),
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum Level { Info, Warn, Error }

/// One line of the live log (Ctrl+E). `at` = seconds since the launcher started.
#[derive(Clone)]
pub struct LogLine { pub at: f64, pub level: Level, pub text: String }

impl LogLine {
    pub fn when(&self) -> String {
        let t = self.at as u64;
        format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
    }
    pub fn tag(&self) -> &'static str { match self.level { Level::Info => "INFO", Level::Warn => "WARN", Level::Error => "ERROR" } }
}

/// The live log window (Ctrl+E).
#[derive(Default)]
pub struct LiveLog { pub open: bool, pub min_level: u8, pub search: String, pub paused: bool }

#[derive(Default, Clone)]
pub struct Counts { pub unread_messages: u64, pub pending_requests: u64, pub unread_notifications: u64 }

#[derive(Default)]
pub struct UpdateUi {
    pub checking: bool,
    pub available: Option<updater::Available>,
    pub staged: Option<updater::Staged>,
    pub error: Option<String>,
    pub dismissed: bool,
    pub last_check: Option<Instant>,
    /// a .deb update is being installed (password prompt / apt running)
    pub installing: bool,
}

/// A confirmation popup. Nothing happens until Confirm is pressed.
pub struct Confirm {
    pub title: String,
    pub body: String,
    pub confirm: String,
    pub danger: bool,
    /// Some(hint) = a reason must be entered before Confirm is enabled.
    pub reason_hint: Option<String>,
    pub reason: String,
    pub run: Option<Box<dyn FnOnce(&mut App, String)>>,
}

pub struct App {
    pub paths: Paths,
    pub http: reqwest::Client,
    pub rt: Arc<tokio::runtime::Runtime>,
    pub ctx: egui::Context,
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
    pub community: Arc<Mutex<Community>>,
    pub settings: Settings,
    pub p: Palette,
    pub art: art::Art,
    pub logo: Option<egui::TextureHandle>,
    /// Admin-chosen banners per Minecraft version (cached on disk, synced in the background).
    pub vbanners: Vec<stclient::banners::Entry>,
    pub bg: Option<egui::TextureHandle>,
    /// Current skin: texture, pixel size, slim arms.
    pub skin: Option<(egui::TextureHandle, [u32; 2], bool)>,
    pub images: widgets::Images,
    pub toasts: Vec<Toast>,
    pub log: Vec<LogLine>,
    pub live_log: LiveLog,
    pub section: Section,
    section_changed: f64,
    pub me: Option<Value>,
    /// Counts account changes, so a slow profile load can't undo a newer sign-in or sign-out.
    pub me_gen: u64,
    pub sys: Value,
    pub online: Option<bool>,
    pub counts: Counts,
    pub versions: Vec<String>,
    pub snapshots: Vec<String>,
    pub latest: (String, String),
    pub instances: Vec<Instance>,
    pub accounts: Vec<auth::AccountInfo>,
    pub playing: Option<String>,
    /// Set to stop the running game (the red Kill button).
    pub kill_game: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub update: UpdateUi,
    pub confirm: Option<Confirm>,
    pub report: Option<(String, String, String)>,
    pub report_reason: String,
    pub wizard: Option<wizard::Wizard>,
    pub home: pages::home::State,
    pub game: pages::game::State,
    /// Live connection (instant chat, notifications, friend changes).
    realtime: Option<tokio::task::AbortHandle>,
    pub live: bool,
    /// Discord Rich Presence worker and what was last sent to it.
    discord: Option<std::sync::mpsc::Sender<Option<stclient::discord::Activity>>>,
    discord_sent: Option<Option<stclient::discord::Activity>>,
    pub likes: pages::likes::State,
    pub inst: pages::instances::State,
    pub mig: pages::migrate::State,
    pub content: pages::content::State,
    pub lib: pages::library::State,
    pub social: pages::social::State,
    pub admin: pages::admin::State,
    pub set: pages::settings::State,
    session_started: Option<String>,
    last_counts: Instant,
    /// Last re-read of the STClient profile (role changes apply without a restart).
    last_me: Instant,
    last_beat: Instant,
    /// Last time the running game got a fresh sign-in for the STClient Social mod.
    pub last_handoff: Option<Instant>,
    last_online: Instant,
    healthy_marked: bool,
    started: Instant,
}

/// Turns transport errors into the message the user should see.
pub fn friendly(e: &anyhow::Error) -> String {
    for c in e.chain() {
        if let Some(r) = c.downcast_ref::<reqwest::Error>() {
            if r.is_connect() || r.is_timeout() { return "No internet connection.".into(); }
        }
    }
    format!("{e:#}")
}

pub fn s(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
pub fn arr(v: Value) -> Vec<Value> { v.as_array().cloned().unwrap_or_default() }
pub fn now_secs() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

/// "2026-11-26T12:00:00+00:00" -> unix seconds (UTC).
pub fn iso_to_epoch(t: &str) -> Option<u64> {
    let b = t.get(0..19)?;
    let n = |r: std::ops::Range<usize>| b.get(r)?.parse::<i64>().ok();
    let (y, m, d, hh, mm, ss) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
    Some((days * 86400 + hh * 3600 + mm * 60 + ss) as u64)
}

pub fn ago(t: &str) -> String {
    let Some(e) = iso_to_epoch(t) else { return String::new() };
    let d = now_secs().saturating_sub(e);
    match d { 0..=59 => "just now".into(), 60..=3599 => format!("{} min ago", d / 60), 3600..=86399 => format!("{} h ago", d / 3600), _ => format!("{} days ago", d / 86400) }
}

/// (label, online?, playing?) — online only if the heartbeat is recent.
pub fn presence(p: &Value) -> (String, bool, bool) {
    let st = p["status"].as_str().unwrap_or("offline");
    let fresh = p["last_seen"].as_str().and_then(iso_to_epoch).map_or(false, |t| now_secs().saturating_sub(t) < 360);
    match (st, fresh) {
        ("offline", _) | (_, false) => {
            let seen = p["last_seen"].as_str().map(ago).unwrap_or_default();
            (if seen.is_empty() { "Offline".into() } else { format!("Last seen {seen}") }, false, false)
        }
        ("playing", _) => (format!("Playing {}", p["activity"].as_str().unwrap_or("")), true, true),
        ("away", _) => ("Away".into(), true, false),
        _ => ("Online".into(), true, false),
    }
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, paths: Paths) -> Self { Self::build(&cc.egui_ctx, paths) }

    fn build(egui_ctx: &egui::Context, paths: Paths) -> Self {
        let mut settings = Settings::load(&paths);
        theme::apply(egui_ctx, &settings);
        let font_err = theme::apply_font(egui_ctx, &paths, &settings);
        let http = http_client().expect("http client");
        let (tx, rx) = mpsc::channel();
        let dark = egui_ctx.style().visuals.dark_mode;
        // Existing installs (an older gui.json with instances or accounts) are not sent through the wizard again.
        if !settings.setup_done && paths.root.join("gui.json").exists()
            && (!Instance::list(&paths).unwrap_or_default().is_empty() || !auth::accounts(&paths).is_empty()) {
            settings.setup_done = true;
            let _ = settings.save(&paths);
        }
        let wizard = if settings.setup_done { None } else { Some(wizard::Wizard::new()) };
        if settings.selected_instance.is_none() { settings.selected_instance = Instance::list(&paths).ok().and_then(|l| l.first().map(|i| i.name.clone())); }
        let mut app = Self {
            community: Arc::new(Mutex::new(Community::new(&paths, http.clone()))),
            p: theme::palette(&settings, dark),
            http,
            rt: Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime")),
            ctx: egui_ctx.clone(),
            tx, rx,
            settings,
            art: art::Art::default(),
            logo: widgets::decode_image(LOGO_64, 64).map(|i| egui_ctx.load_texture("logo", i, egui::TextureOptions::LINEAR)),
            vbanners: stclient::banners::cached(&paths),
            bg: pages::settings::load_bg(egui_ctx, &paths),
            skin: None,
            images: widgets::Images::default(),
            toasts: vec![],
            log: vec![],
            live_log: LiveLog::default(),
            section: Section::Home,
            section_changed: 0.0,
            me: None,
            me_gen: 0,
            sys: json!({}),
            online: None,
            counts: Counts::default(),
            versions: vec![], snapshots: vec![], latest: (String::new(), String::new()),
            instances: vec![], accounts: vec![],
            playing: None,
            kill_game: None,
            update: UpdateUi { staged: updater::staged(&paths), ..Default::default() },
            confirm: None, report: None, report_reason: String::new(),
            wizard,
            home: Default::default(), game: Default::default(), realtime: None, live: false, discord: None, discord_sent: None, likes: Default::default(), inst: Default::default(), mig: Default::default(), content: Default::default(), lib: Default::default(),
            social: Default::default(), admin: Default::default(), set: Default::default(),
            session_started: None,
            last_counts: Instant::now() - Duration::from_secs(60),
            last_me: Instant::now(),
            last_handoff: None,
            last_beat: Instant::now(),
            last_online: Instant::now() - Duration::from_secs(600),
            healthy_marked: false,
            started: Instant::now(),
            paths,
        };
        if let Some(e) = font_err { app.toast(ToastKind::Error, e); }
        app.refresh();
        pages::settings::load_skin(&mut app);
        app.sync_version_banners();
        app.load_versions();
        app.connect_community(false);
        app.check_online();
        app.load_system_settings();
        app.check_updates(false);
        app
    }

    // ================================================================ plumbing

    pub fn spawn<F: Future<Output = Msg> + Send + 'static>(&self, f: F) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        self.rt.spawn(async move {
            let _ = tx.send(f.await);
            ctx.request_repaint();
        });
    }

    /// Like [`App::spawn`], but the task can be stopped with the returned handle.
    pub fn spawn_abortable<F: Future<Output = Msg> + Send + 'static>(&self, f: F) -> tokio::task::AbortHandle {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        self.rt.spawn(async move {
            let _ = tx.send(f.await);
            ctx.request_repaint();
        }).abort_handle()
    }

    /// Runs `fut` in the background; on success `ok` is applied to the app on the UI thread,
    /// on failure an error toast says what failed.
    pub fn run<T, Fut, F>(&self, what: &str, fut: Fut, ok: F)
    where T: Send + 'static, Fut: Future<Output = anyhow::Result<T>> + Send + 'static, F: FnOnce(&mut App, T) + Send + 'static {
        let what = what.to_string();
        self.spawn(async move {
            match fut.await {
                Ok(v) => Msg::Apply(Box::new(move |a| ok(a, v))),
                // "~" = background refresh: failures are logged, not shown as errors
                Err(e) if what == "~" => Msg::Warn(format!("background request failed: {e:#}")),
                Err(e) => {
                    let short = if what.is_empty() { friendly(&e) } else { format!("{what}: {}", friendly(&e)) };
                    let detail = if what.is_empty() { format!("{e:#}") } else { format!("{what}: {e:#}") };
                    Msg::ErrDetail(short, detail)
                }
            }
        });
    }

    /// Like `run`, with the community client.
    pub fn cm<T, G, Fut, F>(&self, what: &str, g: G, ok: F)
    where T: Send + 'static, G: FnOnce(Arc<Mutex<Community>>) -> Fut, Fut: Future<Output = anyhow::Result<T>> + Send + 'static, F: FnOnce(&mut App, T) + Send + 'static {
        self.run(what, g(self.community.clone()), ok);
    }

    /// Community action with a success toast.
    pub fn act<G, Fut>(&self, done: &str, g: G)
    where G: FnOnce(Arc<Mutex<Community>>) -> Fut, Fut: Future<Output = anyhow::Result<()>> + Send + 'static {
        let done = done.to_string();
        self.cm("", g, move |a, ()| { a.toast(ToastKind::Success, done); a.admin.dirty = true; a.social.dirty = true; });
    }

    pub fn toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        let text = text.into();
        self.log_at(if kind == ToastKind::Error { Level::Error } else { Level::Info }, text.clone());
        self.toast_quiet(kind, text);
    }
    fn toast_quiet(&mut self, kind: ToastKind, text: String) {
        let born = self.ctx.input(|i| i.time);
        self.toasts.push(Toast { text, kind, born });
    }
    pub fn log(&mut self, t: impl Into<String>) { self.log_at(Level::Info, t); }
    /// Adds a line to the live log (Ctrl+E) and prints it to the terminal.
    pub fn log_at(&mut self, level: Level, t: impl Into<String>) {
        let line = LogLine { at: self.started.elapsed().as_secs_f64(), level, text: t.into() };
        eprintln!("[{} {}] {}", line.when(), line.tag(), line.text);
        self.log.push(line);
        if self.log.len() > 3000 { self.log.drain(..500); }
    }

    fn handle(&mut self, m: Msg) {
        match m {
            Msg::Log(t) => self.log(t),
            Msg::Warn(t) => self.log_at(Level::Warn, t),
            Msg::Ok(t) => self.toast(ToastKind::Success, t),
            Msg::Err(t) => self.toast(ToastKind::Error, t),
            Msg::ErrDetail(short, detail) => { self.log_at(Level::Error, detail); self.toast_quiet(ToastKind::Error, short); }
            Msg::Apply(f) => f(self),
            Msg::Image(k, img) => self.images.put(&self.ctx, k, img),
            Msg::Many(v) => for m in v { self.handle(m) },
        }
    }

    pub fn ask(&mut self, title: impl Into<String>, body: impl Into<String>, confirm: impl Into<String>, danger: bool, reason_hint: Option<&str>, run: impl FnOnce(&mut App, String) + 'static) {
        self.confirm = Some(Confirm {
            title: title.into(), body: body.into(), confirm: confirm.into(), danger,
            reason_hint: reason_hint.map(String::from), reason: String::new(), run: Some(Box::new(run)),
        });
    }

    pub fn go(&mut self, s: Section) {
        if self.section != s {
            self.log(format!("opened {s:?}"));
            self.section = s;
            self.section_changed = self.ctx.input(|i| i.time);
        }
    }

    /// Fetches an image once (by key) and caches the texture.
    pub fn image<Fut>(&mut self, key: &str, fetch: impl FnOnce() -> Fut) -> Option<egui::TextureHandle>
    where Fut: Future<Output = anyhow::Result<Vec<u8>>> + Send + 'static {
        let (tex, start) = self.images.get(key);
        if start {
            let k = key.to_string();
            let f = fetch();
            self.spawn(async move {
                let img = match f.await { Ok(b) => tokio::task::spawn_blocking(move || widgets::decode_image(&b, 512)).await.ok().flatten(), Err(_) => None };
                Msg::Image(k, img)
            });
        }
        tex
    }

    pub fn url_image(&mut self, url: &str) -> Option<egui::TextureHandle> {
        let h = self.http.clone();
        let u = url.to_string();
        self.image(url, move || async move { Ok(h.get(&u).send().await?.error_for_status()?.bytes().await?.to_vec()) })
    }

    pub fn profile_image(&mut self, profile_id: &str, which: &str, file_id: Option<&str>) -> Option<egui::TextureHandle> {
        file_id?;
        let key = format!("profile:{profile_id}:{which}:{}", file_id.unwrap_or(""));
        let (c, id, w) = (self.community.clone(), profile_id.to_string(), which.to_string());
        self.image(&key, move || async move { c.lock().await.profile_image(&id, &w).await })
    }

    pub fn sync_version_banners(&self) {
        let p = self.paths.clone();
        self.cm("~", move |c| async move { stclient::banners::sync(&mut *c.lock().await, &p).await }, |a, l| a.vbanners = l);
    }

    /// The downloaded image of a version banner entry.
    pub fn vbanner_image(&mut self, e: &stclient::banners::Entry) -> Option<egui::TextureHandle> {
        let fid = e.file_id.as_deref()?;
        let path = stclient::banners::image_path(&self.paths, fid);
        if !path.exists() { return None; }
        self.image(&format!("vbanner:{fid}"), move || async move { Ok(tokio::fs::read(path).await?) })
    }

    /// Banner for a Minecraft version: the admin-chosen one for its release line, else a generated landscape.
    pub fn banner_for(&mut self, mc: &str, loader: Option<&str>) -> egui::TextureHandle {
        let e = stclient::banners::pick(&self.vbanners, mc).cloned();
        e.and_then(|e| self.vbanner_image(&e)).unwrap_or_else(|| self.art.banner(&self.ctx, mc, loader))
    }

    pub fn library_banner(&mut self, entry: &Value) -> Option<egui::TextureHandle> {
        let bid = entry["banner_id"].as_str()?;
        let key = format!("libbanner:{bid}");
        let (c, id) = (self.community.clone(), s(entry, "id"));
        self.image(&key, move || async move { c.lock().await.library_image(&id).await })
    }

    // ================================================================ state

    pub fn refresh(&mut self) {
        self.instances = Instance::list(&self.paths).unwrap_or_default();
        self.accounts = auth::accounts(&self.paths);
        let sel_ok = self.settings.selected_instance.as_ref().map_or(false, |n| self.instances.iter().any(|i| &i.name == n));
        if !sel_ok {
            self.settings.selected_instance = self.instances.first().map(|i| i.name.clone());
            self.save_settings();
        }
    }

    pub fn save_settings(&mut self) {
        if let Err(e) = self.settings.save(&self.paths) { self.log(format!("could not save settings: {e:#}")); }
    }

    pub fn selected(&self) -> Option<&Instance> {
        let n = self.settings.selected_instance.as_ref()?;
        self.instances.iter().find(|i| &i.name == n)
    }

    pub fn is_signed_in(&self) -> bool { self.me.is_some() }
    pub fn perms(&self) -> Value { self.me.as_ref().map(|m| m["role"]["permissions"].clone()).unwrap_or(Value::Null) }
    pub fn perm(&self, p: &str) -> bool {
        let v = self.perms();
        let t = |k: &str| v[k].as_bool() == Some(true);
        let owner = t("owner") && self.my_name().eq_ignore_ascii_case(OWNER_USERNAME);
        owner || (p != "owner" && (t(p) || t("admin")))
    }
    pub fn is_owner(&self) -> bool { self.perm("owner") }
    pub fn is_admin(&self) -> bool { self.perm("admin") }
    pub fn is_staff(&self) -> bool { self.is_admin() || self.perm("manage_reports") }
    pub fn is_creator(&self) -> bool { self.is_admin() || self.me.as_ref().map_or(false, |m| m["is_creator"] == true) }
    pub fn my_name(&self) -> String { self.me.as_ref().map(|m| s(m, "username")).unwrap_or_default() }
    pub fn my_id(&self) -> String { self.me.as_ref().map(|m| s(m, "id")).unwrap_or_default() }

    /// Name shown for the player: active Minecraft account, else the offline name.
    pub fn player_name(&self) -> String {
        self.accounts.iter().find(|a| a.active).map(|a| a.username.clone()).unwrap_or_else(|| self.settings.offline_name.clone())
    }

    fn load_versions(&self) {
        let (p, h) = (self.paths.clone(), self.http.clone());
        self.run("version list", async move { manifest::fetch_manifest(&p, &h).await }, |a, m| {
            a.latest = (m.latest.release.clone(), m.latest.snapshot.clone());
            a.versions = m.versions.iter().filter(|v| v.kind == "release").map(|v| v.id.clone()).collect();
            a.snapshots = m.versions.iter().filter(|v| v.kind == "snapshot").map(|v| v.id.clone()).take(30).collect();
        });
    }

    pub fn check_online(&mut self) {
        self.last_online = Instant::now();
        self.cm("", |c| async move { Ok(c.lock().await.online().await) }, |a, on| a.online = Some(on));
    }

    pub fn load_system_settings(&self) {
        self.cm("~", |c| async move { c.lock().await.system_settings().await }, |a, v| a.sys = v);
    }

    /// Loads the STClient profile if a session exists; `force` re-signs-in with the Microsoft account.
    pub fn connect_community(&mut self, force_microsoft: bool) {
        let (p, h) = (self.paths.clone(), self.http.clone());
        let gen = self.me_gen;
        self.cm("", move |c| async move {
            let mut g = c.lock().await;
            if force_microsoft {
                let _ = g.sign_out().await;
                match auth::active_account(&p, &h).await? {
                    Some(a) if a.user_type == "msa" && a.access_token != "0" => g.sign_in_with_minecraft(&a.access_token).await?,
                    _ => anyhow::bail!("select a Microsoft account first"),
                }
            }
            if !g.signed_in() { return Ok(None); }
            let st = g.device_check().await;
            if let Ok(st) = &st { if st["banned"] == true { let _ = g.sign_out().await; anyhow::bail!("this account or device is banned"); } }
            Ok(Some(g.me().await?))
        }, move |a, me: Option<Value>| {
            // the account changed while this was loading (signed in or out meanwhile): keep that
            if a.me_gen == gen { a.set_me(me); }
        });
    }

    /// The Social mod goes into games only when it is switched on and an STClient account is signed in.
    pub fn social_mod_on(&self) -> bool { self.settings.social_mod && self.me.is_some() }

    pub fn set_me(&mut self, me: Option<Value>) {
        if let Some(m) = &me { self.log(format!("STClient account: {}", s(m, "username"))); }
        let signed = me.is_some();
        self.me = me;
        self.me_gen += 1;
        self.session_started = Some(chrono_now_iso());
        self.admin.dirty = true;
        self.social.dirty = true;
        self.lib.loaded = false;
        self.content.account_changed();
        if signed { self.send_presence(); self.poll_counts(); } else { self.counts = Counts::default(); }
        // signed in while a game runs: give its STClient Social mod the session now, not at the next 5-minute refresh
        if signed && self.playing.is_some() { self.hand_off_session(); }
        if !signed && matches!(self.section, Section::Social | Section::Admin) { self.go(Section::Home); }
    }

    pub fn sign_out(&mut self) {
        self.cm("sign out", |c| async move {
            let mut g = c.lock().await;
            let _ = g.set_status("offline", None).await;
            g.sign_out().await
        }, |a, ()| {
            if let Some(n) = a.playing.clone() { stclient::community::remove_game_session(&Instance::dir(&a.paths, &n).join("game")); }
            a.set_me(None);
            a.toast(ToastKind::Info, "Signed out of STClient");
        });
    }

    pub fn send_presence(&self) {
        if self.me.is_none() { return; }
        let (st, act) = if self.playing.is_some() { ("playing", self.playing.clone()) } else { ("online", None) };
        let server = if self.playing.is_some() { self.game.output.as_ref().and_then(|o| o.lock().ok().and_then(|o| o.server.clone())) } else { None };
        let game = self.playing.as_ref().and_then(|n| self.instances.iter().find(|i| &i.name == n))
            .map(|i| format!("{}{}", i.mc_version, i.loader.as_ref().map(|l| format!(" {}", pages::cap(&l.kind))).unwrap_or_default()));
        self.spawn({
            let c = self.community.clone();
            async move {
                let mut g = c.lock().await;
                let _ = g.set_status(st, act.as_deref()).await;
                let _ = g.set_game_presence(server.as_deref(), game.as_deref()).await;
                Msg::Many(vec![])
            }
        });
    }

    /// Keeps the running game's STClient Social mod signed in: writes a short-lived token into the
    /// game folder (rewritten every 5 minutes, removed when the game exits or on sign-out).
    pub fn hand_off_session(&mut self) {
        self.last_handoff = Some(Instant::now());
        let Some(name) = self.playing.clone() else { return };
        let dir = Instance::dir(&self.paths, &name).join("game");
        let c = self.community.clone();
        self.spawn(async move {
            let res = c.lock().await.game_session(25 * 60).await;
            match res {
                Ok((tok, exp, uid)) => { if let Err(e) = stclient::community::write_game_session(&dir, &tok, exp, &uid) { eprintln!("game sign-in: {e:#}"); } }
                Err(_) => stclient::community::remove_game_session(&dir),
            }
            Msg::Many(vec![])
        });
    }

    /// Re-reads the signed-in profile quietly, so a new role (e.g. Owner/Admin) shows up without a restart.
    pub fn refresh_me(&mut self) {
        self.last_me = Instant::now();
        self.cm("~", |c| async move { c.lock().await.me().await }, |a, v: Value| {
            if a.me.is_none() || v["id"] != a.me.as_ref().unwrap()["id"] { return; } // signed out or switched meanwhile
            if v["role"] != a.me.as_ref().unwrap()["role"] || v["is_creator"] != a.me.as_ref().unwrap()["is_creator"] {
                a.admin.dirty = true;
                a.lib.loaded = false;
            }
            a.me = Some(v);
        });
    }

    /// Opens the live connection; each database change is applied on the UI thread.
    fn start_realtime(&mut self) {
        let (tx, ctx, tx2, ctx2, c) = (self.tx.clone(), self.ctx.clone(), self.tx.clone(), self.ctx.clone(), self.community.clone());
        let h = self.rt.spawn(async move {
            stclient::realtime::run(c, move |ch| {
                let _ = tx.send(Msg::Apply(Box::new(move |a: &mut App| a.on_live_change(ch))));
                ctx.request_repaint();
            }, move |up| {
                let _ = tx2.send(Msg::Apply(Box::new(move |a: &mut App| {
                    if a.live != up { a.log(if up { "live connection up (instant chat)" } else { "live connection lost; reconnecting" }); }
                    a.live = up;
                })));
                ctx2.request_repaint();
            }).await;
        }).abort_handle();
        self.realtime = Some(h);
    }

    /// What Discord shows: the instance, the server and (optionally) my STClient name.
    pub fn discord_activity(&self) -> Option<stclient::discord::Activity> {
        if !self.settings.discord_rpc { return None; }
        let me = self.me.as_ref().map(|m| s(m, "username")).filter(|n| !n.is_empty() && self.settings.discord_show_name);
        let large_text = match &me { Some(n) => format!("Add me on STClient: {n}"), None => format!("STClient v{}", updater::CURRENT) };
        match &self.playing {
            Some(name) => {
                let inst = self.instances.iter().find(|i| &i.name == name);
                let game = inst.map(|i| format!("Minecraft {}{}", i.mc_version, i.loader.as_ref().map(|l| format!(" · {}", pages::cap(&l.kind))).unwrap_or_default())).unwrap_or_default();
                let server = self.game.output.as_ref().and_then(|o| o.lock().ok().and_then(|o| o.server.clone())).filter(|_| self.settings.discord_show_server);
                Some(stclient::discord::Activity {
                    details: format!("Playing {name}"),
                    state: match server { Some(sv) if game.is_empty() => format!("On {sv}"), Some(sv) => format!("On {sv} · {game}"), None => game.clone() },
                    start: self.game.started_at,
                    large_text,
                    small_text: if game.is_empty() { None } else { Some(game) },
                })
            }
            None => Some(stclient::discord::Activity {
                details: "In the launcher".into(),
                state: me.map(|n| format!("STClient: {n}")).unwrap_or_default(),
                start: None, large_text, small_text: None,
            }),
        }
    }

    fn update_discord(&mut self) {
        let want = self.discord_activity();
        if self.discord_sent.as_ref() == Some(&want) { return; }
        if self.discord.is_none() {
            if want.is_none() { return; }
            let Some(id) = stclient::discord::app_id(&self.paths) else { return };
            self.discord = Some(stclient::discord::spawn(id));
        }
        if let Some(tx) = &self.discord { let _ = tx.send(want.clone()); }
        self.discord_sent = Some(want);
    }

    fn on_live_change(&mut self, ch: stclient::realtime::Change) {
        use pages::social::Tab;
        let in_social = self.section == Section::Social;
        match ch.table.as_str() {
            "messages" => {
                let conv = ch.record["conversation_id"].as_str().or(ch.old["conversation_id"].as_str()).map(String::from);
                if conv.is_some() && conv == self.social.open_conv && self.social.editing.is_none() { pages::social::load_msgs(self); }
                if in_social && self.social.tab == Tab::Chats {
                    self.cm("~", |c| async move { c.lock().await.conversations().await }, |a, v| a.social.convs = arr(v));
                }
                self.poll_counts();
            }
            "game_presence" => {
                let uid = ch.record["user_id"].as_str().unwrap_or("").to_string();
                if !uid.is_empty() { self.social.games.insert(uid, ch.record.clone()); }
            }
            "friendships" => { if in_social && self.social.tab == Tab::Friends { self.social.dirty = true; } self.poll_counts(); }
            "notifications" => { if in_social && self.social.tab == Tab::Notifications { self.social.dirty = true; } self.poll_counts(); }
            "conversation_members" => { if in_social && self.social.tab == Tab::Chats { self.social.dirty = true; } }
            _ => {}
        }
    }

    pub fn poll_counts(&mut self) {
        self.last_counts = Instant::now();
        self.cm("~", |c| async move { c.lock().await.social_counts().await }, |a, v: Value| {
            if v["banned"] == true {
                a.toast(ToastKind::Error, "Your account was banned.");
                a.sign_out();
                return;
            }
            if let (Some(k), Some(started)) = (v["kicked_at"].as_str(), a.session_started.as_deref()) {
                if iso_to_epoch(k).unwrap_or(0) > iso_to_epoch(started).unwrap_or(u64::MAX) {
                    a.toast(ToastKind::Error, "You were signed out by an administrator.");
                    a.sign_out();
                    return;
                }
            }
            let n = |k: &str| v[k].as_u64().unwrap_or(0);
            let before = a.counts.clone();
            a.counts = Counts { unread_messages: n("unread_messages"), pending_requests: n("pending_requests"), unread_notifications: n("unread_notifications") };
            if a.counts.unread_messages > before.unread_messages && a.section != Section::Social {
                a.toast(ToastKind::Info, "New message");
            }
            if a.counts.pending_requests > before.pending_requests { a.toast(ToastKind::Info, "New friend request"); }
        });
    }

    pub fn check_updates(&mut self, manual: bool) {
        if self.update.checking { return; }
        if cfg!(test) { return; } // every test app would use up one of GitHub's 60 requests an hour
        if updater::flatpak() {
            if manual { self.toast(ToastKind::Info, "STClient from Flathub is updated by your software manager"); }
            return;
        }
        self.update.checking = true;
        self.update.error = None;
        self.update.last_check = Some(Instant::now());
        let (p, h) = (self.paths.clone(), self.http.clone());
        self.spawn(async move {
            let res = async {
                match updater::check(&p, &h).await? {
                    // installed from the .deb: the new version comes as a new package, not downloaded here
                    // .deb: download the new .deb (installed with a password prompt); other system installs only show it
                    Some(av) if updater::system_package() && !(updater::deb_install() && av.asset.os == "linux-deb") => anyhow::Ok(Some((av, None))),
                    Some(av) => { let st = updater::download(&p, &h, &av).await?; anyhow::Ok(Some((av, Some(st)))) }
                    None => Ok(None),
                }
            }.await;
            Msg::Apply(Box::new(move |a: &mut App| {
                a.update.checking = false;
                match res {
                    Ok(Some((av, Some(st)))) => {
                        a.toast(ToastKind::Success, format!("STClient {} is ready to install", av.version));
                        a.update.available = Some(av);
                        a.update.staged = Some(st);
                        a.update.dismissed = false;
                    }
                    Ok(Some((av, None))) => {
                        a.toast(ToastKind::Info, format!("STClient {} is out: download the new .deb", av.version));
                        a.update.available = Some(av);
                        a.update.dismissed = false;
                    }
                    Ok(None) => if manual { a.toast(ToastKind::Info, format!("STClient {} is up to date", updater::CURRENT)); },
                    Err(e) => {
                        let m = friendly(&e);
                        if manual { a.toast(ToastKind::Error, format!("Update check failed: {m}")); }
                        a.update.error = Some(m);
                    }
                }
            }))
        });
    }

    /// "Restart now": install the verified update, start the new build, close this one.
    pub fn restart_to_update(&mut self) {
        if updater::deb_install() {
            if self.update.installing { return; }
            self.update.installing = true;
            let p = self.paths.clone();
            self.spawn(async move {
                let res = updater::install_staged_deb(&p).await;
                Msg::Apply(Box::new(move |a: &mut App| {
                    a.update.installing = false;
                    match res {
                        Ok(()) => match updater::restart_into(std::path::Path::new("/usr/bin/stclient")) {
                            Ok(()) => a.ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                            Err(e) => a.toast(ToastKind::Error, format!("Updated. Start STClient again: {e:#}")),
                        },
                        Err(e) => a.toast(ToastKind::Error, format!("Update not installed: {e:#}")),
                    }
                }))
            });
            return;
        }
        match updater::install_staged(&self.paths) {
            Ok(Some(exe)) => match updater::restart_into(&exe) {
                Ok(()) => self.ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Err(e) => self.toast(ToastKind::Error, format!("{e:#}")),
            },
            Ok(None) => self.toast(ToastKind::Info, "No update is ready"),
            Err(e) => { self.update.staged = None; self.toast(ToastKind::Error, format!("{e:#}")); }
        }
    }

    // ================================================================ periodic work

    fn periodic(&mut self) {
        if !self.healthy_marked && self.started.elapsed() > Duration::from_secs(5) {
            self.healthy_marked = true;
            updater::mark_healthy(&self.paths);
        }
        if self.me.is_some() && self.realtime.is_none() { self.start_realtime(); }
        self.update_discord();
        if self.playing.is_some() {
            let now = self.game.output.as_ref().and_then(|o| o.lock().ok().and_then(|o| o.server.clone()));
            if now != self.game.sent_server { self.game.sent_server = now; self.send_presence(); }
            self.ctx.request_repaint_after(Duration::from_secs(2));
        } else if self.game.sent_server.is_some() { self.game.sent_server = None; }
        if self.me.is_none() && self.realtime.is_some() { if let Some(h) = self.realtime.take() { h.abort(); } self.live = false; }
        if self.me.is_some() {
            if self.last_counts.elapsed() >= Duration::from_secs(if self.section == Section::Social { 6 } else { 20 }) { self.poll_counts(); }
            if self.last_me.elapsed() >= Duration::from_secs(60) { self.refresh_me(); }
            if self.last_beat.elapsed() >= Duration::from_secs(120) { self.last_beat = Instant::now(); self.send_presence(); }
            if self.playing.is_some() && self.last_handoff.map_or(true, |t| t.elapsed() >= Duration::from_secs(300)) { self.hand_off_session(); }
            self.ctx.request_repaint_after(Duration::from_secs(5));
        }
        if self.online == Some(false) && self.last_online.elapsed() > Duration::from_secs(30) { self.check_online(); }
        if self.update.last_check.map_or(false, |t| t.elapsed() > Duration::from_secs(6 * 3600)) { self.check_updates(false); }
    }

    // ================================================================ chrome

    fn title_bar(&mut self, ctx: &egui::Context) {
        let p = self.p;
        egui::TopBottomPanel::top("titlebar").exact_height(38.0)
            .frame(egui::Frame::none().fill(p.chrome).inner_margin(egui::Margin { left: 12.0, right: 4.0, top: 0.0, bottom: 0.0 }))
            .show(ctx, |ui| {
                let bar = ui.max_rect();
                // whole bar is a drag handle; widgets on top take precedence
                let drag = ui.interact(bar, egui::Id::new("titlebar-drag"), egui::Sense::click_and_drag());
                if drag.drag_started_by(egui::PointerButton::Primary) { ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag); }
                let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                if drag.double_clicked() { ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized)); }
                ui.horizontal_centered(|ui| {
                    if let Some(t) = &self.logo {
                        ui.add(egui::Image::new(t).fit_to_exact_size(egui::vec2(22.0, 22.0)));
                    }
                    ui.add_space(4.0);
                    art::pixel_heading(ui, "STCLIENT", 2.0, p.text);
                    ui.add_space(8.0);
                    ui.label(RichText::new(format!("v{}", updater::CURRENT)).small().color(p.weak));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if widgets::window_button(ui, &p, widgets::WinButton::Close).on_hover_text("Close").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        let mk = if maximized { widgets::WinButton::Restore } else { widgets::WinButton::Maximize };
                        if widgets::window_button(ui, &p, mk).on_hover_text(if maximized { "Restore" } else { "Maximize" }).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                        }
                        if widgets::window_button(ui, &p, widgets::WinButton::Minimize).on_hover_text("Minimize").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                        ui.add_space(10.0);
                        if self.update.staged.is_some() {
                            if ui.add(egui::Button::new(RichText::new("⬆ Restart to update").color(Color32::WHITE)).fill(p.primary)).clicked() {
                                self.restart_to_update();
                            }
                            ui.add_space(8.0);
                        }
                        if self.wizard.is_none() { self.account_chip(ui); }
                    });
                });
            });
    }

    fn account_chip(&mut self, ui: &mut egui::Ui) {
        let p = self.p;
        let name = if self.me.is_some() { self.my_name() } else { self.player_name() };
        let (pid, avatar_id) = self.me.as_ref().map(|m| (s(m, "id"), m["avatar_id"].as_str().map(String::from))).unwrap_or_default();
        let tex = if self.me.is_some() { self.profile_image(&pid, "avatar", avatar_id.as_deref()) } else { None };
        let r = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(&name).strong().color(p.text));
            widgets::avatar(ui, tex.as_ref(), &name, 24.0, self.me.as_ref().map(|_| p.ok))
        }).inner;
        if r.on_hover_text(if self.me.is_some() { "Your STClient profile" } else { "Accounts" }).clicked() {
            if self.me.is_some() { self.social.tab = pages::social::Tab::Settings; self.social.viewing = None; self.social.dirty = true; self.go(Section::Social); }
            else { self.set.tab = pages::settings::Tab::Accounts; self.go(Section::Settings); }
        }
    }

    fn nav_items(&self) -> Vec<(Section, &'static str, &'static str, u64)> {
        let mut v = vec![
            (Section::Home, "🏠", "Home", 0),
            (Section::Instances, "📦", "Instances", 0),
            (Section::Content, "🔌", "Content", 0),
            (Section::Library, "📚", "Library", 0),
        ];
        if self.me.is_some() { v.push((Section::Social, "💬", "Social", self.counts.unread_messages + self.counts.pending_requests)); }
        if self.is_staff() { v.push((Section::Admin, "🛡", "Admin", 0)); }
        v.push((Section::Settings, "⚙", "Settings", 0));
        v
    }

    fn navigation(&mut self, ctx: &egui::Context) {
        let p = self.p;
        let anim = self.settings.animations;
        let items = self.nav_items();
        let mut pick = None;
        let frame = egui::Frame::none().fill(p.panel).inner_margin(egui::Margin::symmetric(10.0, 10.0)).stroke(egui::Stroke::new(1.0f32, p.border));
        match self.settings.nav {
            NavPos::Left | NavPos::Right => {
                let side = if self.settings.nav == NavPos::Left { egui::panel::Side::Left } else { egui::panel::Side::Right };
                egui::SidePanel::new(side, "nav").exact_width(200.0).resizable(false).frame(frame).show(ctx, |ui| {
                    ui.add_space(6.0);
                    for (sec, icon, label, n) in &items {
                        if widgets::nav_item(ui, &p, self.section == *sec, icon, label, *n, true, anim).clicked() { pick = Some(*sec); }
                        ui.add_space(2.0);
                    }
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                        self.play_mini(ui);
                    });
                });
            }
            NavPos::Top | NavPos::Bottom => {
                let panel = if self.settings.nav == NavPos::Top { egui::TopBottomPanel::top("nav") } else { egui::TopBottomPanel::bottom("nav") };
                panel.exact_height(52.0).frame(frame).show(ctx, |ui| {
                    ui.horizontal_centered(|ui| {
                        for (sec, icon, label, n) in &items {
                            if widgets::nav_item(ui, &p, self.section == *sec, icon, label, *n, false, anim).clicked() { pick = Some(*sec); }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.play_mini(ui));
                    });
                });
            }
        }
        if let Some(s) = pick { self.go(s); }
    }

    /// Small Play control always visible in the navigation.
    fn play_mini(&mut self, ui: &mut egui::Ui) {
        let p = self.p;
        if let Some(running) = self.playing.clone() {
            if widgets::filled(ui, "■ Kill", p.danger, true).on_hover_text(format!("Stop {running}")).clicked() { pages::instances::confirm_kill(self); }
            return;
        }
        let Some(inst) = self.selected().cloned() else { return };
        let r = widgets::filled(ui, "▶ Play", p.primary, true);
        let r = r.on_hover_text(format!("{} · {}", inst.name, inst.mc_version));
        if r.clicked() { pages::instances::launch(self, inst.name.clone()); }
    }

    /// Tabs for the current section: at the top of the content area, or at the BOTTOM when the
    /// main navigation is at the top (so the two rows of tabs are not stacked).
    pub fn section_tabs<T: PartialEq + Copy>(&mut self, ui: &mut egui::Ui, id: &str, current: T, items: &[(T, String)]) -> Option<T> {
        let p = self.p;
        let bottom = self.settings.nav == NavPos::Top;
        let frame = egui::Frame::none().inner_margin(egui::Margin { left: 2.0, right: 2.0, top: if bottom { 8.0 } else { 0.0 }, bottom: if bottom { 0.0 } else { 6.0 } });
        let panel = if bottom { egui::TopBottomPanel::bottom(egui::Id::new(("tabs", id))) } else { egui::TopBottomPanel::top(egui::Id::new(("tabs", id))) };
        panel.frame(frame).show_separator_line(false).show_inside(ui, |ui| widgets::tabs(ui, &p, id, current, items)).inner
    }

    fn resize_edges(&mut self, ctx: &egui::Context) {
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false));
        if maximized { return; }
        let rect = ctx.screen_rect();
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
        let m = 5.0;
        let (l, r, t, b) = (pos.x - rect.left() < m, rect.right() - pos.x < m, pos.y - rect.top() < m, rect.bottom() - pos.y < m);
        use egui::{CursorIcon as C, ResizeDirection as D};
        let dir = match (l, r, t, b) {
            (true, _, true, _) => Some((D::NorthWest, C::ResizeNorthWest)),
            (_, true, true, _) => Some((D::NorthEast, C::ResizeNorthEast)),
            (true, _, _, true) => Some((D::SouthWest, C::ResizeSouthWest)),
            (_, true, _, true) => Some((D::SouthEast, C::ResizeSouthEast)),
            (true, ..) => Some((D::West, C::ResizeWest)),
            (_, true, ..) => Some((D::East, C::ResizeEast)),
            (_, _, true, _) => Some((D::North, C::ResizeNorth)),
            (_, _, _, true) => Some((D::South, C::ResizeSouth)),
            _ => None,
        };
        if let Some((d, c)) = dir {
            ctx.set_cursor_icon(c);
            if ctx.input(|i| i.pointer.primary_pressed()) { ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(d)); }
        }
    }

    fn content(&mut self, ctx: &egui::Context) {
        let p = self.p;
        let now = ctx.input(|i| i.time);
        let fill = if self.bg.is_some() { Color32::TRANSPARENT } else { p.bg };
        egui::CentralPanel::default().frame(egui::Frame::none().fill(fill).inner_margin(egui::Margin::symmetric(22.0, 16.0))).show(ctx, |ui| {
            if let Some(t) = &self.bg {
                // custom background image under a panel tinted with the theme background
                let r = ui.max_rect().expand2(egui::vec2(22.0, 16.0));
                art::paint_cover(ui.painter(), r, t, 0.0, Color32::WHITE);
                ui.painter().rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(p.bg.r(), p.bg.g(), p.bg.b(), self.settings.panel_alpha.max(60)));
            }
            if self.settings.animations {
                let t = ((now - self.section_changed) / 0.22).clamp(0.0, 1.0) as f32;
                let e = 1.0 - (1.0 - t).powi(3);
                if t < 1.0 { ui.set_opacity(e); ctx.request_repaint(); }
                ui.add_space((1.0 - e) * 14.0);
            }
            match self.section {
                Section::Home => pages::home::show(self, ui),
                Section::Instances => pages::instances::show(self, ui),
                Section::Content => pages::content::show(self, ui),
                Section::Library => pages::library::show(self, ui),
                Section::Social => pages::social::show(self, ui),
                Section::Admin => pages::admin::show(self, ui),
                Section::Settings => pages::settings::show(self, ui),
            }
        });
    }

    // ================================================================ overlays

    fn overlays(&mut self, ctx: &egui::Context) {
        let p = self.p;
        // running tasks (downloads, installs, imports, uploads)
        let tasks = stclient::progress::snapshot();
        if !tasks.is_empty() {
            egui::Area::new(egui::Id::new("tasks")).anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(16.0, -16.0)).order(egui::Order::Foreground).show(ctx, |ui| {
                widgets::card(&p).shadow(ctx.style().visuals.popup_shadow).show(ui, |ui| {
                    ui.set_width(320.0);
                    for t in tasks.iter().take(4) {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&t.label).small().strong());
                            if let Some(f) = t.fraction() {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.label(RichText::new(format!("{:.0}%", f * 100.0)).small().color(p.weak)); });
                            }
                        });
                        widgets::progress(ui, &p, t.fraction(), 6.0);
                        ui.add_space(4.0);
                    }
                    if tasks.len() > 4 { ui.label(RichText::new(format!("+{} more", tasks.len() - 4)).small().color(p.weak)); }
                });
            });
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        // confirmation dialog (modal)
        if self.confirm.is_some() {
            let screen = ctx.screen_rect();
            egui::Area::new(egui::Id::new("modal-dim")).order(egui::Order::Middle).fixed_pos(screen.min).show(ctx, |ui| {
                let (r, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(110));
            });
            let (mut ok, mut cancel) = (false, false);
            let c = self.confirm.as_mut().unwrap();
            egui::Window::new(c.title.clone()).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .order(egui::Order::Foreground).show(ctx, |ui| {
                    ui.set_max_width(ui.available_width().min(420.0));
                    ui.label(&c.body);
                    if let Some(h) = &c.reason_hint {
                        ui.add_space(6.0);
                        ui.add(egui::TextEdit::multiline(&mut c.reason).hint_text(h.as_str()).desired_rows(3).desired_width(f32::INFINITY));
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let need = c.reason_hint.is_some() && c.reason.trim().is_empty();
                        let fill = if c.danger { p.danger } else { p.primary };
                        if widgets::filled(ui, c.confirm.clone(), fill, !need).clicked() { ok = true; }
                        if ui.button("Cancel").clicked() { cancel = true; }
                    });
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) { cancel = true; }
                });
            if ok {
                let mut c = self.confirm.take().unwrap();
                let reason = c.reason.trim().to_string();
                if let Some(run) = c.run.take() { run(self, reason); }
            } else if cancel { self.confirm = None; }
        }

        // report dialog
        if let Some((ty, id, label)) = self.report.clone() {
            let (mut send, mut cancel) = (false, false);
            egui::Window::new(format!("Report {label}")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0)).show(ctx, |ui| {
                ui.label("Tell the moderators what is wrong. Reports are private.");
                ui.add(egui::TextEdit::multiline(&mut self.report_reason).hint_text("reason (at least 3 characters)").desired_rows(3));
                ui.horizontal(|ui| {
                    if widgets::filled(ui, "Send report", p.danger, self.report_reason.trim().len() >= 3).clicked() { send = true; }
                    if ui.button("Cancel").clicked() { cancel = true; }
                });
            });
            if send {
                let reason = std::mem::take(&mut self.report_reason);
                self.act("Report sent. Thank you!", move |c| async move { c.lock().await.report(&ty, &id, reason.trim()).await });
            }
            if send || cancel { self.report = None; }
        }

        widgets::draw_toasts(ctx, &p, &mut self.toasts, self.settings.animations);
    }
}

fn chrono_now_iso() -> String {
    // seconds precision is enough to compare with server kick timestamps
    let t = now_secs() as i64;
    let (days, rem) = (t.div_euclid(86400), t.rem_euclid(86400));
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}+00:00", rem / 3600, rem % 3600 / 60, rem % 60)
}

impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.me.is_none() { return; }
        let c = self.community.clone();
        let _ = self.rt.block_on(tokio::time::timeout(Duration::from_secs(3), async move {
            let _ = c.lock().await.set_status("offline", None).await;
        }));
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] { self.p.bg.to_normalized_gamma_f32() }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) { self.frame(ctx); }
}

impl App {
    /// One UI frame (separate from eframe so it can be exercised headless in tests).
    fn frame(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.rx.try_recv() { self.handle(m); }
        self.p = theme::palette(&self.settings, ctx.style().visuals.dark_mode);
        self.periodic();
        if self.section == Section::Admin && !self.is_staff() { self.go(Section::Home); }
        if self.section == Section::Social && self.me.is_none() { self.go(Section::Home); }

        self.title_bar(ctx);
        if pages::terms::needed(self) {
            pages::terms::show(self, ctx);
        } else if self.wizard.is_some() {
            wizard::show(self, ctx);
        } else {
            self.navigation(ctx);
            self.content(ctx);
        }
        self.overlays(ctx);
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::E)) { self.live_log.open = !self.live_log.open; }
        self.live_log_window(ctx);
        pages::game::crash_window(self, ctx);
        pages::likes::login_popup(self, ctx);
        self.resize_edges(ctx);
    }

    /// Ctrl+E: everything that happens in the launcher, errors with full detail.
    fn live_log_window(&mut self, ctx: &egui::Context) {
        if !self.live_log.open { return; }
        let p = self.p;
        let mut open = true;
        // never bigger than the space next to the navigation bar (windows are kept inside it)
        let area = ctx.available_rect();
        let size = egui::vec2((area.width() - 40.0).min(760.0), (area.height() - 80.0).min(420.0));
        egui::Window::new("Live log").open(&mut open).default_size(size).max_width(area.width() - 40.0).max_height(area.height() - 48.0)
            .default_pos(area.center() - size / 2.0).constrain_to(area).resizable(true).collapsible(false).show(ctx, |ui| {
            let errors = self.log.iter().filter(|l| l.level == Level::Error).count();
            let warns = self.log.iter().filter(|l| l.level == Level::Warn).count();
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.live_log.min_level, 0, "All");
                ui.selectable_value(&mut self.live_log.min_level, 1, format!("Warnings + errors ({})", warns + errors));
                ui.selectable_value(&mut self.live_log.min_level, 2, format!("Errors ({errors})"));
                ui.add(egui::TextEdit::singleline(&mut self.live_log.search).hint_text("🔍 filter").desired_width(160.0));
                ui.checkbox(&mut self.live_log.paused, "Pause scrolling");
                if ui.button("📋 Copy").on_hover_text("Copy the shown lines").clicked() {
                    let text: Vec<String> = self.shown_log().map(|l| format!("[{} {}] {}", l.when(), l.tag(), l.text)).collect();
                    ui.ctx().copy_text(text.join("\n"));
                }
                if ui.button("Clear").clicked() { self.log.clear(); }
            });
            ui.label(RichText::new("Ctrl+E opens and closes this window. Times are since the launcher started.").small().color(p.weak));
            ui.separator();
            let lines: Vec<LogLine> = self.shown_log().cloned().collect();
            egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(!self.live_log.paused).show(ui, |ui| {
                if lines.is_empty() { ui.label(RichText::new("Nothing logged yet.").color(p.weak)); }
                for l in &lines {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label(RichText::new(l.when()).monospace().small().color(p.weak));
                        let col = match l.level { Level::Info => p.weak, Level::Warn => p.warn, Level::Error => p.danger };
                        ui.label(RichText::new(format!("{:<5}", l.tag())).monospace().small().strong().color(col));
                        ui.add(egui::Label::new(RichText::new(&l.text).monospace().small().color(if l.level == Level::Error { p.danger } else { p.text })).wrap().selectable(true));
                    });
                }
            });
        });
        if !open { self.live_log.open = false; }
    }

    fn shown_log(&self) -> impl Iterator<Item = &LogLine> {
        let min = self.live_log.min_level;
        let q = self.live_log.search.to_lowercase();
        self.log.iter().filter(move |l| (l.level as u8) >= min && (q.is_empty() || l.text.to_lowercase().contains(&q)))
    }
}

fn main() -> eframe::Result<()> {
    let paths = Paths::new().expect("no data directory");
    // An update that keeps failing to start is rolled back before any window opens.
    if let Some(exe) = updater::on_startup(&paths) {
        if updater::restart_into(&exe).is_ok() { return Ok(()); }
    }
    std::thread::spawn(updater::sync_windows_uninstall_entry);
    // the STClient logo for the window/taskbar icon
    let icon = image::load_from_memory(LOGO_256).ok().map(|i| {
        let i = i.to_rgba8();
        Arc::new(egui::IconData { width: i.width(), height: i.height(), rgba: i.into_raw() })
    });
    // a newer version is out: ask before the launcher opens
    if let Some(exe) = update_prompt::run(&paths, icon.clone()) {
        if updater::restart_into(&exe).is_ok() { return Ok(()); }
    }
    let mut vb = egui::ViewportBuilder::default()
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([860.0, 560.0])
        .with_decorations(false) // custom STClient title bar
        .with_resizable(true)
        .with_title("STClient")
        // the window must carry the Flatpak app ID there, or the desktop shows no icon
        .with_app_id(std::env::var("FLATPAK_ID").unwrap_or_else(|_| "stclient".into()));
    if let Some(i) = icon { vb = vb.with_icon(i); }
    let opts = eframe::NativeOptions { viewport: vb, ..Default::default() };
    // The system file dialogs (rfd over the XDG portal) talk D-Bus through tokio and are opened from this
    // UI thread: give it a runtime context for the whole run, or every "Choose file…" panics.
    let dialog_rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().thread_name("stclient-dialogs").build().expect("tokio runtime for file dialogs");
    let _dialogs = dialog_rt.enter();
    eframe::run_native("STClient", opts, Box::new(move |cc| Ok(Box::new(App::new(cc, paths)))))
}
