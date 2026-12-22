//! "Copy to New Version" wizard: target -> review mods -> install -> done.
//! The work itself is in `stclient::migrate`; this page only drives it and shows the state.
use crate::{widgets, App, Msg};
use eframe::egui::{self, Color32, RichText};
use stclient::migrate::{self, Candidate, Plan, Report, SharedProgress, Status, Target};
use std::sync::{atomic::{AtomicBool, Ordering}, Arc};
use widgets::ToastKind;

#[derive(Default, Clone, PartialEq)]
pub enum Step {
    #[default]
    Target,
    Analyzing,
    Review,
    Installing,
    Done,
    Failed(String),
}

#[derive(Default)]
pub struct State {
    pub source: String,
    pub step: Step,
    pub name: String,
    /// The user typed the name (the suggestion then stops following the version).
    pub name_edited: bool,
    pub mc: String,
    pub loader: Option<String>,
    pub snaps: bool,
    pub plan: Option<Plan>,
    /// A plan change (confirm, version pick, include) is being worked out.
    pub busy: bool,
    pub progress: SharedProgress,
    pub cancel: Arc<AtomicBool>,
    pub filter: Option<Status>,
    pub report: Option<Report>,
    pub show_report: bool,
    /// Chosen candidate per uncertain entry (index into `candidates`).
    pub picks: std::collections::HashMap<usize, usize>,
}

impl State {
    pub fn running(&self) -> bool { matches!(self.step, Step::Analyzing | Step::Installing) }
}

/// Opens the wizard for an instance (or returns to a migration that is still running).
pub fn open(app: &mut App, source: &str) {
    if app.mig.running() {
        if app.mig.source != source { app.toast(ToastKind::Info, format!("A migration of '{}' is still running", app.mig.source)); }
        app.inst.view = super::instances::View::Migrate(app.mig.source.clone());
        return;
    }
    let Some(inst) = app.instances.iter().find(|i| i.name == source).cloned() else { return };
    let mc = if app.latest.0.is_empty() { inst.mc_version.clone() } else { app.latest.0.clone() };
    app.mig = State {
        source: source.to_string(),
        name: migrate::suggest_name(&app.paths, source, &mc),
        mc,
        loader: inst.loader.as_ref().map(|l| l.kind.clone()),
        ..Default::default()
    };
    app.inst.view = super::instances::View::Migrate(source.to_string());
}

fn status_color(p: &crate::theme::Palette, s: Status) -> Color32 {
    match s {
        Status::Compatible => p.ok,
        Status::UpdateRequired => p.primary,
        Status::Unavailable => p.weak,
        Status::Manual => p.warn,
        Status::Dependency => p.secondary,
        Status::Conflict => p.danger,
    }
}

fn pill(ui: &mut egui::Ui, text: &str, color: Color32) -> egui::Response {
    egui::Frame::none().fill(color.gamma_multiply(0.16)).stroke(egui::Stroke::new(1.0f32, color.gamma_multiply(0.6))).rounding(10.0)
        .inner_margin(egui::Margin::symmetric(8.0, 2.0))
        .show(ui, |ui| ui.label(RichText::new(text).small().strong().color(color))).response
}

fn steps_bar(app: &App, ui: &mut egui::Ui) {
    let p = app.p;
    let cur = match app.mig.step { Step::Target => 0, Step::Analyzing | Step::Review => 1, Step::Installing => 2, Step::Done | Step::Failed(_) => 3 };
    ui.horizontal(|ui| {
        for (i, label) in ["Target version", "Review mods", "Install", "Done"].iter().enumerate() {
            let (fill, text) = if i < cur { (p.ok, p.ok) } else if i == cur { (p.primary, p.text) } else { (p.border, p.weak) };
            let (r, _) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::hover());
            ui.painter().circle_filled(r.center(), 11.0, fill.gamma_multiply(if i <= cur { 1.0 } else { 0.5 }));
            let mark = if i < cur { "✔".to_string() } else { (i + 1).to_string() };
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, mark, egui::FontId::proportional(12.0), Color32::WHITE);
            ui.label(RichText::new(*label).color(text).strong());
            if i < 3 {
                let (line, _) = ui.allocate_exact_size(egui::vec2(36.0, 22.0), egui::Sense::hover());
                // animated fill of the connector up to the current step
                let t = ui.ctx().animate_bool(egui::Id::new(("mig-step", i)), i < cur);
                let y = line.center().y;
                ui.painter().line_segment([egui::pos2(line.left(), y), egui::pos2(line.right(), y)], egui::Stroke::new(2.0f32, p.border));
                ui.painter().line_segment([egui::pos2(line.left(), y), egui::pos2(line.left() + line.width() * t, y)], egui::Stroke::new(2.0f32, p.ok));
            }
        }
    });
    ui.add_space(12.0);
}

