//! STClient desktop GUI (egui). Build with: cargo build --release --features gui
use eframe::egui::{self, Color32, RichText};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{future::Future, path::PathBuf, sync::{mpsc, Arc}, time::{Duration, Instant}};
use stclient::{
    auth,
    community::Community,
    http_client,
    instance::Instance,
    launch, library,
    loader::{self, LoaderKind},
    manifest,
    mods::{self, Kind, Project, Source},
    paths::Paths,
    skin,
};
use tokio::sync::Mutex;

const PERMS: [&str; 6] = ["manage_users", "manage_creators", "manage_reports", "manage_uploads", "manage_roles", "ban"];

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Settings {
    accent: [u8; 3],
    dark: bool,
    compact: bool,
    offline_name: String,
    panel_alpha: u8,
}
impl Default for Settings {
    fn default() -> Self {
        Self { accent: [92, 184, 92], dark: true, compact: false, offline_name: "Player".into(), panel_alpha: 175 }
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Tab { Home, Play, Installations, Library, Mods, Social, Admin, Settings, Profile }
#[derive(PartialEq, Clone, Copy)]
enum SocialTab { Friends, Messages, Notifications, Discussions }
#[derive(PartialEq, Clone, Copy)]
enum ModsTab { Browse, Community }
#[derive(PartialEq, Clone, Copy)]
enum AdminTab { Members, Applications, Reports, Log, Roles }
#[derive(Clone, Copy)]
enum Slot { Library, Uploads, Members, Detail, Roles, Apps, Reports, Logs, Friends, Blocks, Convs, Msgs, Notifs, Discs, Replies }

enum Msg {
    Log(String),
    Done(String),    // log + reload local lists + refresh admin data
    MsLogin(String), // log + reconnect to the community
    Reload,          // reload Library / community uploads
    Versions(Vec<String>, String, String), // releases, latest release, latest snapshot
    Exited(String),
    SkinBytes(Option<Vec<u8>>, bool), // current skin png, slim?
    SkinReload,
    OpenConv(String),
    PollNow,
    Results { projects: Vec<Project>, warnings: Vec<String>, append: bool },
    Me(Option<Value>),
    Data(Slot, Value),
    Many(Vec<Msg>),
}

fn arr(v: Value) -> Vec<Value> { v.as_array().cloned().unwrap_or_default() }
fn s(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }
fn hex_color(h: &str) -> Color32 {
    let h = h.trim_start_matches('#');
    if h.len() == 6 {
        if let Ok(n) = u32::from_str_radix(h, 16) { return Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8); }
    }
    Color32::GRAY
}
fn words(t: &str) -> Vec<String> { t.split(|c: char| c == ',' || c.is_whitespace()).filter(|x| !x.is_empty()).map(String::from).collect() }
fn fail(slot: Slot, e: anyhow::Error) -> Msg { Msg::Many(vec![Msg::Log(format!("{e:#}")), Msg::Data(slot, json!([]))]) }

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
/// "2026-11-26T12:00:00+00:00" -> unix seconds (UTC).
fn iso_to_epoch(t: &str) -> Option<u64> {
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
/// Online only if the status says so AND the heartbeat is recent (< 6 min).
fn presence(p: &Value) -> (String, Color32) {
    let st = p["status"].as_str().unwrap_or("offline");
    let fresh = p["last_seen"].as_str().and_then(iso_to_epoch).map_or(false, |t| now_secs().saturating_sub(t) < 360);
    match (st, fresh) {
        ("offline", _) | (_, false) => ("Offline".into(), Color32::GRAY),
        ("playing", _) => (format!("Playing {}", p["activity"].as_str().unwrap_or("")), Color32::from_rgb(110, 200, 110)),
        ("away", _) => ("Away".into(), Color32::from_rgb(230, 180, 60)),
        _ => ("Online".into(), Color32::from_rgb(110, 200, 110)),
    }
}
fn skin_uv(d: [u32; 2], x: f32, y: f32, w: f32, h: f32, flip: bool) -> egui::Rect {
    let (u0, u1) = (x / d[0] as f32, (x + w) / d[0] as f32);
    let (v0, v1) = (y / d[1] as f32, (y + h) / d[1] as f32);
    egui::Rect::from_min_max(egui::pos2(if flip { u1 } else { u0 }, v0), egui::pos2(if flip { u0 } else { u1 }, v1))
}
/// Front view of a skin (head, body, arms, legs, hat layer).
fn draw_skin(ui: &mut egui::Ui, tex: &egui::TextureHandle, d: [u32; 2], slim: bool, scale: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0 * scale, 32.0 * scale), egui::Sense::hover());
    let painter = ui.painter().clone();
    let part = |dx: f32, dy: f32, w: f32, h: f32, ux: f32, uy: f32, flip: bool| {
        let r = egui::Rect::from_min_size(rect.min + egui::vec2(dx, dy) * scale, egui::vec2(w, h) * scale);
        painter.image(tex.id(), r, skin_uv(d, ux, uy, w, h, flip), Color32::WHITE);
    };
    let legacy = d[1] < 64;
    let aw = if slim { 3.0 } else { 4.0 };
    part(4.0, 0.0, 8.0, 8.0, 8.0, 8.0, false); // head
    part(4.0, 8.0, 8.0, 12.0, 20.0, 20.0, false); // body
    part(4.0 - aw, 8.0, aw, 12.0, 44.0, 20.0, false); // right arm
    if legacy { part(12.0, 8.0, aw, 12.0, 44.0, 20.0, true); } else { part(12.0, 8.0, aw, 12.0, 36.0, 52.0, false); }
    part(4.0, 20.0, 4.0, 12.0, 4.0, 20.0, false); // right leg
    if legacy { part(8.0, 20.0, 4.0, 12.0, 4.0, 20.0, true); } else { part(8.0, 20.0, 4.0, 12.0, 20.0, 52.0, false); }
    part(4.0, 0.0, 8.0, 8.0, 40.0, 8.0, false); // hat layer
}
fn draw_head(ui: &mut egui::Ui, tex: &egui::TextureHandle, d: [u32; 2], size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    ui.painter().image(tex.id(), rect, skin_uv(d, 8.0, 8.0, 8.0, 8.0, false), Color32::WHITE);
    ui.painter().image(tex.id(), rect, skin_uv(d, 40.0, 8.0, 8.0, 8.0, false), Color32::WHITE);
}

