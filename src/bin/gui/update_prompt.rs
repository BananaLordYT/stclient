//! The small "Update or Later" window shown before the launcher itself when a newer version is out.
use crate::{friendly, pages, theme::{self, Palette, Settings}, widgets, LOGO_64};
use eframe::egui::{self, RichText};
use std::{path::PathBuf, sync::{atomic::{AtomicBool, Ordering}, mpsc, Arc, Mutex}, time::Duration};
use stclient::{http_client, paths::Paths, progress, updater::{self, Available, Staged}};

/// How long the start may wait for GitHub. Without an answer the launcher opens as usual.
const CHECK_TIME: Duration = Duration::from_secs(4);
const DEB_PAGE: &str = "https://stclient.run.place/downloads/direct-deb/?update=1";

#[derive(Clone)]
pub enum Offer {
    /// downloaded and verified earlier
    Ready(Staged),
    Download(Available),
}

impl Offer {
    pub fn version(&self) -> &str { match self { Self::Ready(s) => &s.version, Self::Download(a) => &a.version } }
}

/// The newest version there is; one that is already downloaded wins when it is just as new.
pub fn pick(staged: Option<Staged>, found: Option<Available>) -> Option<Offer> {
    match (staged, found) {
        (Some(s), Some(a)) if updater::newer(&a.version, &s.version) => Some(Offer::Download(a)),
        (Some(s), _) => Some(Offer::Ready(s)),
        (None, Some(a)) => Some(Offer::Download(a)),
        (None, None) => None,
    }
}

enum Stage { Ask, Working, Failed(String) }

pub struct Prompt {
    paths: Paths,
    http: reqwest::Client,
    rt: tokio::runtime::Handle,
    p: Palette,
    logo: Option<egui::TextureHandle>,
    offer: Offer,
    stage: Stage,
    installing: Arc<AtomicBool>,
    tx: mpsc::Sender<Result<PathBuf, String>>,
    rx: mpsc::Receiver<Result<PathBuf, String>>,
    /// The updated launcher to start instead of this one.
    restart: Arc<Mutex<Option<PathBuf>>>,
    pub closing: bool,
}

/// Looks for a newer version and asks. Returns the updated launcher to start, or None to go on with this one.
pub fn run(paths: &Paths, icon: Option<Arc<egui::IconData>>) -> Option<PathBuf> {
    if updater::flatpak() { return None; }
    let rt = tokio::runtime::Runtime::new().ok()?;
    let http = http_client().ok()?;
    let found = rt.block_on(async { tokio::time::timeout(CHECK_TIME, updater::check(paths, &http)).await })
        .ok().and_then(|r| r.map_err(|e| eprintln!("update check: {e:#}")).ok()).flatten();
    let offer = pick(updater::staged(paths), found)?;

    let restart = Arc::new(Mutex::new(None));
    let mut vb = egui::ViewportBuilder::default().with_inner_size([400.0, 190.0]).with_resizable(false).with_decorations(false).with_title("STClient update");
    if let Some(i) = icon { vb = vb.with_icon(i); }
    let opts = eframe::NativeOptions { viewport: vb, centered: true, ..Default::default() };
    let (p, handle, out) = (paths.clone(), rt.handle().clone(), restart.clone());
    let res = eframe::run_native("STClient update", opts, Box::new(move |cc| Ok(Box::new(Prompt::new(&cc.egui_ctx, p, http, handle, offer, out)))));
    if let Err(e) = res { eprintln!("update window: {e}"); }
    // "Later" during a download stops it here; the part that is there is used again next time
    rt.shutdown_timeout(Duration::from_secs(5));
    let exe = restart.lock().unwrap().take();
    exe
}

impl Prompt {
    pub fn new(ctx: &egui::Context, paths: Paths, http: reqwest::Client, rt: tokio::runtime::Handle, offer: Offer, restart: Arc<Mutex<Option<PathBuf>>>) -> Self {
        let st = Settings::load(&paths);
        theme::apply(ctx, &st);
        let _ = theme::apply_font(ctx, &paths, &st);
        let (tx, rx) = mpsc::channel();
        Self {
            p: theme::palette(&st, ctx.style().visuals.dark_mode),
            logo: widgets::decode_image(LOGO_64, 64).map(|i| ctx.load_texture("logo", i, egui::TextureOptions::LINEAR)),
            paths, http, rt, offer, stage: Stage::Ask, installing: Default::default(), tx, rx, restart, closing: false,
        }
    }