pub fn show(app: &mut App, ui: &mut egui::Ui, source: &str) {
    let p = app.p;
    if app.mig.source != source { open(app, source); }
    if !app.mig.running() && ui.button("‹ Instances").clicked() { app.inst.view = super::instances::View::List; return; }
    ui.add_space(6.0);
    super::header(ui, &p, "Copy to New Version", &format!("Makes a separate copy of '{source}' for another Minecraft version or loader. '{source}' itself is never changed."), |_| {});
    steps_bar(app, ui);
    match app.mig.step.clone() {
        Step::Target => target_step(app, ui),
        Step::Analyzing => running_step(app, ui, "Looking up your mods on Modrinth…"),
        Step::Review => review_step(app, ui),
        Step::Installing => running_step(app, ui, "Creating the new instance…"),
        Step::Done => done_step(app, ui),
        Step::Failed(msg) => failed_step(app, ui, &msg),
    }
}

// ------------------------------------------------------------------ step 1

fn target_step(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    let Some(inst) = app.instances.iter().find(|i| i.name == app.mig.source).cloned() else {
        widgets::empty_state(ui, &p, "Instance not found", "It may have been renamed or deleted.");
        return;
    };
    widgets::card(&p).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(620.0));
        ui.label(RichText::new("From").small().color(p.weak));
        ui.horizontal(|ui| {
            super::instances::icon(app, ui, &inst, 32.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(&inst.name).strong().size(16.0));
                let loader = inst.loader.as_ref().map(|l| format!("{} {}", super::cap(&l.kind), l.version)).unwrap_or_else(|| "Vanilla".into());
                ui.label(RichText::new(format!("Minecraft {} · {loader} · {} mods", inst.mc_version, mod_count(app, &inst))).color(p.weak));
            });
        });
        ui.add_space(10.0);
        ui.separator();
        ui.add_space(6.0);
        ui.label(RichText::new("To").small().color(p.weak));
        let old_mc = app.mig.mc.clone();
        egui::Grid::new("mig-target").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
            ui.label("Minecraft version");
            if app.versions.is_empty() { ui.horizontal(|ui| { ui.spinner(); ui.label("loading versions…"); }); }
            else { let (r, s) = (app.versions.clone(), app.snapshots.clone()); super::version_combo(ui, "mig-ver", &mut app.mig.mc, &r, &s, &mut app.mig.snaps); }
            ui.end_row();
            ui.label("Mod loader");
            super::loader_combo(ui, "mig-loader", &mut app.mig.loader);
            ui.end_row();
            ui.label("New instance name");
            if ui.add(egui::TextEdit::singleline(&mut app.mig.name).desired_width(260.0)).changed() { app.mig.name_edited = true; }
            ui.end_row();
        });
        if app.mig.mc != old_mc && !app.mig.name_edited { app.mig.name = migrate::suggest_name(&app.paths, &app.mig.source, &app.mig.mc); }
        ui.add_space(6.0);
        if app.mig.loader.is_none() && inst.loader.is_some() {
            ui.label(RichText::new("⚠ Vanilla cannot load mods: the mods are not copied (everything else is).").color(p.warn));
        }
        if app.mig.mc == inst.mc_version && app.mig.loader.as_deref() == inst.loader.as_ref().map(|l| l.kind.as_str()) {
            ui.label(RichText::new("ℹ That is the same version and loader: use Duplicate for a plain copy.").color(p.weak));
        }
        let target = current_target(app);
        let problem = migrate::validate_target(&app.paths, &app.mig.source, &target);
        if let Some(pr) = &problem { ui.label(RichText::new(pr).color(p.danger)); }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if widgets::primary_if(ui, &p, "Next: review mods ›", problem.is_none()).clicked() { start_analyze(app, target); }
            if ui.button("Cancel").clicked() { app.inst.view = super::instances::View::List; }
        });
    });
}