fn fmt_size(b: u64) -> String {
    if b >= 1 << 20 { format!("{:.1} MB", b as f64 / 1_048_576.0) } else { format!("{} KB", b / 1024) }
}
fn fmt_playtime(secs: u64) -> String {
    if secs < 3600 { format!("{} min", secs / 60) } else { format!("{:.1} hrs", secs as f64 / 3600.0) }
}
fn icon_color(name: &str) -> Color32 {
    let h = name.bytes().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    Color32::from_rgb(60 + (h % 140) as u8, 60 + ((h >> 8) % 140) as u8, 60 + ((h >> 16) % 140) as u8)
}
fn nav_item(ui: &mut egui::Ui, selected: bool, icon: &str, label: &str) -> bool {
    let t = RichText::new(format!("{icon}  {label}")).size(16.0);
    let t = if selected { t.strong().color(Color32::WHITE) } else { t.color(Color32::from_gray(190)) };
    ui.add_sized([ui.available_width(), 34.0], egui::SelectableLabel::new(selected, t)).clicked()
}
fn top_tab(ui: &mut egui::Ui, selected: bool, label: &str) -> bool {
    let t = RichText::new(label).size(18.0);
    let t = if selected { t.strong().color(Color32::WHITE) } else { t.color(Color32::from_gray(150)) };
    ui.add(egui::Label::new(t).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

struct ModCard {
    index: usize,
    title: String,
    version: String,
    playtime_secs: u64,
    size: u64,
    enabled: bool,
    kind: String,
}

/// Loads <data dir>/background.(png|jpg|jpeg) as a texture, downscaled to at most 1920px.
fn load_bg(ctx: &egui::Context, paths: &Paths) -> Option<egui::TextureHandle> {
    let path = ["png", "jpg", "jpeg"].iter().map(|e| paths.root.join(format!("background.{e}"))).find(|p| p.exists())?;
    let mut img = image::open(path).ok()?;
    if img.width() > 1920 || img.height() > 1920 { img = img.resize(1920, 1920, image::imageops::FilterType::Triangle); }
    let rgba = img.to_rgba8();
    let ci = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
    Some(ctx.load_texture("background", ci, egui::TextureOptions::LINEAR))
}

fn unique_instance_name(paths: &Paths, title: &str) -> String {
    let mut base: String = title.chars().map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') { c } else { '_' }).collect();
    base = base.trim().chars().take(40).collect();
    if base.len() < 1 { base = "Library instance".into(); }
    let mut name = base.clone();
    let mut n = 2;
    while Instance::dir(paths, &name).exists() { name = format!("{base} ({n})"); n += 1; }
    name
}

struct App {
    paths: Paths,
    http: reqwest::Client,
    rt: Arc<tokio::runtime::Runtime>,
    ctx: egui::Context,
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
    community: Arc<Mutex<Community>>,
    me: Option<Value>,
    bg: Option<egui::TextureHandle>,
    latest: (String, String),
    playing: bool,
    play_instance: Option<String>,
    play_search: String,
    cards: Vec<ModCard>,
    cards_for: Option<String>,
    cards_dirty: bool,
    display_name_input: String,
    social_tab: SocialTab,
    friends: Vec<Value>,
    blocks: Vec<Value>,
    add_friend: String,
    convs: Vec<Value>,
    sel_conv: Option<String>,
    conv_msgs: Vec<Value>,
    msg_input: String,
    dm_user: String,
    group_name: String,
    group_pick: Vec<String>,
    notifs: Vec<Value>,
    discs: Vec<Value>,
    sel_disc: Option<Value>,
    disc_replies: Vec<Value>,
    disc_title: String,
    disc_body: String,
    disc_reply: String,
    social_dirty: bool,
    last_poll: Instant,
    last_notif: Instant,
    last_beat: Instant,
    skin_tex: Option<egui::TextureHandle>,
    skin_dims: [u32; 2],
    skin_slim: bool,
    skin_bytes: Option<Vec<u8>>,
    skin_loaded: bool,
    settings: Settings,
    tab: Tab,
    mods_tab: ModsTab,
    admin_tab: AdminTab,
    log: Vec<String>,
    report: Option<(String, String, String)>, // (type, id, label)
    report_reason: String,
    // instances
    versions: Vec<String>,
    instances: Vec<Instance>,
    new_name: String,
    new_version: String,
    new_ram: u32,
    loader_kind: LoaderKind,
    // accounts
    accounts: Vec<(String, bool)>,
    // mods: browse (Modrinth + CurseForge)
    query: String,
    source: Option<Source>,
    kind: Kind,
    target: Option<String>,
    results: Vec<Project>,
    offset: u32,
    searching: bool,
    // mods: community uploads
    cu_query: String,
    cu_kind: Option<&'static str>,
    cu_results: Vec<Value>,
    cu_loaded: bool,
    cu_loading: bool,
    up_kind: Kind,
    up_title: String,
    up_desc: String,
    up_version: String,
    up_mc: String,
    up_loaders: String,
    up_file: Option<PathBuf>,
    apply_msg: String,
    // library
    lib_query: String,
    lib_filter: Option<bool>,
    lib_results: Vec<Value>,
    lib_loaded: bool,
    lib_loading: bool,
    pub_instance: Option<String>,
    pub_name: String,
    pub_desc: String,
    // admin
    admin_dirty: bool,
    ad_query: String,
    ad_members: Vec<Value>,
    ad_selected: Option<String>,
    ad_detail: Option<Value>,
    ad_roles: Vec<Value>,
    ad_apps: Vec<Value>,
    ad_reports: Vec<Value>,
    ad_logs: Vec<Value>,
    ad_reason: String,
    ad_days: String,
    ad_role_pick: Option<String>,
    new_role_name: String,
    new_role_color: String,
    new_role_perms: [bool; 6],
    // settings inputs
    cf_key_input: String,
    ms_id_input: String,
}

fn apply_style(ctx: &egui::Context, st: &Settings) {
    let mut v = if st.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let a = Color32::from_rgb(st.accent[0], st.accent[1], st.accent[2]);
    v.selection.bg_fill = a;
    v.hyperlink_color = a;
    v.widgets.active.bg_fill = a;
    v.widgets.hovered.bg_stroke.color = a;
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.rounding = egui::Rounding::same(8.0);
    }
    v.window_rounding = egui::Rounding::same(12.0);
    ctx.set_visuals(v);
    ctx.style_mut(|sty| {
        sty.spacing.item_spacing = if st.compact { egui::vec2(4.0, 2.0) } else { egui::vec2(8.0, 6.0) };
        sty.spacing.button_padding = if st.compact { egui::vec2(4.0, 1.0) } else { egui::vec2(8.0, 4.0) };
    });
}

/// Drop any Minecraft-style .ttf at <data dir>/fonts/minecraft.ttf to use it everywhere.
fn load_font(ctx: &egui::Context, paths: &Paths) {
    let Ok(bytes) = std::fs::read(paths.root.join("fonts").join("minecraft.ttf")) else { return };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("minecraft".into(), egui::FontData::from_owned(bytes));
    for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.entry(fam).or_default().insert(0, "minecraft".into());
    }
    ctx.set_fonts(fonts);
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let paths = Paths::new().expect("no data directory");
        let settings: Settings = std::fs::read(paths.root.join("gui.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        load_font(&cc.egui_ctx, &paths);
        apply_style(&cc.egui_ctx, &settings);
        let cfg: Value = std::fs::read(paths.root.join("config.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let http = http_client().expect("http client");
        let (tx, rx) = mpsc::channel();
        let mut app = Self {
            community: Arc::new(Mutex::new(Community::new(&paths, http.clone()))),
            http,
            rt: Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime")),
            ctx: cc.egui_ctx.clone(),
            tx,
            rx,
            me: None,
            bg: load_bg(&cc.egui_ctx, &paths),
            latest: (String::new(), String::new()),
            playing: false,
            play_instance: None,
            play_search: String::new(),
            cards: vec![],
            cards_for: None,
            cards_dirty: true,
            display_name_input: String::new(),
            social_tab: SocialTab::Friends,
            friends: vec![],
            blocks: vec![],
            add_friend: String::new(),
            convs: vec![],
            sel_conv: None,
            conv_msgs: vec![],
            msg_input: String::new(),
            dm_user: String::new(),
            group_name: String::new(),
            group_pick: vec![],
            notifs: vec![],
            discs: vec![],
            sel_disc: None,
            disc_replies: vec![],
            disc_title: String::new(),
            disc_body: String::new(),
            disc_reply: String::new(),
            social_dirty: true,
            last_poll: Instant::now(),
            last_notif: Instant::now(),
            last_beat: Instant::now(),
            skin_tex: None,
            skin_dims: [64, 64],
            skin_slim: false,
            skin_bytes: None,
            skin_loaded: false,
            settings,
            tab: Tab::Home,
            mods_tab: ModsTab::Browse,
            admin_tab: AdminTab::Members,
            log: vec!["Welcome to STClient.".into()],
            report: None,
            report_reason: String::new(),
            versions: vec![],
            instances: vec![],
            new_name: String::new(),
            new_version: String::new(),
            new_ram: 4096,
            loader_kind: LoaderKind::Fabric,
            accounts: vec![],
            query: String::new(),
            source: None,
            kind: Kind::Mod,
            target: None,
            results: vec![],
            offset: 0,
            searching: false,
            cu_query: String::new(),
            cu_kind: None,
            cu_results: vec![],
            cu_loaded: false,
            cu_loading: false,
            up_kind: Kind::Mod,
            up_title: String::new(),
            up_desc: String::new(),
            up_version: "1.0.0".into(),
            up_mc: String::new(),
            up_loaders: String::new(),
            up_file: None,
            apply_msg: String::new(),
            lib_query: String::new(),
            lib_filter: None,
            lib_results: vec![],
            lib_loaded: false,
            lib_loading: false,
            pub_instance: None,
            pub_name: String::new(),
            pub_desc: String::new(),
            admin_dirty: true,
            ad_query: String::new(),
            ad_members: vec![],
            ad_selected: None,
            ad_detail: None,
            ad_roles: vec![],
            ad_apps: vec![],
            ad_reports: vec![],
            ad_logs: vec![],
            ad_reason: String::new(),
            ad_days: String::new(),
            ad_role_pick: None,
            new_role_name: String::new(),
            new_role_color: "#55aaff".into(),
            new_role_perms: [false; 6],
            cf_key_input: cfg["curseforge_api_key"].as_str().unwrap_or("").into(),
            ms_id_input: cfg["ms_client_id"].as_str().unwrap_or("").into(),
            paths,
        };
        app.refresh();
        let (p, h) = (app.paths.clone(), app.http.clone());
        app.spawn(async move {
            match manifest::fetch_manifest(&p, &h).await {
                Ok(m) => {
                    let (rel, snap) = (m.latest.release.clone(), m.latest.snapshot.clone());
                    Msg::Versions(m.versions.into_iter().filter(|v| v.kind == "release").map(|v| v.id).collect(), rel, snap)
                }
                Err(e) => Msg::Log(format!("could not load version list: {e:#}")),
            }
        });
        app.connect_community(false);
        app
    }

    // ---------- plumbing ----------

    fn spawn<F: Future<Output = Msg> + Send + 'static>(&self, f: F) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        self.rt.spawn(async move {
            let _ = tx.send(f.await);
            ctx.request_repaint();
        });
    }

    fn comm<F, Fut>(&self, f: F)
    where
        F: FnOnce(Arc<Mutex<Community>>) -> Fut + Send + 'static,
        Fut: Future<Output = Msg> + Send + 'static,
    {
        self.spawn(f(self.community.clone()));
    }

    /// Run a community query and put the JSON result into `slot`.
    fn fetch<F, Fut>(&self, slot: Slot, f: F)
    where
        F: FnOnce(Arc<Mutex<Community>>) -> Fut + Send + 'static,
        Fut: Future<Output = anyhow::Result<Value>> + Send + 'static,
    {
        self.comm(move |c| async move {
            match f(c).await {
                Ok(v) => Msg::Data(slot, v),
                Err(e) => fail(slot, e),
            }
        });
    }

    /// Run a community action; success text goes to the log and admin data refreshes.
    fn act<F, Fut>(&self, ok: &str, f: F)
    where
        F: FnOnce(Arc<Mutex<Community>>) -> Fut + Send + 'static,
        Fut: Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        let ok = ok.to_string();
        self.comm(move |c| async move {
            match f(c).await {
                Ok(()) => Msg::Done(ok),
                Err(e) => Msg::Log(format!("failed: {e:#}")),
            }
        });
    }

    fn handle(&mut self, m: Msg) {
        match m {
            Msg::Log(t) => self.log(t),
            Msg::Done(t) => {
                self.log(t);
                self.refresh();
                self.admin_dirty = true;
            }
            Msg::MsLogin(t) => {
                self.log(t);
                self.refresh();
                self.connect_community(true);
            }
            Msg::Reload => {
                self.lib_loaded = false;
                self.cu_loaded = false;
            }
            Msg::Versions(v, rel, snap) => {
                if self.new_version.is_empty() { self.new_version = v.first().cloned().unwrap_or_default(); }
                self.versions = v;
                self.latest = (rel, snap);
            }
            Msg::Exited(t) => {
                self.log(t);
                self.playing = false;
                self.refresh();
                self.send_presence();
            }
            Msg::Results { projects, warnings, append } => {
                self.searching = false;
                for w in warnings { self.log(w); }
                if append { self.results.extend(projects); } else { self.results = projects; }
            }
            Msg::Me(me) => {
                if let Some(m) = &me { self.log(format!("community: signed in as {}", s(m, "username"))); }
                let online = me.is_some();
                self.me = me;
                self.admin_dirty = true;
                self.social_dirty = true;
                if online { self.send_presence(); }
            }
            Msg::SkinBytes(bytes, slim) => {
                self.skin_slim = slim;
                match bytes { Some(b) => self.set_skin(&b), None => self.skin_tex = None }
            }
            Msg::SkinReload => self.skin_loaded = false,
            Msg::OpenConv(id) => {
                self.tab = Tab::Social;
                self.social_tab = SocialTab::Messages;
                self.sel_conv = Some(id);
                self.conv_msgs.clear();
                self.social_dirty = true;
            }
            Msg::PollNow => self.social_dirty = true,
            Msg::Data(slot, v) => match slot {
                Slot::Library => { self.lib_loading = false; self.lib_results = arr(v); }
                Slot::Uploads => { self.cu_loading = false; self.cu_results = arr(v); }
                Slot::Members => self.ad_members = arr(v),
                Slot::Detail => self.ad_detail = if v.is_object() { Some(v) } else { None },
                Slot::Roles => self.ad_roles = arr(v),
                Slot::Apps => self.ad_apps = arr(v),
                Slot::Reports => self.ad_reports = arr(v),
                Slot::Logs => self.ad_logs = arr(v),
                Slot::Friends => self.friends = arr(v),
                Slot::Blocks => self.blocks = arr(v),
                Slot::Convs => self.convs = arr(v),
                Slot::Msgs => { let mut m = arr(v); m.reverse(); self.conv_msgs = m; }
                Slot::Notifs => self.notifs = arr(v),
                Slot::Discs => self.discs = arr(v),
                Slot::Replies => self.disc_replies = arr(v),
            },
            Msg::Many(ms) => for m in ms { self.handle(m); },
        }
    }

    fn log(&mut self, t: impl Into<String>) {
        self.log.push(t.into());
        if self.log.len() > 300 { self.log.drain(..100); }
    }

    fn refresh(&mut self) {
        self.instances = Instance::list(&self.paths).unwrap_or_default();
        self.accounts = auth::list(&self.paths);
        self.cards_dirty = true;
    }

    fn perms(&self) -> Value { self.me.as_ref().map(|m| m["role"]["permissions"].clone()).unwrap_or(Value::Null) }
    fn is_staff(&self) -> bool { self.perms().as_object().map_or(false, |o| o.values().any(|v| v.as_bool() == Some(true))) }
    fn is_creator(&self) -> bool { self.is_staff() || self.me.as_ref().map_or(false, |m| m["is_creator"] == true) }

    /// Signs the community session in with the active Microsoft account (verified server-side).
    fn connect_community(&self, force: bool) {
        let (p, h) = (self.paths.clone(), self.http.clone());
        self.comm(move |c| async move {
            let mut g = c.lock().await;
            if force { let _ = g.sign_out().await; }
            if !g.signed_in() {
                match auth::active_account(&p, &h).await {
                    Ok(Some(a)) if a.user_type == "msa" => {
                        if let Err(e) = g.sign_in_with_minecraft(&a.access_token).await {
                            return Msg::Many(vec![Msg::Me(None), Msg::Log(format!("community sign-in failed: {e:#}"))]);
                        }
                    }
                    _ => return Msg::Me(None),
                }
            }
            match g.me().await {
                Ok(v) => Msg::Me(Some(v)),
                Err(e) => Msg::Log(format!("could not load profile: {e:#}")),
            }
        });
    }

    fn save_settings(&self) {
        let _ = std::fs::create_dir_all(&self.paths.root);
        let _ = std::fs::write(self.paths.root.join("gui.json"), serde_json::to_vec_pretty(&self.settings).unwrap_or_default());
        let p = self.paths.root.join("config.json");
        let mut cfg: Value = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({}));
        cfg["ms_client_id"] = self.ms_id_input.clone().into();
        cfg["curseforge_api_key"] = self.cf_key_input.clone().into();
        let _ = std::fs::write(p, serde_json::to_vec_pretty(&cfg).unwrap_or_default());
    }

    fn launch(&mut self, name: String) {
        if self.playing { return; }
        self.playing = true;
        self.play_instance = Some(name.clone());
        self.send_presence();
        self.log(format!("launching {name}..."));
        let (p, h, user) = (self.paths.clone(), self.http.clone(), self.settings.offline_name.clone());
        self.spawn(async move {
            Msg::Exited(match launch::run_instance(&p, &h, &name, false, &user).await {
                Ok(st) => format!("{name} exited ({st})"),
                Err(e) => format!("launch failed: {e:#}"),
            })
        });
    }

    // ---------- actions ----------

    fn search(&mut self, append: bool) {
        if !append { self.offset = 0; self.results.clear(); }
        let inst = self.target.as_ref().and_then(|n| Instance::load(&self.paths, n).ok());
        let filter = mods::Filter {
            query: self.query.clone(),
            kind: self.kind,
            mc_version: inst.as_ref().map(|i| i.mc_version.clone()),
            loader: inst.as_ref().and_then(|i| i.loader.as_ref().map(|l| l.kind.clone())),
        };
        let (h, key, src, off) = (self.http.clone(), mods::cf_key(&self.paths), self.source, self.offset);
        self.offset += mods::PAGE;
        self.searching = true;
        self.spawn(async move {
            let (projects, warnings) = mods::search_all(&h, key.as_deref(), src, &filter, off).await;
            Msg::Results { projects, warnings, append }
        });
    }

    fn install_project(&mut self, p: Project) {
        let Some(name) = self.target.clone() else { self.log("Pick a target instance first."); return };
        let Ok(inst) = Instance::load(&self.paths, &name) else { return };
        self.log(format!("installing {} into {name}...", p.title));
        let (paths, h, key, kind) = (self.paths.clone(), self.http.clone(), mods::cf_key(&self.paths), self.kind);
        self.spawn(async move {
            Msg::Done(match mods::install(&paths, &h, key.as_deref(), p.source, &p.id, kind, &inst).await {
                Ok(items) => {
                    let names: Vec<String> = items.iter().map(|i| i.name.clone()).collect();
                    let _ = Instance::record(&paths, &inst.name, items);
                    format!("installed: {}", names.join(", "))
                }
                Err(e) => format!("install failed: {e:#}"),
            })
        });
    }

    fn library_search(&mut self) {
        self.lib_loading = true;
        let (q, f) = (self.lib_query.clone(), self.lib_filter);
        self.fetch(Slot::Library, move |c| async move { c.lock().await.library_search(&q, f).await });
    }

    fn uploads_search(&mut self) {
        self.cu_loading = true;
        let (q, k) = (self.cu_query.clone(), self.cu_kind);
        self.fetch(Slot::Uploads, move |c| async move { c.lock().await.search_uploads(&q, k).await });
    }

    fn install_library(&mut self, id: String, title: String) {
        let name = unique_instance_name(&self.paths, &title);
        self.log(format!("installing '{title}' as '{name}' (this can take a while)..."));
        let (p, h, key) = (self.paths.clone(), self.http.clone(), mods::cf_key(&self.paths));
        self.comm(move |c| async move {
            let mut g = c.lock().await;
            match library::install(&p, &h, &mut g, key.as_deref(), &id, &name).await {
                Ok(warns) => {
                    let mut v = vec![Msg::Done(format!("installed '{name}'"))];
                    for w in warns { v.push(Msg::Log(format!("  skipped: {w}"))); }
                    Msg::Many(v)
                }
                Err(e) => Msg::Log(format!("library install failed: {e:#}")),
            }
        });
    }

    fn publish_library(&mut self) {
        let Some(n) = self.pub_instance.clone() else { self.log("Pick an instance to publish."); return };
        let Ok(inst) = Instance::load(&self.paths, &n) else { return };
        let (name, desc) = (self.pub_name.clone(), self.pub_desc.clone());
        self.comm(move |c| async move {
            let mut g = c.lock().await;
            match library::publish(&mut g, &inst, &name, &desc).await {
                Ok(id) => Msg::Many(vec![Msg::Log(format!("published to Library: {id}")), Msg::Reload]),
                Err(e) => Msg::Log(format!("publish failed: {e:#}")),
            }
        });
    }

    fn install_upload(&mut self, id: String) {
        let Some(name) = self.target.clone() else { self.log("Pick a target instance first."); return };
        let Ok(inst) = Instance::load(&self.paths, &name) else { return };
        let p = self.paths.clone();
        self.comm(move |c| async move {
            let mut g = c.lock().await;
            match library::install_upload(&p, &mut g, &inst, &id).await {
                Ok(item) => {
                    let n = item.name.clone();
                    let _ = Instance::record(&p, &inst.name, vec![item]);
                    Msg::Done(format!("installed {n} into {}", inst.name))
                }
                Err(e) => Msg::Log(format!("install failed: {e:#}")),
            }
        });
    }

    fn publish_upload(&mut self) {
        let Some(file) = self.up_file.clone() else { self.log("Choose a file first."); return };
        let (kind, title, desc, ver) = (self.up_kind.slug().to_string(), self.up_title.clone(), self.up_desc.clone(), self.up_version.clone());
        let (mc, loaders) = (words(&self.up_mc), words(&self.up_loaders));
        self.comm(move |c| async move {
            let mut g = c.lock().await;
            match g.publish(&file, &kind, &title, &desc, &ver, &mc, &loaders).await {
                Ok(id) => Msg::Many(vec![Msg::Log(format!("uploaded: {id}")), Msg::Reload]),
                Err(e) => Msg::Log(format!("upload failed: {e:#}")),
            }
        });
    }

    fn admin_refresh(&mut self) {
        match self.admin_tab {
            AdminTab::Members => {
                let q = self.ad_query.clone();
                self.fetch(Slot::Members, move |c| async move { c.lock().await.admin_members(&q).await });
                self.fetch(Slot::Roles, |c| async move { c.lock().await.admin_roles().await });
                if let Some(id) = self.ad_selected.clone() {
                    self.fetch(Slot::Detail, move |c| async move { c.lock().await.admin_member_detail(&id).await });
                }
            }
            AdminTab::Applications => self.fetch(Slot::Apps, |c| async move { c.lock().await.admin_applications().await }),
            AdminTab::Reports => self.fetch(Slot::Reports, |c| async move { c.lock().await.admin_reports().await }),
            AdminTab::Log => self.fetch(Slot::Logs, |c| async move { c.lock().await.admin_logs().await }),
            AdminTab::Roles => self.fetch(Slot::Roles, |c| async move { c.lock().await.admin_roles().await }),
        }
    }

    // ---------- pages ----------

    fn page_installations(&mut self, ui: &mut egui::Ui) {
        let card = self.card();
        ui.heading("Instances");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.new_name).hint_text("new instance name").desired_width(180.0));
            egui::ComboBox::from_id_salt("newver").selected_text(if self.new_version.is_empty() { "version" } else { self.new_version.as_str() }).show_ui(ui, |ui| {
                for v in self.versions.iter().take(80) { ui.selectable_value(&mut self.new_version, v.clone(), v); }
            });
            ui.add(egui::DragValue::new(&mut self.new_ram).range(512..=32768).speed(64).suffix(" MB"));
            if ui.add_enabled(!self.new_name.is_empty() && !self.new_version.is_empty(), egui::Button::new("Create")).clicked() {
                match Instance::create(&self.paths, &self.new_name, &self.new_version, self.new_ram) {
                    Ok(_) => {
                        let (p, h, v, n) = (self.paths.clone(), self.http.clone(), self.new_version.clone(), self.new_name.clone());
                        self.log(format!("created '{n}', downloading Minecraft {v}..."));
                        self.spawn(async move {
                            Msg::Done(match stclient::install::install_version(&p, &h, &v, false).await {
                                Ok(_) => format!("Minecraft {v} ready"),
                                Err(e) => format!("download failed: {e:#}"),
                            })
                        });
                        self.new_name.clear();
                        self.refresh();
                    }
                    Err(e) => self.log(format!("{e:#}")),
                }
            }
        });
        ui.separator();

        let (mut play, mut delete, mut add_loader) = (None, None, None);
        egui::ScrollArea::vertical().id_salt("inst").show(ui, |ui| {
            for inst in &self.instances {
                card.clone().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&inst.name).strong().size(16.0));
                        let l = inst.loader.as_ref().map_or("vanilla".to_string(), |l| format!("{} {}", l.kind, l.version));
                        ui.label(format!("{}  ·  {}  ·  {} MB  ·  {} tracked items", inst.mc_version, l, inst.max_ram_mb, inst.installed.len()));
                    });
                    ui.horizontal(|ui| {
                        if ui.button("▶ Play").clicked() { play = Some(inst.name.clone()); }
                        egui::ComboBox::from_id_salt(("lk", &inst.name)).selected_text(self.loader_kind.as_str()).show_ui(ui, |ui| {
                            for k in LoaderKind::ALL { ui.selectable_value(&mut self.loader_kind, k, k.as_str()); }
                        });
                        if ui.button("Install loader").clicked() { add_loader = Some(inst.clone()); }
                        if ui.button("Delete").clicked() { delete = Some(inst.name.clone()); }
                    });
                });
            }
            if self.instances.is_empty() { ui.label("No instances yet. Create one above, or grab one from the Library tab."); }
        });
        if let Some(n) = play { self.launch(n); }
        if let Some(n) = delete {
            match Instance::delete(&self.paths, &n) { Ok(_) => self.log(format!("deleted '{n}'")), Err(e) => self.log(format!("{e:#}")) }
            self.refresh();
        }
        if let Some(mut inst) = add_loader {
            let (p, h, kind) = (self.paths.clone(), self.http.clone(), self.loader_kind);
            self.log(format!("installing {} for '{}'...", kind.as_str(), inst.name));
            self.spawn(async move {
                match loader::install_loader(&p, &h, kind, &inst.mc_version, None, inst.java_path.clone()).await {
                    Ok(l) => {
                        let msg = format!("{} {} installed for '{}'", l.kind, l.version, inst.name);
                        inst.loader = Some(l);
                        match inst.save(&p) { Ok(_) => Msg::Done(msg), Err(e) => Msg::Log(format!("{e:#}")) }
                    }
                    Err(e) => Msg::Log(format!("loader install failed: {e:#}")),
                }
            });
        }
    }

    fn page_library(&mut self, ui: &mut egui::Ui) {
        let card = self.card();
        if !self.lib_loaded { self.lib_loaded = true; self.library_search(); }
        ui.heading("Library");
        ui.label(RichText::new("Ready-made instances published by staff (Official) and community creators. Install creates a new instance with its loader and mods.").weak());
        let mut go = false;
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.lib_query).hint_text("search the library").desired_width(220.0));
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { go = true; }
            egui::ComboBox::from_id_salt("libfilter").selected_text(match self.lib_filter { None => "All", Some(true) => "Official", Some(false) => "Community" }).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.lib_filter, None, "All");
                ui.selectable_value(&mut self.lib_filter, Some(true), "Official");
                ui.selectable_value(&mut self.lib_filter, Some(false), "Community");
            });
            if ui.add_enabled(!self.lib_loading, egui::Button::new("Search")).clicked() { go = true; }
        });
        if go { self.library_search(); }

        egui::CollapsingHeader::new("Publish one of my instances").show(ui, |ui| {
            if !self.is_creator() {
                ui.label("Only creators and staff can publish. Apply under Mods → Community.");
                return;
            }
            egui::ComboBox::from_id_salt("pubinst").selected_text(self.pub_instance.as_deref().unwrap_or("choose instance")).show_ui(ui, |ui| {
                for i in &self.instances { ui.selectable_value(&mut self.pub_instance, Some(i.name.clone()), &i.name); }
            });
            ui.add(egui::TextEdit::singleline(&mut self.pub_name).hint_text("public name (3-60 chars)"));
            ui.add(egui::TextEdit::multiline(&mut self.pub_desc).hint_text("description").desired_rows(3));
            ui.label(RichText::new("Includes the Minecraft version, loader, and everything installed through STClient.").small().weak());
            if ui.add_enabled(self.pub_instance.is_some() && self.pub_name.len() >= 3, egui::Button::new("Publish")).clicked() { self.publish_library(); }
        });
        ui.separator();

        let (mut install, mut report) = (None, None);
        egui::ScrollArea::vertical().id_salt("libres").show(ui, |ui| {
            for e in &self.lib_results {
                card.clone().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(s(e, "name")).strong().size(16.0));
                        if e["official"] == true {
                            ui.label(RichText::new("OFFICIAL").strong().color(hex_color(&s(e, "role_color"))));
                        }
                        ui.label(RichText::new(format!("by {}", s(e, "creator_name"))).small().weak());
                    });
                    let n_mods = e["mods"].as_array().map_or(0, |a| a.len());
                    ui.label(format!("Minecraft {} · {} · {} items · {} installs", s(e, "mc_version"), e["loader"].as_str().unwrap_or("vanilla"), n_mods, e["downloads"]));
                    ui.label(s(e, "description").chars().take(240).collect::<String>());
                    ui.horizontal(|ui| {
                        if ui.button("Install").clicked() { install = Some((s(e, "id"), s(e, "name"))); }
                        if ui.small_button("Report").clicked() { report = Some(("library".to_string(), s(e, "id"), s(e, "name"))); }
                    });
                });
            }
            if self.lib_loading { ui.spinner(); } else if self.lib_results.is_empty() { ui.label("Nothing here yet."); }
        });
        if let Some((id, name)) = install { self.install_library(id, name); }
        if report.is_some() { self.report = report; }
    }

    fn page_mods(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Mods");
            ui.separator();
            ui.selectable_value(&mut self.mods_tab, ModsTab::Browse, "Browse");
            ui.selectable_value(&mut self.mods_tab, ModsTab::Community, "Community");
        });
        ui.separator();
        match self.mods_tab {
            ModsTab::Browse => self.mods_browse(ui),
            ModsTab::Community => self.mods_community(ui),
        }
    }

    fn target_combo(&mut self, ui: &mut egui::Ui) {
        egui::ComboBox::from_id_salt("target").selected_text(self.target.as_deref().unwrap_or("target instance")).show_ui(ui, |ui| {
            ui.selectable_value(&mut self.target, None, "(any version)");
            for i in &self.instances { ui.selectable_value(&mut self.target, Some(i.name.clone()), &i.name); }
        });
    }

    fn mods_browse(&mut self, ui: &mut egui::Ui) {
        let card = self.card();
        let mut go = false;
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.query).hint_text("search Modrinth + CurseForge").desired_width(240.0));
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { go = true; }
            if ui.add_enabled(!self.searching, egui::Button::new("Search")).clicked() { go = true; }
        });
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("src").selected_text(self.source.map_or("Both sources", |x| x.label())).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.source, None, "Both sources");
                for x in Source::ALL { ui.selectable_value(&mut self.source, Some(x), x.label()); }
            });
            egui::ComboBox::from_id_salt("kind").selected_text(self.kind.label()).show_ui(ui, |ui| {
                for k in Kind::ALL { ui.selectable_value(&mut self.kind, k, k.label()); }
            });
            self.target_combo(ui);
        });
        ui.separator();
        if go { self.search(false); }

        let mut install = None;
        let mut more = false;
        egui::ScrollArea::vertical().id_salt("results").show(ui, |ui| {
            for p in &self.results {
                card.clone().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&p.title).strong());
                        ui.label(RichText::new(format!("by {} · {} downloads · {}", p.author, mods::fmt_count(p.downloads), p.source.label())).small().weak());
                    });
                    ui.label(p.description.chars().take(180).collect::<String>());
                    ui.horizontal(|ui| {
                        if ui.button("Install").clicked() { install = Some(p.clone()); }
                        ui.hyperlink_to("Open page", &p.url);
                    });
                });
            }
            if self.searching { ui.spinner(); }
            else if !self.results.is_empty() && ui.button("Load more").clicked() { more = true; }
        });
        if let Some(p) = install { self.install_project(p); }
        if more { self.search(true); }
    }

    fn mods_community(&mut self, ui: &mut egui::Ui) {
        let card = self.card();
        if !self.cu_loaded { self.cu_loaded = true; self.uploads_search(); }
        let mut go = false;
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.cu_query).hint_text("search community uploads").desired_width(220.0));
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { go = true; }
            egui::ComboBox::from_id_salt("cukind").selected_text(self.cu_kind.unwrap_or("all types")).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.cu_kind, None, "all types");
                for k in ["mod", "resourcepack", "shader", "modpack"] { ui.selectable_value(&mut self.cu_kind, Some(k), k); }
            });
            self.target_combo(ui);
            if ui.add_enabled(!self.cu_loading, egui::Button::new("Search")).clicked() { go = true; }
        });
        if go { self.uploads_search(); }

        egui::CollapsingHeader::new("Upload your own").show(ui, |ui| {
            if self.me.is_none() {
                ui.label("Sign in with Microsoft (Accounts tab) to upload.");
            } else if self.is_creator() {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("upkind").selected_text(self.up_kind.label()).show_ui(ui, |ui| {
                        for k in Kind::ALL { ui.selectable_value(&mut self.up_kind, k, k.label()); }
                    });
                    ui.add(egui::TextEdit::singleline(&mut self.up_title).hint_text("title"));
                    ui.add(egui::TextEdit::singleline(&mut self.up_version).hint_text("version").desired_width(70.0));
                });
                ui.add(egui::TextEdit::multiline(&mut self.up_desc).hint_text("description").desired_rows(2));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.up_mc).hint_text("Minecraft versions, e.g. 1.21.1 1.21"));
                    ui.add(egui::TextEdit::singleline(&mut self.up_loaders).hint_text("loaders, e.g. fabric quilt"));
                });
                ui.horizontal(|ui| {
                    if ui.button("Choose file…").clicked() { self.up_file = rfd::FileDialog::new().pick_file(); }
                    ui.label(self.up_file.as_ref().map_or("no file chosen".to_string(), |p| p.display().to_string()));
                });
                if ui.add_enabled(self.up_file.is_some() && self.up_title.len() >= 3, egui::Button::new("Upload")).clicked() { self.publish_upload(); }
            } else {
                ui.label("Creators can upload mods, resource packs and shaders. Staff review applications.");
                ui.add(egui::TextEdit::multiline(&mut self.apply_msg).hint_text("tell us what you make").desired_rows(2));
                if ui.button("Apply to become a creator").clicked() {
                    let m = self.apply_msg.clone();
                    self.act("application sent", move |c| async move { c.lock().await.apply_creator(&m).await });
                }
            }
        });
        ui.separator();

        let (mut install, mut like, mut report) = (None, None, None);
        egui::ScrollArea::vertical().id_salt("cures").show(ui, |ui| {
            for u in &self.cu_results {
                card.clone().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{} v{}", s(u, "title"), s(u, "version"))).strong());
                        ui.label(RichText::new(format!("by {} · {} · {} downloads · {} likes", s(u, "creator_name"), s(u, "kind"), u["downloads"], u["likes"])).small().weak());
                    });
                    let mc: Vec<String> = u["mc_versions"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                    let ld: Vec<String> = u["loaders"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                    ui.label(RichText::new(format!("{} · {}", mc.join(", "), ld.join(", "))).small());
                    ui.label(s(u, "description").chars().take(200).collect::<String>());
                    ui.horizontal(|ui| {
                        if s(u, "kind") != "modpack" && ui.button("Install").clicked() { install = Some(s(u, "id")); }
                        if ui.button("♥ Like").clicked() { like = Some(s(u, "id")); }
                        if ui.small_button("Report").clicked() { report = Some(("upload".to_string(), s(u, "id"), s(u, "title"))); }
                    });
                });
            }
            if self.cu_loading { ui.spinner(); } else if self.cu_results.is_empty() { ui.label("No community uploads yet."); }
        });
        if let Some(id) = install { self.install_upload(id); }
        if let Some(id) = like { self.act("liked", move |c| async move { c.lock().await.like(&id).await }); }
        if report.is_some() { self.report = report; }
    }

    fn page_admin(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Admin");
            ui.separator();
            let before = self.admin_tab;
            for (t, l) in [(AdminTab::Members, "Members"), (AdminTab::Applications, "Applications"), (AdminTab::Reports, "Reports"), (AdminTab::Log, "Log"), (AdminTab::Roles, "Roles")] {
                ui.selectable_value(&mut self.admin_tab, t, l);
            }
            if before != self.admin_tab { self.admin_dirty = true; }
            if ui.button("⟳ Refresh").clicked() { self.admin_dirty = true; }
        });
        ui.separator();
        if self.admin_dirty { self.admin_dirty = false; self.admin_refresh(); }

        match self.admin_tab {
            AdminTab::Members => {
                ui.columns(2, |cols| {
                    self.admin_member_list(&mut cols[0]);
                    self.admin_member_pane(&mut cols[1]);
                });
            }
            AdminTab::Applications => self.admin_applications(ui),
            AdminTab::Reports => self.admin_reports(ui),
            AdminTab::Log => {
                egui::ScrollArea::vertical().id_salt("adlog").show(ui, |ui| {
                    for l in &self.ad_logs {
                        ui.label(format!("{}  {}  {}  {}", s(l, "created_at").chars().take(16).collect::<String>(), l["actor"]["username"].as_str().unwrap_or("?"), s(l, "action"), s(l, "target")));
                    }
                    if self.ad_logs.is_empty() { ui.label("No entries."); }
                });
            }
            AdminTab::Roles => self.admin_roles_page(ui),
        }
    }

    fn admin_member_list(&mut self, ui: &mut egui::Ui) {
        let mut go = false;
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.ad_query).hint_text("search members").desired_width(160.0));
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { go = true; }
            if ui.button("Search").clicked() { go = true; }
        });
        if go { self.admin_dirty = true; }
        let mut pick = None;
        egui::ScrollArea::vertical().id_salt("admem").show(ui, |ui| {
            for m in &self.ad_members {
                let id = s(m, "id");
                let color = m["role"]["color"].as_str().map(hex_color);
                let mut label = RichText::new(format!("{}{}{}", s(m, "username"), if m["is_creator"] == true { " ★" } else { "" }, if m["ban"].is_object() { " [BANNED]" } else { "" }));
                if let Some(c) = color { label = label.color(c); }
                if ui.selectable_label(self.ad_selected.as_deref() == Some(id.as_str()), label).clicked() { pick = Some(id); }
            }
        });
        if let Some(id) = pick {
            self.ad_selected = Some(id.clone());
            self.ad_detail = None;
            self.fetch(Slot::Detail, move |c| async move { c.lock().await.admin_member_detail(&id).await });
        }
    }

    fn admin_member_pane(&mut self, ui: &mut egui::Ui) {
        let Some(d) = self.ad_detail.clone() else {
            ui.label("Select a member to view their account.");
            return;
        };
        let p = &d["profile"];
        let id = s(p, "id");
        ui.label(RichText::new(s(p, "username")).heading());
        ui.label(format!("Minecraft: {}", s(p, "mc_name")));
        ui.label(RichText::new(format!("UUID: {}", s(p, "mc_uuid"))).monospace().small());
        ui.label(format!("Role: {}   Creator: {}   Status: {}", d["role"]["name"].as_str().unwrap_or("none"), p["is_creator"] == true, s(p, "status")));
        ui.label(format!("Joined: {}", s(p, "created_at").chars().take(10).collect::<String>()));
        ui.label(format!("Uploads: {}   Library entries: {}   Reports against: {}", d["uploads"], d["library"], d["reports_against"]));
        if d["ban"].is_object() {
            ui.colored_label(Color32::LIGHT_RED, format!("Banned: {} (until {})", s(&d["ban"], "reason"), d["ban"]["until"].as_str().unwrap_or("forever")));
        }
        ui.separator();
        ui.add(egui::TextEdit::singleline(&mut self.ad_reason).hint_text("reason (logged)"));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.ad_days).hint_text("days (blank = permanent)").desired_width(150.0));
            if ui.button("Ban").clicked() {
                let (id, why, days) = (id.clone(), self.ad_reason.clone(), self.ad_days.trim().parse::<i32>().ok());
                self.act("member banned", move |c| async move { c.lock().await.admin_ban(&id, &why, days).await });
            }
            if ui.button("Unban").clicked() {
                let id = id.clone();
                self.act("member unbanned", move |c| async move { c.lock().await.admin_unban(&id).await });
            }
        });
        ui.horizontal(|ui| {
            let label = self.ad_role_pick.as_ref().and_then(|rid| self.ad_roles.iter().find(|r| s(r, "id") == *rid)).map_or("(no role)".to_string(), |r| s(r, "name"));
            egui::ComboBox::from_id_salt("rolepick").selected_text(label).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.ad_role_pick, None, "(no role)");
                for r in &self.ad_roles { ui.selectable_value(&mut self.ad_role_pick, Some(s(r, "id")), s(r, "name")); }
            });
            if ui.button("Set role").clicked() {
                let (id, role) = (id.clone(), self.ad_role_pick.clone());
                self.act("role updated", move |c| async move { c.lock().await.admin_set_role(&id, role.as_deref()).await });
            }
        });
        ui.separator();
        ui.label("Recent uploads");
        let mut remove = None;
        for u in d["recent_uploads"].as_array().into_iter().flatten() {
            ui.horizontal(|ui| {
                ui.label(format!("{} [{}] {}", s(u, "title"), s(u, "kind"), s(u, "status")));
                if s(u, "status") == "published" && ui.small_button("Remove").clicked() { remove = Some(s(u, "id")); }
            });
        }
        if let Some(uid) = remove {
            let why = self.ad_reason.clone();
            self.act("upload removed", move |c| async move { c.lock().await.admin_remove_content("upload", &uid, &why).await });
        }
    }

    fn admin_applications(&mut self, ui: &mut egui::Ui) {
        let card = self.card();
        let mut review = None;
        egui::ScrollArea::vertical().id_salt("adapps").show(ui, |ui| {
            for a in &self.ad_apps {
                card.clone().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(format!("{} ({})", a["user"]["username"].as_str().unwrap_or("?"), a["user"]["mc_name"].as_str().unwrap_or("?"))).strong());
                    ui.label(s(a, "message"));
                    ui.horizontal(|ui| {
                        if ui.button("Approve").clicked() { review = Some((s(a, "id"), true)); }
                        if ui.button("Reject").clicked() { review = Some((s(a, "id"), false)); }
                    });
                });
            }
            if self.ad_apps.is_empty() { ui.label("No pending applications."); }
        });
        if let Some((id, ok)) = review {
            self.act(if ok { "creator approved" } else { "application rejected" }, move |c| async move { c.lock().await.admin_review(&id, ok).await });
        }
    }

    fn admin_reports(&mut self, ui: &mut egui::Ui) {
        let card = self.card();
        let (mut resolve, mut remove) = (None, None);
        egui::ScrollArea::vertical().id_salt("adrep").show(ui, |ui| {
            for r in &self.ad_reports {
                card.clone().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(format!("{} report by {}", s(r, "target_type"), r["reporter"]["username"].as_str().unwrap_or("?"))).strong());
                    ui.label(RichText::new(format!("target: {}", s(r, "target_id"))).monospace().small());
                    ui.label(s(r, "reason"));
                    ui.horizontal(|ui| {
                        if ui.button("Resolve").clicked() { resolve = Some((s(r, "id"), "resolved")); }
                        if ui.button("Dismiss").clicked() { resolve = Some((s(r, "id"), "dismissed")); }
                        let t = s(r, "target_type");
                        if (t == "upload" || t == "library") && ui.button("Remove content").clicked() { remove = Some((t, s(r, "target_id"), s(r, "reason"), s(r, "id"))); }
                    });
                });
            }
            if self.ad_reports.is_empty() { ui.label("No open reports."); }
        });
        if let Some((id, res)) = resolve {
            self.act("report closed", move |c| async move { c.lock().await.admin_resolve(&id, res).await });
        }
        if let Some((t, target, why, rid)) = remove {
            self.act("content removed", move |c| async move {
                let mut g = c.lock().await;
                g.admin_remove_content(&t, &target, &why).await?;
                g.admin_resolve(&rid, "resolved").await
            });
        }
    }

    fn admin_roles_page(&mut self, ui: &mut egui::Ui) {
        for r in &self.ad_roles {
            let keys: Vec<String> = r["permissions"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
            ui.horizontal(|ui| {
                ui.label(RichText::new(s(r, "name")).strong().color(hex_color(&s(r, "color"))));
                ui.label(RichText::new(keys.join(", ")).small().weak());
            });
        }
        ui.separator();
        ui.label("Create a role");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.new_role_name).hint_text("name"));
            ui.add(egui::TextEdit::singleline(&mut self.new_role_color).hint_text("#rrggbb").desired_width(80.0));
            ui.label(RichText::new("■").color(hex_color(&self.new_role_color)));
        });
        ui.horizontal_wrapped(|ui| {
            for (i, p) in PERMS.iter().enumerate() { ui.checkbox(&mut self.new_role_perms[i], *p); }
        });
        if ui.add_enabled(self.new_role_name.len() >= 2, egui::Button::new("Create role")).clicked() {
            let (n, col) = (self.new_role_name.clone(), self.new_role_color.clone());
            let perms: Vec<&'static str> = PERMS.iter().enumerate().filter(|(i, _)| self.new_role_perms[*i]).map(|(_, p)| *p).collect();
            self.act("role created", move |c| async move { c.lock().await.admin_create_role(&n, &col, &perms).await });
            self.new_role_name.clear();
        }
    }

    fn card(&self) -> egui::Frame {
        let a = self.settings.panel_alpha;
        let fill = if self.settings.dark { Color32::from_rgba_unmultiplied(12, 14, 12, a) } else { Color32::from_rgba_unmultiplied(250, 250, 250, a) };
        egui::Frame::none().fill(fill).rounding(10.0).inner_margin(10.0).stroke(egui::Stroke::new(1.0, Color32::from_white_alpha(22)))
    }

    fn accent(&self) -> Color32 { Color32::from_rgb(self.settings.accent[0], self.settings.accent[1], self.settings.accent[2]) }

    fn display_name(&self) -> String {
        if let Some(m) = &self.me { return s(m, "username"); }
        if let Some((n, _)) = self.accounts.iter().find(|(_, a)| *a) { return n.clone(); }
        self.settings.offline_name.clone()
    }

    fn nav_items(&self) -> Vec<(Tab, &'static str, &'static str)> {
        let mut v = vec![
            (Tab::Home, "🏠", "Home"),
            (Tab::Play, "▶", "Play"),
            (Tab::Installations, "🔧", "Installations"),
            (Tab::Library, "📚", "Library"),
            (Tab::Mods, "🧩", "Mods"),
            (Tab::Social, "💬", "Social"),
        ];
        if self.is_staff() { v.push((Tab::Admin, "🛡", "Admin")); }
        v.push((Tab::Settings, "⚙", "Settings"));
        v.push((Tab::Profile, "👤", "Profile"));
        v
    }

    fn rebuild_cards(&mut self) {
        self.cards.clear();
        self.cards_dirty = false;
        self.cards_for = self.play_instance.clone();
        let Some(name) = self.play_instance.clone() else { return };
        let Some(inst) = self.instances.iter().find(|i| i.name == name).cloned() else { return };
        let game = inst.game_dir(&self.paths);
        for (i, m) in inst.installed.iter().enumerate() {
            let dir = game.join(stclient::instance::kind_folder(&m.kind));
            let size = std::fs::metadata(dir.join(&m.name)).or_else(|_| std::fs::metadata(dir.join(format!("{}.disabled", m.name)))).map(|x| x.len()).unwrap_or(0);
            let title = if m.title.is_empty() { m.name.trim_end_matches(".jar").to_string() } else { m.title.clone() };
            self.cards.push(ModCard { index: i, title, version: m.version.clone(), playtime_secs: m.playtime_secs, size, enabled: m.enabled, kind: m.kind.clone() });
        }
    }

    fn page_home(&mut self, ui: &mut egui::Ui) {
        let card = self.card();
        ui.add_space(6.0);
        ui.label(RichText::new(format!("Welcome back, {}", self.display_name())).size(26.0).strong());
        ui.add_space(8.0);
        let last = self.instances.iter().filter(|i| i.last_played > 0).max_by_key(|i| i.last_played).or(self.instances.first()).cloned();
        let mut play = None;
        card.clone().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Continue playing").strong());
            match &last {
                Some(i) => {
                    let l = i.loader.as_ref().map_or("vanilla".to_string(), |l| l.kind.clone());
                    ui.label(format!("{}  ·  Minecraft {}  ·  {}  ·  {} played", i.name, i.mc_version, l, fmt_playtime(i.playtime_secs)));
                    if ui.add_enabled(!self.playing, egui::Button::new(RichText::new("▶ Play").strong())).clicked() { play = Some(i.name.clone()); }
                }
                None => { ui.label("No installations yet. Create one in Installations, or install one from the Library."); }
            }
        });
        ui.add_space(8.0);
        let total: u64 = self.instances.iter().map(|i| i.playtime_secs).sum();
        let mods: usize = self.instances.iter().map(|i| i.installed.len()).sum();
        card.clone().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Your stats").strong());
            ui.label(format!("{} installations  ·  {} tracked mods/packs  ·  {} total playtime", self.instances.len(), mods, fmt_playtime(total)));
        });
        ui.add_space(8.0);
        card.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Minecraft").strong());
            if self.latest.0.is_empty() { ui.label("Loading versions..."); }
            else { ui.label(format!("Latest release: {}   ·   Latest snapshot: {}", self.latest.0, self.latest.1)); }
        });
        if let Some(n) = play { self.play_instance = Some(n.clone()); self.launch(n); }
    }

    fn page_play(&mut self, ui: &mut egui::Ui) {
        if self.play_instance.as_ref().map_or(true, |n| !self.instances.iter().any(|i| &i.name == n)) {
            self.play_instance = self.instances.first().map(|i| i.name.clone());
        }
        if self.cards_dirty || self.cards_for != self.play_instance { self.rebuild_cards(); }
        let accent = self.accent();
        let mut play = None;
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.08).min(50.0));
            let label = if self.playing { "PLAYING…" } else { "PLAY" };
            let btn = egui::Button::new(RichText::new(label).size(36.0).strong().color(accent))
                .min_size(egui::vec2(210.0, 76.0))
                .rounding(18.0)
                .fill(Color32::from_black_alpha(190))
                .stroke(egui::Stroke::new(2.0, accent.gamma_multiply(0.45)));
            if ui.add_enabled(self.play_instance.is_some() && !self.playing, btn).clicked() { play = self.play_instance.clone(); }
            ui.add_space(8.0);
            let sel = self.instances.iter().find(|i| Some(&i.name) == self.play_instance.as_ref()).map_or("No installations".to_string(), |i| format!("{} - {}", i.mc_version, i.name));
            egui::ComboBox::from_id_salt("playinst").selected_text(RichText::new(sel).size(15.0)).width(260.0).show_ui(ui, |ui| {
                for i in &self.instances {
                    let l = i.loader.as_ref().map_or(String::new(), |l| format!(" ({})", l.kind));
                    ui.selectable_value(&mut self.play_instance, Some(i.name.clone()), format!("{} - {}{}", i.mc_version, i.name, l));
                }
            });
            if self.instances.is_empty() && ui.button("Create an installation").clicked() { self.tab = Tab::Installations; }
        });
        ui.add_space(14.0);
        self.play_mods_panel(ui);
        if let Some(n) = play { self.launch(n); }
    }

    fn play_mods_panel(&mut self, ui: &mut egui::Ui) {
        let (card, inner) = (self.card(), self.card());
        let mut toggle = None;
        card.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Active Mods - {}", self.play_instance.as_deref().unwrap_or("none"))).strong().size(16.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.play_search).hint_text("Search").desired_width(170.0));
                });
            });
            ui.add_space(4.0);
            let q = self.play_search.to_lowercase();
            let cols = ((ui.available_width() / 250.0).floor() as usize).clamp(1, 3);
            let cw = ui.available_width() / cols as f32 - 14.0;
            egui::ScrollArea::vertical().id_salt("playmods").auto_shrink([false, false]).show(ui, |ui| {
                egui::Grid::new("modgrid").num_columns(cols).spacing([8.0, 8.0]).show(ui, |ui| {
                    let mut n = 0;
                    for c in self.cards.iter().filter(|c| q.is_empty() || c.title.to_lowercase().contains(&q)) {
                        n += 1;
                        inner.clone().show(ui, |ui| {
                            ui.set_width(cw - 20.0);
                            ui.horizontal(|ui| {
                                let (rect, _) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::hover());
                                ui.painter().rect_filled(rect, 8.0, icon_color(&c.title));
                                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, c.title.chars().next().unwrap_or('?').to_uppercase().to_string(), egui::FontId::proportional(22.0), Color32::WHITE);
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(format!("{n}. {}", c.title)).strong());
                                    ui.label(RichText::new(format!("Version: {}", if c.version.is_empty() { "?" } else { &c.version })).small());
                                    ui.label(RichText::new(format!("Playtime: {}", fmt_playtime(c.playtime_secs))).small());
                                    ui.label(RichText::new(format!("Size: {} · {}", fmt_size(c.size), c.kind)).small());
                                });
                            });
                            ui.horizontal(|ui| {
                                let (txt, col) = if c.enabled { ("Active", Color32::from_rgb(110, 200, 110)) } else { ("Disabled", Color32::GRAY) };
                                ui.label(RichText::new(txt).small().color(col));
                                if ui.small_button(if c.enabled { "Disable" } else { "Enable" }).clicked() { toggle = Some((c.index, !c.enabled)); }
                            });
                        });
                        if n % cols == 0 { ui.end_row(); }
                    }
                });
                if self.cards.is_empty() { ui.label("Nothing installed yet. Add mods from the Mods tab."); }
            });
        });
        if let Some((idx, on)) = toggle {
            if let Some(name) = self.play_instance.clone() {
                if let Err(e) = Instance::set_mod_enabled(&self.paths, &name, idx, on) { self.log(format!("{e:#}")); }
                self.refresh();
            }
        }
    }

    // ---------- social + skin plumbing ----------

    fn me_id(&self) -> String { self.me.as_ref().map(|m| s(m, "id")).unwrap_or_default() }
    fn my_name(&self) -> String { self.me.as_ref().map(|m| s(m, "username")).unwrap_or_default() }
    fn is_premium(&self) -> bool { self.accounts.iter().any(|(_, a)| *a) }

    fn tab_label(&self, t: Tab, base: &str) -> String {
        if t == Tab::Social && !self.notifs.is_empty() { format!("{base} ({})", self.notifs.len()) } else { base.to_string() }
    }

    fn send_presence(&self) {
        if self.me.is_none() { return; }
        let (st, act) = if self.playing { ("playing", self.play_instance.clone()) } else { ("online", None) };
        self.comm(move |c| async move {
            let _ = c.lock().await.set_status(st, act.as_deref()).await;
            Msg::Many(vec![])
        });
    }

    fn open_dm(&self, name: String) {
        self.comm(move |c| async move {
            match c.lock().await.start_dm(&name).await {
                Ok(id) => Msg::OpenConv(id),
                Err(e) => Msg::Log(format!("{e:#}")),
            }
        });
    }

    fn social_refresh(&mut self) {
        match self.social_tab {
            SocialTab::Friends => {
                self.fetch(Slot::Friends, |c| async move { c.lock().await.friends().await });
                self.fetch(Slot::Blocks, |c| async move { c.lock().await.blocks().await });
            }
            SocialTab::Messages => {
                self.fetch(Slot::Convs, |c| async move { c.lock().await.conversations().await });
                self.fetch(Slot::Friends, |c| async move { c.lock().await.friends().await });
                if let Some(id) = self.sel_conv.clone() {
                    self.fetch(Slot::Msgs, move |c| async move { c.lock().await.messages_of(&id).await });
                }
            }
            SocialTab::Notifications => self.fetch(Slot::Notifs, |c| async move { c.lock().await.notifications().await }),
            SocialTab::Discussions => {
                self.fetch(Slot::Discs, |c| async move { c.lock().await.discussions_list().await });
                if let Some(d) = self.sel_disc.clone() {
                    let id = s(&d, "id");
                    self.fetch(Slot::Replies, move |c| async move { c.lock().await.discussion_replies(&id).await });
                }
            }
        }
    }

    fn set_skin(&mut self, bytes: &[u8]) {
        match image::load_from_memory(bytes) {
            Ok(img) => {
                let rgba = img.to_rgba8();
                self.skin_dims = [rgba.width(), rgba.height()];
                let ci = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
                self.skin_tex = Some(self.ctx.load_texture("skin", ci, egui::TextureOptions::NEAREST));
            }
            Err(e) => self.log(format!("could not read skin image: {e}")),
        }
    }

    /// Premium: ask Mojang for the active skin. Offline: read the local skin file.
    fn load_skin(&mut self) {
        self.skin_bytes = None;
        if self.is_premium() {
            let (p, h) = (self.paths.clone(), self.http.clone());
            self.spawn(async move {
                let r: anyhow::Result<Option<(Vec<u8>, bool)>> = async {
                    let a = auth::active_account(&p, &h).await?.ok_or_else(|| anyhow::anyhow!("no account"))?;
                    match skin::current(&h, &a.access_token).await? {
                        Some(i) => Ok(Some((skin::download(&h, &i.url).await?, i.slim))),
                        None => Ok(None),
                    }
                }.await;
                match r {
                    Ok(Some((b, slim))) => Msg::SkinBytes(Some(b), slim),
                    Ok(None) => Msg::SkinBytes(None, false),
                    Err(e) => Msg::Log(format!("could not load your skin: {e:#}")),
                }
            });
        } else {
            match std::fs::read(skin::local_path(&self.paths, &self.settings.offline_name)) {
                Ok(b) => self.set_skin(&b),
                Err(_) => self.skin_tex = None,
            }
        }
    }

    fn apply_skin(&mut self) {
        let Some(bytes) = self.skin_bytes.clone() else { self.log("Choose a skin file first."); return };
        if let Err(e) = skin::validate(&bytes) { self.log(format!("{e:#}")); return; }
        let slim = self.skin_slim;
        if self.is_premium() {
            let (p, h) = (self.paths.clone(), self.http.clone());
            self.log("uploading skin to Mojang...");
            self.spawn(async move {
                let r: anyhow::Result<()> = async {
                    let a = auth::active_account(&p, &h).await?.ok_or_else(|| anyhow::anyhow!("no account"))?;
                    skin::upload(&h, &a.access_token, bytes, slim).await
                }.await;
                match r {
                    Ok(()) => Msg::Many(vec![Msg::Log("skin changed; it can take a minute to show up in game".into()), Msg::SkinReload]),
                    Err(e) => Msg::Log(format!("skin change failed: {e:#}")),
                }
            });
        } else {
            match skin::save_local(&self.paths, &self.settings.offline_name, &bytes) {
                Ok(()) => { self.log("local skin saved; it applies the next time you launch"); self.skin_loaded = false; }
                Err(e) => self.log(format!("{e:#}")),
            }
        }
    }

    fn reset_skin(&mut self) {
        if self.is_premium() {
            let (p, h) = (self.paths.clone(), self.http.clone());
            self.spawn(async move {
                let r: anyhow::Result<()> = async {
                    let a = auth::active_account(&p, &h).await?.ok_or_else(|| anyhow::anyhow!("no account"))?;
                    skin::reset(&h, &a.access_token).await
                }.await;
                match r {
                    Ok(()) => Msg::Many(vec![Msg::Log("skin reset to default".into()), Msg::SkinReload]),
                    Err(e) => Msg::Log(format!("reset failed: {e:#}")),
                }
            });
        } else {
            let _ = skin::clear_local(&self.paths, &self.settings.offline_name);
            self.log("local skin removed");
            self.skin_loaded = false;
        }
    }

    // ---------- profile ----------

    fn page_profile(&mut self, ui: &mut egui::Ui) {
        if !self.skin_loaded { self.skin_loaded = true; self.load_skin(); }
        let card = self.card();
        ui.heading("Profile");
        let me = self.me.clone();
        card.clone().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let name = self.display_name();
                match &self.skin_tex {
                    Some(t) => draw_head(ui, t, self.skin_dims, 56.0),
                    None => {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(56.0, 56.0), egui::Sense::hover());
                        ui.painter().rect_filled(rect, 12.0, icon_color(&name));
                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, name.chars().next().unwrap_or('?').to_uppercase().to_string(), egui::FontId::proportional(30.0), Color32::WHITE);
                    }
                }
                ui.vertical(|ui| {
                    let c = me.as_ref().and_then(|m| m["role"]["color"].as_str()).map_or(Color32::WHITE, hex_color);
                    ui.label(RichText::new(&name).size(20.0).strong().color(c));
                    match &me {
                        Some(m) => {
                            let role = m["role"]["name"].as_str().unwrap_or("Member");
                            ui.label(format!("{}{}", role, if m["is_creator"] == true { " · Creator" } else { "" }));
                            if let Some(mc) = m["mc_name"].as_str() { ui.label(RichText::new(format!("Minecraft: {mc}")).small().weak()); }
                        }
                        None => { ui.label(RichText::new("Not connected to the community").weak()); }
                    }
                });
            });
            if let Some(m) = &me {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.display_name_input).hint_text("display name"));
                    if ui.add_enabled(!self.display_name_input.trim().is_empty(), egui::Button::new("Save")).clicked() {
                        let n = self.display_name_input.trim().to_string();
                        self.act("display name saved", move |c| async move { c.lock().await.update_profile(Some(&n), None).await });
                        self.display_name_input.clear();
                    }
                });
                let mut only_friends = m["friends_only_messages"] == true;
                if ui.checkbox(&mut only_friends, "Only accept messages from friends").changed() {
                    self.act("privacy updated", move |c| async move { c.lock().await.update_profile(None, Some(only_friends)).await });
                    if let Some(mm) = self.me.as_mut() { mm["friends_only_messages"] = only_friends.into(); }
                }
            }
        });
        ui.add_space(8.0);

        // ---- skin ----
        card.clone().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let premium = self.is_premium();
            ui.label(RichText::new("Skin").strong());
            ui.label(RichText::new(if premium {
                "Microsoft account: this changes your real Minecraft skin, so everyone sees it."
            } else {
                "Offline account: a local skin, shown only on this PC (applied through a resource pack at launch)."
            }).small().weak());
            ui.horizontal(|ui| {
                match &self.skin_tex {
                    Some(t) => draw_skin(ui, t, self.skin_dims, self.skin_slim, 6.0),
                    None => { ui.label("default skin"); }
                }
                ui.vertical(|ui| {
                    if ui.button("Choose skin PNG…").clicked() {
                        if let Some(p) = rfd::FileDialog::new().add_filter("skin", &["png"]).pick_file() {
                            match std::fs::read(&p) {
                                Ok(b) => match skin::validate(&b) {
                                    Ok(()) => { self.set_skin(&b); self.skin_bytes = Some(b); }
                                    Err(e) => self.log(format!("{e:#}")),
                                },
                                Err(e) => self.log(format!("{e}")),
                            }
                        }
                    }
                    ui.checkbox(&mut self.skin_slim, "Slim arms (Alex model)");
                    ui.horizontal(|ui| {
                        if ui.add_enabled(self.skin_bytes.is_some(), egui::Button::new("Apply")).clicked() { self.apply_skin(); }
                        if ui.button("Reset to default").clicked() { self.reset_skin(); }
                    });
                    if !premium { ui.label(RichText::new(format!("Saved for offline name: {}", self.settings.offline_name)).small().weak()); }
                });
            });
        });
        ui.add_space(8.0);

        card.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Microsoft accounts").strong());
            ui.horizontal(|ui| {
                if ui.button("Sign in with Microsoft").clicked() {
                    self.log("opening your browser to sign in...");
                    let (p, h) = (self.paths.clone(), self.http.clone());
                    self.spawn(async move {
                        Msg::MsLogin(match auth::login(&p, &h, false).await {
                            Ok(n) => format!("signed in as {n}"),
                            Err(e) => format!("sign-in failed: {e:#}"),
                        })
                    });
                }
                if ui.button("Reconnect community").clicked() { self.connect_community(true); }
            });
            let (mut use_acc, mut remove) = (None, None);
            for (name, active) in &self.accounts {
                ui.horizontal(|ui| {
                    ui.label(if *active { RichText::new(format!("● {name}")).strong() } else { RichText::new(name) });
                    if !*active && ui.button("Use").clicked() { use_acc = Some(name.clone()); }
                    if ui.button("Remove").clicked() { remove = Some(name.clone()); }
                });
            }
            if self.accounts.is_empty() { ui.label("Not signed in (offline mode). Games launch with the offline name from Settings."); }
            if let Some(n) = use_acc { let _ = auth::set_active(&self.paths, &n); self.refresh(); self.me = None; self.skin_loaded = false; self.connect_community(true); }
            if let Some(n) = remove { let _ = auth::remove(&self.paths, &n); self.refresh(); self.me = None; self.skin_loaded = false; self.connect_community(true); }
        });
    }

    // ---------- social ----------

    fn page_social(&mut self, ui: &mut egui::Ui) {
        let card = self.card();
        if self.me.is_none() {
            card.show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label("Sign in with a Microsoft account (Profile tab) to use Social. Offline accounts can't join the community.");
            });
            return;
        }
        ui.horizontal(|ui| {
            ui.heading("Social");
            ui.separator();
            let before = self.social_tab;
            let notif = if self.notifs.is_empty() { "Notifications".to_string() } else { format!("Notifications ({})", self.notifs.len()) };
            ui.selectable_value(&mut self.social_tab, SocialTab::Friends, "Friends");
            ui.selectable_value(&mut self.social_tab, SocialTab::Messages, "Messages");
            ui.selectable_value(&mut self.social_tab, SocialTab::Notifications, notif);
            ui.selectable_value(&mut self.social_tab, SocialTab::Discussions, "Discussions");
            if before != self.social_tab { self.social_dirty = true; }
        });
        ui.separator();
        if self.social_dirty { self.social_dirty = false; self.social_refresh(); }
        match self.social_tab {
            SocialTab::Friends => self.social_friends(ui),
            SocialTab::Messages => self.social_messages(ui),
            SocialTab::Notifications => self.social_notifications(ui),
            SocialTab::Discussions => self.social_discussions(ui),
        }
    }

    fn social_friends(&mut self, ui: &mut egui::Ui) {
        let card = self.card();
        let me = self.me_id();
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.add_friend).hint_text("add a friend by username"));
            if ui.add_enabled(self.add_friend.trim().len() >= 3, egui::Button::new("Send request")).clicked() {
                let n = std::mem::take(&mut self.add_friend).trim().to_string();
                self.act("friend request sent", move |c| async move { c.lock().await.friend_request(&n).await });
            }
        });
        let (mut accept, mut remove, mut block, mut dm, mut unblock) = (None, None, None, None, None);
        egui::ScrollArea::vertical().id_salt("friends").show(ui, |ui| {
            let incoming: Vec<&Value> = self.friends.iter().filter(|f| s(f, "status") == "pending" && s(f, "addressee") == me).collect();
            if !incoming.is_empty() {
                ui.label(RichText::new("Friend requests").strong());
                for f in incoming {
                    let name = s(&f["req"], "username");
                    card.clone().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(&name);
                            if ui.button("Accept").clicked() { accept = Some(name.clone()); }
                            if ui.button("Decline").clicked() { remove = Some(name.clone()); }
                        });
                    });
                }
            }
            let outgoing: Vec<&Value> = self.friends.iter().filter(|f| s(f, "status") == "pending" && s(f, "requester") == me).collect();
            if !outgoing.is_empty() {
                ui.label(RichText::new("Sent requests").strong());
                for f in outgoing {
                    let name = s(&f["addr"], "username");
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{name} (pending)")).weak());
                        if ui.small_button("Cancel").clicked() { remove = Some(name.clone()); }
                    });
                }
            }
            ui.label(RichText::new("Friends").strong());
            let mut any = false;
            for f in self.friends.iter().filter(|f| s(f, "status") == "accepted") {
                any = true;
                let other = if s(f, "requester") == me { &f["addr"] } else { &f["req"] };
                let (label, color) = presence(other);
                let name = s(other, "username");
                card.clone().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("●").color(color));
                        ui.label(RichText::new(&name).strong());
                        ui.label(RichText::new(label).small().weak());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Block").clicked() { block = Some(name.clone()); }
                            if ui.small_button("Remove").clicked() { remove = Some(name.clone()); }
                            if ui.button("Message").clicked() { dm = Some(name.clone()); }
                        });
                    });
                });
            }
            if !any { ui.label("No friends yet. Send a request above."); }
            if !self.blocks.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new("Blocked").strong());
                for b in &self.blocks {
                    let name = s(&b["user"], "username");
                    ui.horizontal(|ui| {
                        ui.label(&name);
                        if ui.small_button("Unblock").clicked() { unblock = Some(name.clone()); }
                    });
                }
            }
        });
        if let Some(n) = accept { self.act("friend added", move |c| async move { c.lock().await.friend_accept(&n).await }); }
        if let Some(n) = remove { self.act("done", move |c| async move { c.lock().await.friend_remove(&n).await }); }
        if let Some(n) = block { self.act("user blocked", move |c| async move { c.lock().await.block(&n).await }); }
        if let Some(n) = unblock { self.act("user unblocked", move |c| async move { c.lock().await.unblock(&n).await }); }
        if let Some(n) = dm { self.open_dm(n); }
    }

    fn conv_title(&self, c: &Value) -> String {
        let conv = &c["conversation"];
        if conv["is_group"] == true { return format!("# {}", s(conv, "name")); }
        let me = self.my_name();
        conv["members"].as_array().into_iter().flatten().filter_map(|m| m["user"]["username"].as_str()).find(|n| *n != me).unwrap_or("?").to_string()
    }

    fn social_messages(&mut self, ui: &mut egui::Ui) {
        let card = self.card();
        ui.columns(2, |cols| {
            // left: conversations
            let ui = &mut cols[0];
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.dm_user).hint_text("message a user").desired_width(130.0));
                if ui.add_enabled(self.dm_user.trim().len() >= 3, egui::Button::new("Open")).clicked() {
                    let n = std::mem::take(&mut self.dm_user).trim().to_string();
                    self.open_dm(n);
                }
            });
            egui::CollapsingHeader::new("New group chat").show(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.group_name).hint_text("group name"));
                let me = self.me_id();
                for f in self.friends.iter().filter(|f| s(f, "status") == "accepted") {
                    let other = if s(f, "requester") == me { &f["addr"] } else { &f["req"] };
                    let name = s(other, "username");
                    let mut on = self.group_pick.contains(&name);
                    if ui.checkbox(&mut on, &name).changed() {
                        if on { self.group_pick.push(name); } else { self.group_pick.retain(|x| x != &name); }
                    }
                }
                if ui.add_enabled(self.group_name.trim().len() >= 2 && !self.group_pick.is_empty(), egui::Button::new("Create group")).clicked() {
                    let (n, m) = (std::mem::take(&mut self.group_name), std::mem::take(&mut self.group_pick));
                    self.comm(move |c| async move {
                        match c.lock().await.create_group(&n, &m).await { Ok(id) => Msg::OpenConv(id), Err(e) => Msg::Log(format!("{e:#}")) }
                    });
                }
            });
            ui.separator();
            let mut pick = None;
            egui::ScrollArea::vertical().id_salt("convs").show(ui, |ui| {
                for c in &self.convs {
                    let id = s(&c["conversation"], "id");
                    if ui.selectable_label(self.sel_conv.as_deref() == Some(id.as_str()), self.conv_title(c)).clicked() { pick = Some(id); }
                }
                if self.convs.is_empty() { ui.label("No conversations yet."); }
            });
            if let Some(id) = pick { self.sel_conv = Some(id); self.conv_msgs.clear(); self.social_dirty = true; }

            // right: chat
            let ui = &mut cols[1];
            let Some(cid) = self.sel_conv.clone() else { ui.label("Pick a conversation."); return };
            let mine = self.my_name();
            card.clone().show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical().id_salt("chat").max_height((ui.available_height() - 60.0).max(120.0)).stick_to_bottom(true).show(ui, |ui| {
                    for m in &self.conv_msgs {
                        let who = m["sender"]["username"].as_str().unwrap_or("?");
                        let t = m["created_at"].as_str().unwrap_or("").get(11..16).unwrap_or("");
                        let col = if who == mine { self.accent() } else { Color32::from_gray(210) };
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(format!("{t} {who}:")).small().color(col));
                            ui.label(s(m, "body"));
                        });
                    }
                });
            });
            let mut send = false;
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.msg_input).hint_text("write a message").desired_width(ui.available_width() - 70.0));
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { send = true; r.request_focus(); }
                if ui.button("Send").clicked() { send = true; }
            });
            if send && !self.msg_input.trim().is_empty() {
                let text = std::mem::take(&mut self.msg_input);
                self.comm(move |c| async move {
                    match c.lock().await.send_message(&cid, text.trim()).await {
                        Ok(()) => Msg::PollNow,
                        Err(e) => Msg::Log(format!("send failed: {e:#}")),
                    }
                });
            }
        });
    }

    fn social_notifications(&mut self, ui: &mut egui::Ui) {
        let card = self.card();
        if ui.button("Mark all as read").clicked() {
            self.notifs.clear();
            self.act("notifications cleared", |c| async move { c.lock().await.mark_all_read().await });
        }
        egui::ScrollArea::vertical().id_salt("notifs").show(ui, |ui| {
            for n in &self.notifs {
                let from = n["from_name"].as_str().unwrap_or("someone");
                let text = match s(n, "kind").as_str() {
                    "friend_request" => format!("{from} sent you a friend request"),
                    "comment" => format!("{from} commented on your upload"),
                    other => other.to_string(),
                };
                card.clone().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(text);
                    ui.label(RichText::new(s(n, "created_at").chars().take(16).collect::<String>()).small().weak());
                });
            }
            if self.notifs.is_empty() { ui.label("You're all caught up."); }
        });
    }

    fn social_discussions(&mut self, ui: &mut egui::Ui) {
        let card = self.card();
        if let Some(d) = self.sel_disc.clone() {
            if ui.button("← Back").clicked() { self.sel_disc = None; self.disc_replies.clear(); return; }
            card.clone().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(s(&d, "title")).strong().size(18.0));
                ui.label(RichText::new(format!("by {}", d["author"]["username"].as_str().unwrap_or("?"))).small().weak());
                ui.label(s(&d, "body"));
            });
            egui::ScrollArea::vertical().id_salt("replies").max_height((ui.available_height() - 50.0).max(100.0)).show(ui, |ui| {
                for r in &self.disc_replies {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("{}:", r["author"]["username"].as_str().unwrap_or("?"))).strong());
                        ui.label(s(r, "body"));
                    });
                }
            });
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.disc_reply).hint_text("reply").desired_width(ui.available_width() - 70.0));
                if ui.add_enabled(!self.disc_reply.trim().is_empty(), egui::Button::new("Reply")).clicked() {
                    let (id, body) = (s(&d, "id"), std::mem::take(&mut self.disc_reply));
                    self.comm(move |c| async move {
                        match c.lock().await.discussion_reply(&id, body.trim()).await { Ok(()) => Msg::PollNow, Err(e) => Msg::Log(format!("{e:#}")) }
                    });
                }
            });
            return;
        }
        egui::CollapsingHeader::new("Start a discussion").show(ui, |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.disc_title).hint_text("title"));
            ui.add(egui::TextEdit::multiline(&mut self.disc_body).hint_text("what do you want to talk about?").desired_rows(3));
            if ui.add_enabled(self.disc_title.trim().len() >= 3, egui::Button::new("Post")).clicked() {
                let (t, b) = (std::mem::take(&mut self.disc_title), std::mem::take(&mut self.disc_body));
                self.comm(move |c| async move {
                    match c.lock().await.discussion_create(t.trim(), b.trim()).await { Ok(()) => Msg::PollNow, Err(e) => Msg::Log(format!("{e:#}")) }
                });
            }
        });
        let mut open = None;
        egui::ScrollArea::vertical().id_salt("discs").show(ui, |ui| {
            for d in &self.discs {
                card.clone().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let replies = d["replies"][0]["count"].as_u64().unwrap_or(0);
                    ui.horizontal(|ui| {
                        if ui.link(RichText::new(s(d, "title")).strong()).clicked() { open = Some(d.clone()); }
                        ui.label(RichText::new(format!("by {} · {} replies", d["author"]["username"].as_str().unwrap_or("?"), replies)).small().weak());
                    });
                });
            }
            if self.discs.is_empty() { ui.label("No discussions yet. Start one!"); }
        });
        if let Some(d) = open { self.sel_disc = Some(d); self.disc_replies.clear(); self.social_dirty = true; }
    }

    fn page_settings(&mut self, ui: &mut egui::Ui) {
        ui.heading("Settings");
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label("Accent color");
            changed |= ui.color_edit_button_srgb(&mut self.settings.accent).changed();
            if ui.button("Reset").clicked() { self.settings.accent = Settings::default().accent; changed = true; }
        });
        changed |= ui.checkbox(&mut self.settings.dark, "Dark theme").changed();
        changed |= ui.checkbox(&mut self.settings.compact, "Compact mode").changed();
        changed |= ui.add(egui::Slider::new(&mut self.settings.panel_alpha, 60..=255).text("Panel opacity")).changed();
        ui.horizontal(|ui| {
            if ui.button("Choose background…").clicked() {
                if let Some(src) = rfd::FileDialog::new().add_filter("image", &["png", "jpg", "jpeg"]).pick_file() {
                    for e in ["png", "jpg", "jpeg"] { let _ = std::fs::remove_file(self.paths.root.join(format!("background.{e}"))); }
                    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("png").to_lowercase();
                    match std::fs::copy(&src, self.paths.root.join(format!("background.{ext}"))) {
                        Ok(_) => self.bg = load_bg(&self.ctx, &self.paths),
                        Err(e) => self.log(format!("could not copy image: {e}")),
                    }
                }
            }
            if ui.button("Remove background").clicked() {
                for e in ["png", "jpg", "jpeg"] { let _ = std::fs::remove_file(self.paths.root.join(format!("background.{e}"))); }
                self.bg = None;
            }
        });
        ui.horizontal(|ui| {
            ui.label("Offline player name");
            ui.text_edit_singleline(&mut self.settings.offline_name);
        });
        ui.separator();
        ui.label("Microsoft client id (Azure app)");
        ui.text_edit_singleline(&mut self.ms_id_input);
        ui.label("CurseForge API key");
        ui.add(egui::TextEdit::singleline(&mut self.cf_key_input).password(true));
        if ui.button("Save").clicked() { self.save_settings(); self.log("settings saved"); }
        ui.separator();
        ui.label(RichText::new(format!("Data folder: {}\nFor the Minecraft font, put a .ttf at fonts/minecraft.ttf in that folder and restart.", self.paths.root.display())).small().weak());
        if changed { apply_style(&self.ctx, &self.settings); self.save_settings(); }
    }
}

