//! Running the game: launching (optionally straight into a server/world), the live game log
//! (Home → Logs) and the crash screen with one-click fixes for missing dependencies.
use crate::{widgets::{self, ToastKind}, App, Msg};
use eframe::egui::{self, RichText};
use stclient::{
    crash::{self, CrashInfo, MissingDep},
    instance::Instance,
    launch::{self, GameOutput, QuickPlay, SharedOutput},
    mods::{self, Project},
};
use std::sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex};

pub struct DepRow {
    pub dep: MissingDep,
    /// None = still looking it up; Some(None) = not found on Modrinth.
    pub project: Option<Option<Project>>,
    pub needed_by_icon: Option<String>,
    pub installing: bool,
    pub installed: bool,
}

pub struct Crash {
    pub inst: String,
    pub info: CrashInfo,
    pub deps: Vec<DepRow>,
    pub report: Option<std::path::PathBuf>,
    pub report_text: Option<String>,
}

#[derive(Default)]
pub struct State {
    /// Output of the current (or last) run; the Home "Logs" tab shows it.
    pub output: Option<SharedOutput>,
    pub output_inst: String,
    pub crash: Option<Crash>,
    pub log_search: String,
    pub log_paused: bool,
    pub log_errors_only: bool,
    /// Started once the running game has closed (switching servers / instances).
    pub pending: Option<(String, Option<QuickPlay>)>,
    /// Server last reported to friends.
    pub sent_server: Option<String>,
    /// When the running game was started (unix seconds), for Discord's timer.
    pub started_at: Option<u64>,
}

/// Starts an instance. Works offline (local account or cached Microsoft identity).
pub fn launch(app: &mut App, name: String, quick: Option<QuickPlay>) {
    if app.playing.is_some() { return; }
    app.playing = Some(name.clone());
    app.settings.selected_instance = Some(name.clone());
    app.settings.touch_recent(&name);
    app.save_settings();
    app.send_presence();
    app.last_handoff = None; // the new game gets its STClient sign-in right away
    let target = match &quick { Some(QuickPlay::Server(s)) => format!(" → {s}"), Some(QuickPlay::World(w)) => format!(" → {w}"), None => String::new() };
    app.toast(ToastKind::Info, format!("Starting {name}{target}…"));
    let (p, h, user) = (app.paths.clone(), app.http.clone(), app.player_name());
    let kill = Arc::new(AtomicBool::new(false));
    app.kill_game = Some(kill.clone());
    let out: SharedOutput = Arc::new(Mutex::new(GameOutput::default()));
    app.game.output = Some(out.clone());
    app.game.output_inst = name.clone();
    app.game.crash = None;
    app.game.started_at = Some(crate::now_secs());
    let opts = launch::LaunchOpts { kill: kill.clone(), output: Some(out.clone()), quick_play: quick, social_mod: Some(app.settings.social_mod) };
    app.spawn(async move {
        let res = launch::run_instance_with(&p, &h, &name, false, &user, opts).await;
        Msg::Apply(Box::new(move |a: &mut App| finished(a, name, res, out)))
    });
}

fn finished(a: &mut App, name: String, res: anyhow::Result<launch::GameExit>, out: SharedOutput) {
    a.playing = None;
    a.kill_game = None;
    a.send_presence();
    a.refresh();
    if let Some((next, quick)) = a.game.pending.take() {
        launch(a, next, quick);
        return;
    }
    match res {
        Ok(x) if x.killed => a.toast(ToastKind::Info, format!("{name} was stopped")),
        Ok(x) if x.status.success() => a.log(format!("{name} closed after {} min", x.secs / 60)),
        Ok(x) => {
            a.log_at(crate::Level::Error, format!("{name} crashed ({})", x.status));
            let lines = out.lock().map(|o| o.lines.clone()).unwrap_or_default();
            let report_text = x.crash_report.as_ref().and_then(|p| std::fs::read_to_string(p).ok());
            let info = crash::analyze(&lines, report_text.as_deref(), x.status.code());
            open_crash(a, name, info, x.crash_report, report_text);
        }
        Err(e) => a.toast(ToastKind::Error, format!("Could not start {name}: {}", crate::friendly(&e))),
    }
}