fn mod_count(app: &App, inst: &stclient::instance::Instance) -> usize {
    std::fs::read_dir(inst.game_dir(&app.paths).join("mods")).map(|rd| rd.flatten().filter(|e| {
        let n = e.file_name().to_string_lossy().to_string();
        (n.ends_with(".jar") || n.ends_with(".jar.disabled")) && !stclient::social_mod::is_ours(&n)
    }).count()).unwrap_or(0)
}

fn current_target(app: &App) -> Target {
    Target { name: app.mig.name.trim().to_string(), mc: app.mig.mc.clone(), loader: app.mig.loader.clone() }
}

fn start_analyze(app: &mut App, target: Target) {
    app.mig.step = Step::Analyzing;
    app.mig.progress = Default::default();
    app.mig.cancel = Arc::new(AtomicBool::new(false));
    app.mig.picks.clear();
    app.mig.filter = None;
    let (paths, http, src) = (app.paths.clone(), app.http.clone(), app.mig.source.clone());
    let (progress, cancel) = (app.mig.progress.clone(), app.mig.cancel.clone());
    let cf = stclient::mods::cf_key(&app.paths);
    app.spawn(async move {
        let api = migrate::Modrinth::new(http).with_curseforge(cf);
        let r = migrate::analyze(&api, &paths, &src, target, &progress, &cancel).await;
        Msg::Apply(Box::new(move |a: &mut App| {
            match r {
                Ok(plan) => { a.mig.plan = Some(plan); a.mig.step = Step::Review; }
                Err(e) if migrate::is_cancelled(&e) => a.mig.step = Step::Target,
                Err(e) => a.mig.step = Step::Failed(format!("Could not look up the mods: {}", crate::friendly(&e))),
            }
        }))
    });
}

// ------------------------------------------------------------------ running

fn running_step(app: &mut App, ui: &mut egui::Ui, title: &str) {
    let p = app.p;
    let pr = app.mig.progress.lock().map(|g| g.clone()).unwrap_or_default();
    widgets::card(&p).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(620.0));
        ui.horizontal(|ui| { ui.spinner(); ui.label(RichText::new(title).strong()); });
        ui.add_space(6.0);
        ui.label(RichText::new(&pr.stage).color(p.weak));
        let frac = if pr.total > 0 { Some(pr.done as f32 / pr.total as f32) } else { None };
        widgets::progress(ui, &p, frac, 8.0);
        if pr.total > 0 { ui.label(RichText::new(format!("{} / {}", pr.done, pr.total)).small().color(p.weak)); }
        // live download progress from STClient's task registry (Minecraft, loader, mod files)
        for t in stclient::progress::snapshot().iter().take(3) {
            ui.add_space(4.0);
            ui.label(RichText::new(&t.label).small());
            widgets::progress(ui, &p, t.fraction(), 5.0);
        }
        ui.add_space(6.0);
        egui::ScrollArea::vertical().max_height(140.0).stick_to_bottom(true).show(ui, |ui| {
            for l in pr.log.iter().rev().take(40).rev() { ui.label(RichText::new(l).small().monospace().color(p.weak)); }
        });
        ui.add_space(6.0);
        let cancelling = app.mig.cancel.load(Ordering::SeqCst);
        if ui.add_enabled(!cancelling, egui::Button::new(if cancelling { "Cancelling…" } else { "Cancel" })).clicked() {
            app.mig.cancel.store(true, Ordering::SeqCst);
        }
    });
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
}

// ------------------------------------------------------------------ step 2