impl App {
    fn paint_background(&self, ctx: &egui::Context) {
        let painter = ctx.layer_painter(egui::LayerId::background());
        let rect = ctx.screen_rect();
        painter.rect_filled(rect, 0.0, Color32::from_rgb(16, 18, 16));
        if let Some(tex) = &self.bg {
            let ts = tex.size_vec2();
            let scale = (rect.width() / ts.x).max(rect.height() / ts.y); // cover
            let img = egui::Rect::from_center_size(rect.center(), ts * scale);
            painter.image(tex.id(), img, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
            painter.rect_filled(rect, 0.0, Color32::from_black_alpha(60));
        }
    }
}

impl eframe::App for App {
    /// Best effort: tell friends we went offline.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.me.is_none() { return; }
        let c = self.community.clone();
        let _ = self.rt.block_on(tokio::time::timeout(Duration::from_secs(3), async move {
            let _ = c.lock().await.set_status("offline", None).await;
        }));
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(m) = self.rx.try_recv() { self.handle(m); }
        if self.tab == Tab::Admin && !self.is_staff() { self.tab = Tab::Home; }
        if self.me.is_some() {
            if self.tab == Tab::Social && self.last_poll.elapsed() >= Duration::from_secs(5) {
                self.last_poll = Instant::now();
                self.social_dirty = true;
            }
            if self.last_notif.elapsed() >= Duration::from_secs(30) {
                self.last_notif = Instant::now();
                self.fetch(Slot::Notifs, |c| async move { c.lock().await.notifications().await });
            }
            if self.last_beat.elapsed() >= Duration::from_secs(120) {
                self.last_beat = Instant::now();
                self.send_presence();
            }
            ctx.request_repaint_after(Duration::from_secs(5));
        }
        self.paint_background(ctx);