fn open_crash(a: &mut App, inst: String, info: CrashInfo, report: Option<std::path::PathBuf>, report_text: Option<String>) {
    let deps: Vec<DepRow> = info.missing.iter().cloned().map(|dep| DepRow { dep, project: None, needed_by_icon: None, installing: false, installed: false }).collect();
    // look up every missing dependency (and the icon of the mod that needs it) on Modrinth
    let (mc, loader) = Instance::load(&a.paths, &inst).map(|i| (Some(i.mc_version.clone()), i.loader.map(|l| l.kind))).unwrap_or((None, None));
    for (i, row) in deps.iter().enumerate() {
        let (h, d, mc, loader) = (a.http.clone(), row.dep.clone(), mc.clone(), loader.clone());
        a.spawn(async move {
            let dep = crash::find_project(&h, &d.dep_id, &d.dep_name, mc.as_deref(), loader.as_deref()).await;
            let by = crash::find_project(&h, &d.needed_by_id, &d.needed_by, mc.as_deref(), loader.as_deref()).await;
            Msg::Apply(Box::new(move |a: &mut App| {
                if let Some(row) = a.game.crash.as_mut().and_then(|c| c.deps.get_mut(i)) {
                    row.project = Some(dep);
                    row.needed_by_icon = by.and_then(|p| p.icon_url);
                }
            }))
        });
    }
    a.game.crash = Some(Crash { inst, info, deps, report, report_text });
}

/// Everything needed to report a crash: the game output plus the crash report.
fn full_log(app: &App) -> String {
    let mut s = String::new();
    if let Some(o) = &app.game.output {
        if let Ok(o) = o.lock() {
            if o.dropped > 0 { s.push_str(&format!("[{} earlier lines dropped]\n", o.dropped)); }
            s.push_str(&o.lines.join("\n"));
        }
    }
    if let Some(r) = app.game.crash.as_ref().and_then(|c| c.report_text.as_ref()) {
        s.push_str("\n\n---- crash report ----\n");
        s.push_str(r);
    }
    s
}

fn install_dep(app: &mut App, i: usize) {
    let Some(c) = app.game.crash.as_mut() else { return };
    let inst_name = c.inst.clone();
    let Some(row) = c.deps.get_mut(i) else { return };
    let Some(Some(pr)) = row.project.clone() else { return };
    row.installing = true;
    let (p, h, cf) = (app.paths.clone(), app.http.clone(), mods::cf_key(&app.paths));
    app.spawn(async move {
        let r = async {
            let inst = Instance::load(&p, &inst_name)?;
            let items = mods::install(&p, &h, cf.as_deref(), pr.source, &pr.id, mods::Kind::Mod, &inst).await?;
            Instance::record(&p, &inst_name, items)?;
            anyhow::Ok(())
        }.await;
        Msg::Apply(Box::new(move |a: &mut App| {
            a.refresh();
            if let Some(row) = a.game.crash.as_mut().and_then(|c| c.deps.get_mut(i)) {
                row.installing = false;
                match &r {
                    Ok(()) => row.installed = true,
                    Err(e) if format!("{e:#}").contains("already installed") => row.installed = true,
                    Err(_) => {}
                }
            }
            match r {
                Ok(()) => a.toast(ToastKind::Success, format!("Installed {}", pr.title)),
                Err(e) => a.toast(ToastKind::Error, format!("{}: {}", pr.title, crate::friendly(&e))),
            }
        }))
    });
}