/// Applies a change to the plan in the background (dependencies may need looking up).
fn edit_plan(app: &mut App, change: impl FnOnce(&mut Plan) + Send + 'static, confirm: Option<(usize, Candidate)>) {
    let Some(mut plan) = app.mig.plan.clone() else { return };
    app.mig.busy = true;
    let http = app.http.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let cf = stclient::mods::cf_key(&app.paths);
    app.spawn(async move {
        let api = migrate::Modrinth::new(http).with_curseforge(cf);
        change(&mut plan);
        let r = async {
            match confirm {
                Some((i, c)) => migrate::confirm_project(&api, &mut plan, i, c, &cancel).await?,
                None => {
                    migrate::classify(&mut plan);
                    migrate::resolve_dependencies(&api, &mut plan, &cancel).await?;
                    migrate::classify(&mut plan);
                }
            }
            anyhow::Ok(plan)
        }.await;
        Msg::Apply(Box::new(move |a: &mut App| {
            a.mig.busy = false;
            match r {
                Ok(p) => a.mig.plan = Some(p),
                Err(e) => a.toast(ToastKind::Error, format!("Could not update the list: {}", crate::friendly(&e))),
            }
        }))
    });
}

fn review_step(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    let Some(plan) = app.mig.plan.clone() else { app.mig.step = Step::Target; return };
    let t = &plan.target;
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{} → {}", plan.source, t.name)).strong());
        ui.label(RichText::new(format!("Minecraft {} {} → {} {}", plan.source_mc, plan.source_loader.as_deref().map(super::cap).unwrap_or_else(|| "Vanilla".into()),
            t.mc, t.loader.as_deref().map(super::cap).unwrap_or_else(|| "Vanilla".into()))).color(p.weak));
    });
    for w in &plan.warnings { ui.label(RichText::new(format!("⚠ {w}")).color(p.warn)); }
    ui.add_space(6.0);
    // status filter chips
    ui.horizontal_wrapped(|ui| {
        let all = app.mig.filter.is_none();
        if ui.selectable_label(all, format!("All ({})", plan.entries.len())).clicked() { app.mig.filter = None; }
        for s in Status::ALL {
            let n = plan.count(s);
            if n == 0 { continue; }
            let on = app.mig.filter == Some(s);
            let r = ui.selectable_label(on, RichText::new(format!("{} ({n})", s.label())).color(status_color(&p, s)));
            if r.clicked() { app.mig.filter = if on { None } else { Some(s) }; }
        }
        if app.mig.busy { ui.spinner(); }
    });
    ui.add_space(6.0);
    if plan.entries.is_empty() {
        widgets::empty_state(ui, &p, "No mods to migrate", "Everything else (worlds, settings, packs) is still copied.");
    }
    let busy = app.mig.busy;
    let footer_h = 56.0;
    egui::ScrollArea::vertical().max_height((ui.available_height() - footer_h).max(120.0)).auto_shrink([false, false]).show(ui, |ui| {
        for (i, e) in plan.entries.iter().enumerate() {
            if app.mig.filter.is_some_and(|f| f != e.status) { continue; }
            let color = status_color(&p, e.status);
            widgets::card(&p).inner_margin(8.0).stroke(egui::Stroke::new(1.0f32, color.gamma_multiply(0.35))).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let mut inc = e.include;
                    let can = e.installable() && !busy;
                    if ui.add_enabled(can, egui::Checkbox::without_text(&mut inc)).on_hover_text(if e.installable() { "Include in the new instance" } else { "Nothing to download for this one" }).changed() {
                        edit_plan(app, move |pl| { pl.entries[i].include = inc; pl.entries[i].user_set = true; }, None);
                    }
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&e.name).strong());
                            if e.certain() && e.title() != e.name { ui.label(RichText::new(format!("({})", e.title())).color(p.weak)); }
                            if e.disabled { ui.label(RichText::new("disabled").small().color(p.weak)); }
                        });
                        let from = if e.orig_version.is_empty() { if e.file.is_empty() { "not installed".into() } else { e.file.clone() } } else { e.orig_version.clone() };
                        let to = e.chosen_version().map(|v| v.version_number.clone()).unwrap_or_else(|| "—".into());
                        ui.label(RichText::new(format!("{from} → {to}")).small().color(p.weak));
                        if !e.note.is_empty() { ui.label(RichText::new(&e.note).small().color(if e.status == Status::Conflict { p.danger } else { p.weak })); }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        pill(ui, e.status.label(), color);
                        let dl = match e.chosen_version() {
                            Some(v) if e.include => format!("↓ {}", if v.size > 0 { super::fmt_size(v.size) } else { v.filename.clone() }),
                            Some(_) => "not downloaded".into(),
                            None => String::new(),
                        };
                        if !dl.is_empty() { ui.label(RichText::new(dl).small().color(p.weak)); }
                        // another version
                        if e.certain() && e.versions.len() > 1 {
                            let cur = e.chosen.unwrap_or(0);
                            let mut pick = cur;
                            egui::ComboBox::from_id_salt(("mig-v", i)).width(150.0).selected_text(e.versions[cur].version_number.clone()).show_ui(ui, |ui| {
                                for (vi, v) in e.versions.iter().enumerate() {
                                    let tag = if v.version_type == "release" { String::new() } else { format!(" ({})", v.version_type) };
                                    ui.selectable_value(&mut pick, vi, format!("{}{tag}", v.version_number));
                                }
                            });
                            if pick != cur && !busy {
                                edit_plan(app, move |pl| { let en = &mut pl.entries[i]; en.chosen = Some(pick); en.include = true; en.user_set = true; }, None);
                            }
                        }
                    });
                });
                // uncertain: the user picks the project
                if !e.certain() && !e.candidates.is_empty() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Is this").small());
                        let mut pick = *app.mig.picks.get(&i).unwrap_or(&0);
                        egui::ComboBox::from_id_salt(("mig-c", i)).width(260.0).selected_text(cand_label(&e.candidates[pick.min(e.candidates.len() - 1)])).show_ui(ui, |ui| {
                            for (ci, c) in e.candidates.iter().enumerate() { ui.selectable_value(&mut pick, ci, cand_label(c)); }
                        });
                        app.mig.picks.insert(i, pick);
                        if ui.add_enabled(!busy, egui::Button::new("✔ Yes, use it")).clicked() {
                            let c = e.candidates[pick.min(e.candidates.len() - 1)].clone();
                            edit_plan(app, |_| {}, Some((i, c)));
                        }
                        if let Some(c) = e.candidates.get(pick) {
                            if migrate::is_cf(&c.project_id) {
                                if !c.slug.is_empty() && ui.small_button("Open on CurseForge").clicked() { super::open_url(&format!("https://www.curseforge.com/minecraft/mc-mods/{}", c.slug)); }
                            } else if ui.small_button("Open on Modrinth").clicked() { super::open_url(&format!("https://modrinth.com/mod/{}", if c.slug.is_empty() { &c.project_id } else { &c.slug })); }
                        }
                    });
                }
            });
            ui.add_space(4.0);
        }
    });
    ui.add_space(6.0);
    let selected = plan.selected().count();
    ui.horizontal(|ui| {
        if ui.add_enabled(!busy, egui::Button::new("‹ Back")).clicked() { app.mig.step = Step::Target; }
        let label = format!("Create '{}' with {selected} mods", plan.target.name);
        if widgets::primary_if(ui, &p, label, !busy).clicked() { start_install(app); }
        let manual = plan.count(Status::Manual);
        if manual > 0 { ui.label(RichText::new(format!("{manual} need your choice; unconfirmed ones are skipped")).small().color(p.warn)); }
    });
}