        egui::SidePanel::left("nav")
            .exact_width(180.0)
            .frame(egui::Frame::none().fill(Color32::from_rgba_unmultiplied(8, 10, 8, 235)).inner_margin(12.0))
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(6.0);
                    ui.label(RichText::new("STClient").size(26.0).color(Color32::from_gray(200)));
                });
                ui.add_space(16.0);
                for (t, icon, label) in self.nav_items() {
                    if nav_item(ui, self.tab == t, icon, &self.tab_label(t, label)) { self.tab = t; }
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                    let name = self.display_name();
                    let btn = egui::Button::new(RichText::new(format!("👤  {name}")).strong()).rounding(14.0).stroke(egui::Stroke::new(1.5, self.accent().gamma_multiply(0.6)));
                    if ui.add_sized([ui.available_width(), 40.0], btn).clicked() { self.tab = Tab::Profile; }
                });
            });

        egui::TopBottomPanel::top("tabs")
            .frame(egui::Frame::none().fill(Color32::from_black_alpha(150)).inner_margin(egui::Margin::symmetric(18.0, 12.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 30.0;
                    for (t, _, label) in self.nav_items() {
                        if top_tab(ui, self.tab == t, &self.tab_label(t, label)) { self.tab = t; }
                    }
                });
            });

        egui::TopBottomPanel::bottom("log")
            .resizable(true)
            .min_height(60.0)
            .frame(egui::Frame::none().fill(Color32::from_black_alpha(170)).inner_margin(6.0))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().id_salt("log").stick_to_bottom(true).show(ui, |ui| {
                    for l in &self.log { ui.label(RichText::new(l).monospace().small()); }
                });
            });

        egui::CentralPanel::default().frame(egui::Frame::none().inner_margin(14.0)).show(ctx, |ui| match self.tab {
            Tab::Home => self.page_home(ui),
            Tab::Play => self.page_play(ui),
            Tab::Installations => self.page_installations(ui),
            Tab::Library => self.page_library(ui),
            Tab::Mods => self.page_mods(ui),
            Tab::Social => self.page_social(ui),
            Tab::Admin => self.page_admin(ui),
            Tab::Settings => self.page_settings(ui),
            Tab::Profile => self.page_profile(ui),
        });

        if let Some((ty, id, label)) = self.report.clone() {
            let (mut open, mut send, mut cancel) = (true, false, false);
            egui::Window::new(format!("Report: {label}")).open(&mut open).collapsible(false).show(ctx, |ui| {
                ui.add(egui::TextEdit::multiline(&mut self.report_reason).hint_text("what's wrong?").desired_rows(3));
                ui.horizontal(|ui| {
                    if ui.button("Send report").clicked() { send = true; }
                    if ui.button("Cancel").clicked() { cancel = true; }
                });
            });
            if send {
                let reason = std::mem::take(&mut self.report_reason);
                self.comm(move |c| async move {
                    Msg::Log(match c.lock().await.report(&ty, &id, &reason).await {
                        Ok(()) => "report sent, thank you".to_string(),
                        Err(e) => format!("report failed: {e:#}"),
                    })
                });
            }
            if send || cancel || !open { self.report = None; }
        }
    }
}

fn main() -> eframe::Result<()> {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 700.0])
            .with_min_inner_size([820.0, 520.0])
            .with_title(format!("STClient - v{}", env!("CARGO_PKG_VERSION"))),
        ..Default::default()
    };
    eframe::run_native("STClient", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