/// The crash screen (a window over everything).
pub fn crash_window(app: &mut App, ctx: &egui::Context) {
    if app.game.crash.is_none() { return; }
    let p = app.p;
    let mut open = true;
    let mut install: Option<usize> = None;
    let mut play_again = false;
    let mut copy = false;
    egui::Window::new("crash").title_bar(false).collapsible(false).resizable(false).fixed_size([560.0, 0.0])
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        let c = app.game.crash.as_ref().unwrap();
        let (title, detail, inst) = (c.info.title.clone(), c.info.detail.clone(), c.inst.clone());
        let report = c.report.clone();
        let rows: Vec<(MissingDep, Option<Option<Project>>, Option<String>, bool, bool)> =
            c.deps.iter().map(|r| (r.dep.clone(), r.project.clone(), r.needed_by_icon.clone(), r.installing, r.installed)).collect();
        ui.horizontal(|ui| {
            ui.label(RichText::new("💥").size(30.0));
            ui.vertical(|ui| {
                ui.label(RichText::new(&title).size(20.0).strong().color(p.danger));
                ui.label(RichText::new(format!("{inst} stopped unexpectedly")).color(p.weak));
            });
        });
        ui.add_space(6.0);
        ui.add(egui::Label::new(&detail).wrap());
        if !rows.is_empty() {
            ui.add_space(8.0);
            for (i, (dep, project, icon, installing, installed)) in rows.iter().enumerate() {
                widgets::card(&p).inner_margin(10.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        mod_icon(app, ui, icon.as_deref(), &dep.needed_by, 40.0);
                        widgets::row_with_actions(ui, egui::Align::Center, |ui| {
                            match project {
                                None => { ui.spinner(); }
                                Some(None) => { ui.label(RichText::new("Not found on Modrinth").small().color(p.warn)); }
                                Some(Some(pr)) => {
                                    if *installed { ui.label(RichText::new("✔ Installed").color(p.ok)); }
                                    else if *installing { ui.spinner(); ui.label("Installing…"); }
                                    else if widgets::primary(ui, &p, "⬇ Download").on_hover_text(format!("Download {} from Modrinth", pr.title)).clicked() { install = Some(i); }
                                    mod_icon(app, ui, pr.icon_url.as_deref(), &pr.title, 28.0);
                                }
                            }
                        }, |ui| {
                            ui.vertical(|ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    ui.label(RichText::new(&dep.needed_by).strong());
                                    ui.label("needs");
                                    let dn = project.as_ref().and_then(|p| p.as_ref()).map(|p| p.title.clone()).unwrap_or_else(|| dep.dep_name.clone());
                                    ui.label(RichText::new(dn).strong().color(p.primary));
                                });
                                widgets::trunc(ui, RichText::new(format!("{} · mod id {}", dep.version, dep.dep_id)).small().color(p.weak));
                            });
                        });
                    });
                });
                ui.add_space(4.0);
            }
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button("📋 Copy logs").on_hover_text("Game output and crash report, for asking for help").clicked() { copy = true; }
            if let Some(r) = &report { if ui.button("Open crash report").clicked() { super::open_folder(r); } }
            if ui.button("Show log").clicked() { app.home.tab = super::home::Tab::Logs; app.go(crate::Section::Home); open = false; }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Close").clicked() { open = false; }
                if widgets::primary_if(ui, &p, "▶ Play again", app.playing.is_none()).clicked() { play_again = true; }
            });
        });
    });
    if copy { let t = full_log(app); ctx.copy_text(t); app.toast(ToastKind::Success, "Logs copied"); }
    if let Some(i) = install { install_dep(app, i); }
    if play_again {
        let n = app.game.crash.take().map(|c| c.inst).unwrap_or_default();
        launch(app, n, None);
    }
    if !open { app.game.crash = None; }
}

fn mod_icon(app: &mut App, ui: &mut egui::Ui, url: Option<&str>, name: &str, size: f32) {
    match url.and_then(|u| app.url_image(u)) {
        Some(t) => { ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(size, size)).rounding(6.0)); }
        None => { widgets::avatar(ui, None, name, size, None); }
    }
}

/// Home → Logs: the running game's output, live.
pub fn logs(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    let Some(out) = app.game.output.clone() else {
        ui.label(RichText::new("Start the game to see its log here.").color(p.weak));
        return;
    };
    ui.horizontal_wrapped(|ui| {
        let running = app.playing.as_deref() == Some(app.game.output_inst.as_str());
        ui.label(RichText::new(&app.game.output_inst).strong());
        ui.label(RichText::new(if running { "● running" } else { "stopped" }).color(if running { p.ok } else { p.weak }));
        ui.add_space(12.0);
        ui.add(egui::TextEdit::singleline(&mut app.game.log_search).hint_text("🔍 filter").desired_width(160.0));
        ui.checkbox(&mut app.game.log_errors_only, "Errors & warnings");
        ui.checkbox(&mut app.game.log_paused, "Pause scrolling");
        if ui.button("📋 Copy").clicked() { let t = full_log(app); ui.ctx().copy_text(t); }
        let dir = Instance::dir(&app.paths, &app.game.output_inst);
        if ui.button("📁 Logs folder").clicked() { super::open_folder(&dir.join("game").join("logs")); }
    });
    ui.add_space(4.0);
    let q = app.game.log_search.to_lowercase();
    let errors_only = app.game.log_errors_only;
    let lines: Vec<String> = out.lock().map(|o| {
        o.lines.iter().filter(|l| {
            (q.is_empty() || l.to_lowercase().contains(&q))
                && (!errors_only || l.contains("ERROR") || l.contains("WARN") || l.contains("Exception") || l.starts_with('\t'))
        }).cloned().collect()
    }).unwrap_or_default();
    widgets::card(&p).inner_margin(8.0).fill(egui::Color32::from_rgb(12, 14, 18)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let row_h = 15.0;
        egui::ScrollArea::both().auto_shrink([false, false]).stick_to_bottom(!app.game.log_paused).show_rows(ui, row_h, lines.len(), |ui, range| {
            for l in &lines[range] {
                let col = if l.contains("ERROR") || l.contains("Exception") || l.starts_with('\t') { p.danger }
                    else if l.contains("WARN") { p.warn } else { egui::Color32::from_gray(205) };
                ui.add(egui::Label::new(RichText::new(l).monospace().size(12.0).color(col)).extend().selectable(true));
            }
        });
    });
    if app.playing.is_some() { ui.ctx().request_repaint_after(std::time::Duration::from_millis(300)); }
}