fn cand_label(c: &Candidate) -> String {
    format!("{}{}", c.title, if c.downloads > 0 { format!(" · {} downloads", stclient::mods::fmt_count(c.downloads)) } else { String::new() })
}

fn start_install(app: &mut App) {
    let Some(plan) = app.mig.plan.clone() else { return };
    if let Some(problem) = migrate::validate_target(&app.paths, &plan.source, &plan.target) { app.toast(ToastKind::Error, problem); return; }
    app.mig.step = Step::Installing;
    app.mig.progress = Default::default();
    app.mig.cancel = Arc::new(AtomicBool::new(false));
    let (paths, http) = (app.paths.clone(), app.http.clone());
    let (progress, cancel) = (app.mig.progress.clone(), app.mig.cancel.clone());
    app.spawn(async move {
        let backend = migrate::RealBackend { http };
        let r = migrate::execute(&backend, &paths, &plan, &progress, &cancel).await;
        Msg::Apply(Box::new(move |a: &mut App| {
            match r {
                Ok(report) => {
                    a.refresh();
                    a.log(format!("Migrated '{}' to '{}' ({} mods)", report.source, report.name, report.migrated));
                    a.toast(ToastKind::Success, format!("Created '{}'", report.name));
                    a.mig.report = Some(report);
                    a.mig.step = Step::Done;
                }
                Err(e) if migrate::is_cancelled(&e) => { a.toast(ToastKind::Info, "Migration cancelled; nothing was created"); a.mig.step = Step::Review; }
                Err(e) => a.mig.step = Step::Failed(format!("{}. Nothing was created and '{}' is unchanged.", crate::friendly(&e), a.mig.source)),
            }
        }))
    });
}