    fn close(&mut self, ctx: &egui::Context) {
        self.closing = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn update_now(&mut self, ctx: &egui::Context) {
        let deb = updater::deb_install();
        let has_deb = match &self.offer {
            Offer::Ready(s) => s.file.extension().map_or(false, |e| e == "deb"),
            Offer::Download(a) => a.asset.os == "linux-deb",
        };
        if updater::system_package() && !(deb && has_deb) {
            // cannot replace itself here: the new version is on the downloads page
            pages::open_url(DEB_PAGE);
            return self.close(ctx);
        }
        self.stage = Stage::Working;
        let (paths, http, offer, installing, tx, ctx) = (self.paths.clone(), self.http.clone(), self.offer.clone(), self.installing.clone(), self.tx.clone(), ctx.clone());
        self.rt.spawn(async move {
            let res: anyhow::Result<PathBuf> = async {
                if let Offer::Download(a) = &offer { updater::download(&paths, &http, a).await?; }
                installing.store(true, Ordering::SeqCst);
                ctx.request_repaint();
                if deb {
                    updater::install_staged_deb(&paths).await?;
                    return Ok(PathBuf::from("/usr/bin/stclient"));
                }
                tokio::task::spawn_blocking(move || updater::install_staged(&paths)).await??.ok_or_else(|| anyhow::anyhow!("no update is ready"))
            }.await;
            installing.store(false, Ordering::SeqCst);
            let _ = tx.send(res.map_err(|e| friendly(&e)));
            ctx.request_repaint();
        });
    }

    pub fn frame(&mut self, ctx: &egui::Context) {
        if let Ok(r) = self.rx.try_recv() {
            match r {
                Ok(exe) => { *self.restart.lock().unwrap() = Some(exe); self.close(ctx); }
                Err(e) => self.stage = Stage::Failed(e),
            }
        }
        let p = self.p;
        let frame = egui::Frame::none().fill(p.bg).stroke(egui::Stroke::new(1.0f32, p.border)).inner_margin(18.0);
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            // no title bar: the window moves by dragging anywhere beside the buttons
            let drag = ui.interact(ui.max_rect(), egui::Id::new("update-drag"), egui::Sense::click_and_drag());
            if drag.drag_started() { ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag); }
            ui.horizontal(|ui| {
                if let Some(t) = &self.logo { ui.add(egui::Image::new(t).fit_to_exact_size(egui::vec2(48.0, 48.0))); }
                ui.vertical(|ui| {
                    ui.label(RichText::new("A new version is out").strong().size(18.0));
                    ui.label(RichText::new(format!("STClient {} (you have {})", self.offer.version(), updater::CURRENT)).color(p.weak));
                });
            });
            ui.add_space(8.0);
            match &self.stage {
                Stage::Ask => { ui.label("Do you want to update now?"); }
                Stage::Failed(e) => { ui.add(egui::Label::new(RichText::new(format!("The update did not work: {e}")).color(p.danger)).truncate()).on_hover_text(e); }
                Stage::Working => {
                    let task = progress::snapshot().into_iter().find(|t| t.label.starts_with("Downloading STClient"));
                    let (text, done) = match &task { Some(t) => ("Downloading…", t.fraction()), None if self.installing.load(Ordering::SeqCst) => ("Installing…", None), None => ("Preparing…", None) };
                    ui.label(text);
                    ui.add(egui::ProgressBar::new(done.unwrap_or(0.0)).desired_height(8.0).animate(done.is_none()));
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Max), |ui| {
                let busy = matches!(self.stage, Stage::Working);
                if !busy {
                    let r = widgets::primary(ui, &p, if matches!(self.stage, Stage::Failed(_)) { "Try again" } else { "Update" });
                    widgets::test_hook(ui, "update-now", &r);
                    if r.clicked() { self.update_now(ctx); }
                }
                let r = ui.add_enabled(!self.installing.load(Ordering::SeqCst), egui::Button::new("Later"));
                widgets::test_hook(ui, "update-later", &r);
                if r.clicked() { self.close(ctx); }
            });
        });
    }
}

impl eframe::App for Prompt {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) { self.frame(ctx); }
}