/// Joins a server/world. If a game is already running, asks first and then restarts into it.
pub fn join(app: &mut App, inst: String, target: QuickPlay) {
    let what = match &target { QuickPlay::Server(s) => s.clone(), QuickPlay::World(w) => format!("world “{w}”") };
    if let Some(running) = app.playing.clone() {
        app.ask(format!("Switch to {what}?"), format!("{running} is running. STClient will close it and start {inst} straight into {what}. Anything not saved in the game can be lost."), "Switch", false, None, move |app, _| {
            app.game.pending = Some((inst, Some(target)));
            if let Some(k) = &app.kill_game { k.store(true, Ordering::SeqCst); }
        });
    } else {
        launch(app, inst, Some(target));
    }
}

/// "Jump back in": recent servers/worlds of an instance, click to join.
pub fn recents(app: &mut App, ui: &mut egui::Ui, inst: &Instance, limit: usize) {
    let p = app.p;
    let list = stclient::recent::list(&app.paths, inst, limit);
    if list.is_empty() {
        ui.label(RichText::new("Servers and worlds you play on show up here.").small().color(p.weak));
        return;
    }
    for e in list {
        // The right-click menu sits on the icon + name only: on the whole card it would cover Join and eat its clicks.
        let r = widgets::card(&p).inner_margin(6.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let left = ui.horizontal(|ui| {
                    let icon = e.icon(&app.paths, inst);
                    let tex = icon.and_then(|path| {
                        let key = format!("worldicon:{}", path.display());
                        app.image(&key, move || async move { Ok(tokio::fs::read(path).await?) })
                    });
                    match tex {
                        Some(t) => { ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(30.0, 30.0)).rounding(4.0)); }
                        None => { ui.label(RichText::new(if e.kind == stclient::recent::Kind::Server { "🌐" } else { "🗺" }).size(22.0)); }
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new(e.label()).strong());
                        let kind = if e.kind == stclient::recent::Kind::Server { "Server" } else { "World" };
                        ui.label(RichText::new(format!("{kind} · {}", ago_secs(e.last))).small().color(p.weak));
                    });
                }).response;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let join_btn = ui.button("Join").on_hover_text(if app.playing.is_some() { "Restarts the game into it" } else { "Starts the game straight into it" });
                    widgets::test_hook(ui, "join", &join_btn);
                    if join_btn.clicked() {
                        join(app, inst.name.clone(), e.quick_play());
                    }
                });
                left
            }).inner
        }).inner;
        r.context_menu(|ui| {
            if e.kind == stclient::recent::Kind::Server && ui.button("Copy address").clicked() { ui.ctx().copy_text(e.id.clone()); ui.close_menu(); }
            if e.kind == stclient::recent::Kind::Server && ui.button("Remove from list").clicked() {
                let _ = stclient::recent::forget(&app.paths, &inst.name, &e);
                ui.close_menu();
            }
        });
        ui.add_space(3.0);
    }
}

pub fn ago_secs(t: u64) -> String {
    let d = crate::now_secs().saturating_sub(t);
    match d { 0..=59 => "just now".into(), 60..=3599 => format!("{} min ago", d / 60), 3600..=86399 => format!("{} h ago", d / 3600), _ => format!("{} days ago", d / 86400) }
}