// ------------------------------------------------------------------ step 4

fn done_step(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    let Some(r) = app.mig.report.clone() else { app.mig.step = Step::Target; return };
    widgets::card(&p).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(640.0));
        ui.label(RichText::new(format!("✔ '{}' is ready", r.name)).size(18.0).strong().color(p.ok));
        ui.label(RichText::new(format!("Minecraft {} · {}", r.mc, r.loader.as_deref().map(super::cap).unwrap_or_else(|| "Vanilla".into()))).color(p.weak));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            for (n, label, c) in [(r.migrated, "migrated", p.ok), (r.dependencies, "dependencies", p.secondary), (r.unavailable, "unavailable", p.weak), (r.skipped, "skipped", p.warn), (r.failed, "failed", p.danger)] {
                widgets::card(&p).inner_margin(10.0).show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(n.to_string()).size(22.0).strong().color(c));
                        ui.label(RichText::new(label).small().color(p.weak));
                    });
                });
            }
        });
        for w in &r.warnings { ui.label(RichText::new(format!("⚠ {w}")).color(p.warn)); }
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            let name = r.name.clone();
            if widgets::primary(ui, &p, "Open new instance").clicked() { super::instances::open_details(app, &name); }
            if ui.add_enabled(app.playing.is_none(), egui::Button::new("▶ Launch new instance")).clicked() { super::instances::launch(app, name.clone()); }
            if ui.button(if app.mig.show_report { "Hide migration report" } else { "View migration report" }).clicked() { app.mig.show_report = !app.mig.show_report; }
            let src = r.source.clone();
            if ui.button("Open original instance").clicked() { super::instances::open_details(app, &src); }
        });
    });
    if app.mig.show_report {
        ui.add_space(8.0);
        let text = std::fs::read_to_string(&r.report_path).unwrap_or_else(|_| migrate::report_text(&r));
        widgets::card(&p).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Migration report").strong());
                if ui.small_button("📋 Copy").clicked() { ui.ctx().copy_text(text.clone()); }
                if ui.small_button("📁 Show file").clicked() { if let Some(d) = r.report_path.parent() { super::open_folder(d); } }
            });
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| { ui.label(RichText::new(&text).monospace().small()); });
        });
    }
}

fn failed_step(app: &mut App, ui: &mut egui::Ui, msg: &str) {
    let p = app.p;
    widgets::card(&p).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(620.0));
        ui.label(RichText::new("The migration did not finish").strong().color(p.danger));
        ui.label(msg);
        let log = app.mig.progress.lock().map(|g| g.log.clone()).unwrap_or_default();
        if !log.is_empty() {
            egui::CollapsingHeader::new("Details").show(ui, |ui| { for l in &log { ui.label(RichText::new(l).small().monospace()); } });
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if app.mig.plan.is_some() && widgets::primary(ui, &p, "Back to review").clicked() { app.mig.step = Step::Review; }
            if ui.button("Start over").clicked() { app.mig.step = Step::Target; }
            if ui.button("Close").clicked() { app.inst.view = super::instances::View::List; }
        });
    });
}
