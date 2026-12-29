//! Instances: cards with banners/icons, context menu, details, create and import.
use crate::{art, widgets, App, Msg, Section};
use eframe::egui::{self, RichText};
use stclient::{backup, importer, instance::Instance, loader::{self, LoaderKind}, mods};
use widgets::ToastKind;

#[derive(PartialEq, Clone, Default, Debug)]
pub enum View { #[default] List, Details(String), Create, Import, /** Copy to New Version wizard for this instance */ Migrate(String) }

#[derive(PartialEq, Clone, Copy, Default, Debug)]
pub enum DetailTab { #[default] Overview, Mods, ResourcePacks, Shaders, Worlds, Backups, Settings }

#[derive(Default)]
pub struct State {
    pub view: View,
    pub search: String,
    // create
    pub new_name: String,
    pub new_version: String,
    pub new_loader: Option<String>,
    pub new_icon: Option<String>,
    pub snaps: bool,
    pub creating: bool,
    // dialogs
    pub rename: Option<(String, String)>,
    pub icon_for: Option<String>,
    // details
    pub tab: DetailTab,
    /// Update check of the open instance: (instance, updates); None while not checked.
    pub updates: Option<(String, Vec<mods::Update>)>,
    pub checking_updates: bool,
    pub updating: std::collections::HashSet<String>,
    pub backup_note: String,
    pub backing_up: bool,
    pub ram: u32,
    pub java: String,
    pub jvm: String,
    pub settings_for: String,
    pub loader_pick: Option<String>,
    // import
    pub scanning: bool,
    pub scanned: Option<Vec<importer::Detected>>,
    pub picks: Vec<(usize, usize)>,
    pub versions: std::collections::HashMap<(usize, usize), String>,
    pub importing: bool,
}

/// Starts the game. Works offline (local account or cached Microsoft identity).
pub fn launch(app: &mut App, name: String) { super::game::launch(app, name, None); }

/// Red Kill button: asks first, then stops the running game.
pub fn confirm_kill(app: &mut App) {
    let Some(name) = app.playing.clone() else { return };
    app.ask(format!("Kill {name}?"), "The game is closed immediately. Anything not saved in the game (e.g. the last minutes of a world) can be lost.", "Kill", true, None, |app, _| {
        if let Some(k) = &app.kill_game { k.store(true, std::sync::atomic::Ordering::SeqCst); }
    });
}

/// Icon widget for an instance (custom choice, or derived from the loader).
pub fn icon(app: &mut App, ui: &mut egui::Ui, inst: &Instance, size: f32) {
    let id = inst.icon.clone().unwrap_or_else(|| art::default_icon(inst.loader.as_ref().map(|l| l.kind.as_str())).to_string());
    match app.art.icon(&app.ctx, &id) {
        Some(t) => { ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(size, size))); }
        None => { ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover()); }
    }
}

pub fn open_import(app: &mut App) {
    app.inst.view = View::Import;
    if app.inst.scanned.is_none() && !app.inst.scanning { start_scan(app); }
}

fn start_scan(app: &mut App) {
    app.inst.scanning = true;
    app.inst.picks.clear();
    let p = app.paths.clone();
    app.spawn(async move {
        let found = tokio::task::spawn_blocking(move || importer::scan(&p)).await.unwrap_or_default();
        Msg::Apply(Box::new(move |a: &mut App| { a.inst.scanning = false; a.inst.scanned = Some(found); }))
    });
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    match app.inst.view.clone() {
        View::List => list(app, ui),
        View::Details(n) => details(app, ui, &n),
        View::Create => create(app, ui),
        View::Import => import(app, ui),
        View::Migrate(n) => super::migrate::show(app, ui, &n),
    }
    dialogs(app, ui.ctx());
}

fn list(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    super::header(ui, &p, "Instances", &format!("{} installed", app.instances.len()), |ui| {
        if widgets::primary(ui, &p, "+ New instance").clicked() { app.inst.view = View::Create; }
        if ui.button("Import").on_hover_text("From other launchers, a folder, or a ZIP").clicked() { open_import(app); }
        ui.add(egui::TextEdit::singleline(&mut app.inst.search).hint_text("🔍 search").desired_width(160.0));
    });
    let q = app.inst.search.to_lowercase();
    let list: Vec<Instance> = app.instances.iter().filter(|i| q.is_empty() || i.name.to_lowercase().contains(&q)).cloned().collect();
    if app.instances.is_empty() {
        widgets::empty_state(ui, &p, "No instances yet", "Create one, import from another launcher, or install one from the Library.");
        return;
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let w = ui.available_width();
        let cols = ((w / 300.0).floor() as usize).clamp(1, 5);
        let card_w = (w - (cols as f32 - 1.0) * 12.0) / cols as f32;
        for row in list.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for inst in row { card(app, ui, inst, card_w); }
            });
            ui.add_space(12.0);
        }
    });
}

fn card(app: &mut App, ui: &mut egui::Ui, inst: &Instance, w: f32) {
    let p = app.p;
    let h = 210.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click());
    let hover = ui.ctx().animate_bool_with_time(resp.id.with("hov"), resp.hovered(), 0.15);
    let lift = hover * 3.0;
    let r = rect.translate(egui::vec2(0.0, -lift));
    let painter = ui.painter();
    painter.rect(r, 12.0, p.card, egui::Stroke::new(1.0f32, if hover > 0.0 { p.primary.gamma_multiply(0.4 + 0.6 * hover) } else { p.border }));
    let banner_rect = egui::Rect::from_min_size(r.min, egui::vec2(r.width(), 112.0));
    let tex = super::home::custom_banner(app, inst).unwrap_or_else(|| app.banner_for(&inst.mc_version, inst.loader.as_ref().map(|l| l.kind.as_str())));
    let painter = ui.painter();
    painter.add(egui::epaint::RectShape {
        rect: banner_rect, rounding: egui::Rounding { nw: 12.0, ne: 12.0, sw: 0.0, se: 0.0 }, fill: egui::Color32::WHITE,
        stroke: egui::Stroke::NONE, blur_width: 0.0, fill_texture_id: tex.id(), uv: cover_uv(tex.size_vec2(), banner_rect.size()),
    });
    // icon overlapping the banner
    let icon_r = egui::Rect::from_min_size(egui::pos2(r.left() + 14.0, banner_rect.bottom() - 24.0), egui::vec2(48.0, 48.0));
    painter.rect_filled(icon_r.expand(3.0), 8.0, p.card);
    let iid = inst.icon.clone().unwrap_or_else(|| art::default_icon(inst.loader.as_ref().map(|l| l.kind.as_str())).to_string());
    if let Some(t) = app.art.icon(&app.ctx, &iid) { painter.image(t.id(), icon_r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE); }
    let painter = ui.painter();
    let running = app.playing.as_deref() == Some(&inst.name);
    let status = if running { ("• Running", p.ok) } else if app.settings.selected_instance.as_deref() == Some(&inst.name) { ("★ Selected", p.primary) } else { ("", p.weak) };
    painter.text(egui::pos2(r.left() + 72.0, banner_rect.bottom() + 12.0), egui::Align2::LEFT_CENTER, status.0, egui::FontId::proportional(12.0), status.1);
    let name: String = if inst.name.chars().count() > 30 { inst.name.chars().take(29).collect::<String>() + "…" } else { inst.name.clone() };
    painter.text(egui::pos2(r.left() + 14.0, r.top() + 150.0), egui::Align2::LEFT_CENTER, name, egui::FontId::proportional(16.0), p.text);
    let loader = inst.loader.as_ref().map(|l| super::cap(&l.kind)).unwrap_or_else(|| "Vanilla".into());
    painter.text(egui::pos2(r.left() + 14.0, r.top() + 172.0), egui::Align2::LEFT_CENTER, format!("Minecraft {} · {loader}", inst.mc_version), egui::FontId::proportional(13.0), p.weak);
    painter.text(egui::pos2(r.left() + 14.0, r.top() + 191.0), egui::Align2::LEFT_CENTER, super::fmt_playtime(inst.playtime_secs), egui::FontId::proportional(12.0), p.weak);

    // three-dot button and play button (their own hit areas, on top of the card)
    let dots = egui::Rect::from_min_size(egui::pos2(r.right() - 36.0, r.top() + 8.0), egui::vec2(28.0, 24.0));
    let dr = ui.interact(dots, resp.id.with("dots"), egui::Sense::click());
    painter.rect_filled(dots, 6.0, egui::Color32::from_black_alpha(if dr.hovered() { 160 } else { 100 }));
    widgets::paint_dots(painter, dots.center(), egui::Color32::WHITE, 18.0);
    let play = egui::Rect::from_min_size(egui::pos2(r.right() - 82.0, r.bottom() - 46.0), egui::vec2(68.0, 32.0));
    let pr = ui.interact(play, resp.id.with("play"), egui::Sense::click());
    if hover > 0.01 || running {
        let a = if running { 1.0 } else { hover };
        painter.rect_filled(play, 6.0, p.primary.gamma_multiply(a * if pr.hovered() { 1.0 } else { 0.9 }));
        painter.text(play.center(), egui::Align2::CENTER_CENTER, if running { "Running" } else { "▶ Play" }, egui::FontId::proportional(13.5), egui::Color32::WHITE.gamma_multiply(a));
    }
    if pr.clicked() && !running { launch(app, inst.name.clone()); return; }

    let menu_id = resp.id.with("menu");
    // a click on the card opens its details; while a menu is open, that click only closes the menu
    widgets::test_hook(ui, "card", &resp);
    widgets::test_hook(ui, "card-dots", &dr);
    if resp.clicked() && !ui.memory(|m| m.any_popup_open()) && !resp.context_menu_opened() { open_details(app, &inst.name); return; }
    if dr.clicked() { ui.memory_mut(|m| m.toggle_popup(menu_id)); }
    // the three-dot popup and the right-click menu share the same entries
    egui::popup::popup_below_widget(ui, menu_id, &dr, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_min_width(190.0);
        menu_entries(app, ui, inst);
    });
    resp.context_menu(|ui| menu_entries(app, ui, inst));
}

fn cover_uv(tex: egui::Vec2, size: egui::Vec2) -> egui::Rect {
    let scale = (size.x / tex.x).max(size.y / tex.y);
    let (uw, uh) = (size.x / (tex.x * scale), size.y / (tex.y * scale));
    egui::Rect::from_min_max(egui::pos2((1.0 - uw) / 2.0, (1.0 - uh) / 2.0), egui::pos2((1.0 + uw) / 2.0, (1.0 + uh) / 2.0))
}

fn menu_entries(app: &mut App, ui: &mut egui::Ui, inst: &Instance) {
    ui.style_mut().visuals.button_frame = false;
    let n = inst.name.clone();
    if ui.add_enabled(app.playing.is_none(), egui::Button::new("▶  Play")).clicked() { launch(app, n.clone()); ui.close_menu(); }
    if ui.button("ℹ  Open details").clicked() { open_details(app, &n); ui.close_menu(); }
    if ui.button("★  Select").clicked() { app.settings.selected_instance = Some(n.clone()); app.save_settings(); ui.close_menu(); }
    ui.separator();
    if ui.button("✏  Rename").clicked() { app.inst.rename = Some((n.clone(), n.clone())); ui.close_menu(); }
    if ui.button("📋  Duplicate").clicked() {
        let dst = Instance::unique_name(&app.paths, &format!("{n} copy"));
        let p = app.paths.clone();
        let (n2, d2) = (n.clone(), dst.clone());
        app.run("Duplicate", async move { tokio::task::spawn_blocking(move || Instance::duplicate(&p, &n2, &d2)).await? }, move |a, _| { a.refresh(); a.toast(ToastKind::Success, format!("Created '{dst}'")); });
        ui.close_menu();
    }
    if ui.button("⇪  Copy to New Version").on_hover_text("A separate copy for another Minecraft version or loader, with mods updated from Modrinth").clicked() { super::migrate::open(app, &n); ui.close_menu(); }
    if ui.button("📦  Export as ZIP").clicked() { export(app, &n); ui.close_menu(); }
    if ui.button("💾  Back up now").clicked() { make_backup(app, &n, String::new()); ui.close_menu(); }
    if ui.button("🖼  Change banner").clicked() { change_banner(app, &n); ui.close_menu(); }
    if inst.banner_path(&app.paths).is_some() && ui.button("↺  Use generated banner").clicked() {
        match Instance::clear_banner(&app.paths, &n) { Ok(()) => app.refresh(), Err(e) => app.toast(ToastKind::Error, format!("{e:#}")) }
        ui.close_menu();
    }
    if ui.button("🎨  Change icon").clicked() { app.inst.icon_for = Some(n.clone()); ui.close_menu(); }
    if ui.button("📁  Open folder").clicked() { super::open_folder(&Instance::dir(&app.paths, &n).join("game")); ui.close_menu(); }
    ui.separator();
    if ui.button(RichText::new("🗑  Delete").color(app.p.danger)).clicked() {
        ui.close_menu();
        let n2 = n.clone();
        app.ask(format!("Delete {n}?"), format!("This permanently deletes the instance '{n}' including its worlds, mods and settings. This cannot be undone."),
            "Delete", true, None, move |a, _| {
                match Instance::delete(&a.paths, &n2) {
                    Ok(()) => { a.refresh(); if a.inst.view == View::Details(n2.clone()) { a.inst.view = View::List; } a.toast(ToastKind::Success, format!("Deleted '{n2}'")); }
                    Err(e) => a.toast(ToastKind::Error, format!("Could not delete: {e:#}")),
                }
            });
    }
}

fn export(app: &mut App, name: &str) {
    let Some(out) = rfd::FileDialog::new().set_file_name(format!("{name}.zip")).add_filter("ZIP", &["zip"]).save_file() else { return };
    let (p, n) = (app.paths.clone(), name.to_string());
    let shown = out.display().to_string();
    app.run("Export", async move { tokio::task::spawn_blocking(move || Instance::export_zip(&p, &n, &out)).await? },
        move |a, bytes| a.toast(ToastKind::Success, format!("Exported ({}) to {shown}", super::fmt_size(bytes))));
}

fn change_banner(app: &mut App, name: &str) {
    let Some(f) = rfd::FileDialog::new().add_filter("Image", &["png", "jpg", "jpeg"]).pick_file() else { return };
    match Instance::set_banner(&app.paths, name, &f) {
        Ok(()) => { app.refresh(); app.toast(ToastKind::Success, "Banner updated"); }
        Err(e) => app.toast(ToastKind::Error, format!("{e:#}")),
    }
}

pub fn open_details(app: &mut App, name: &str) {
    if let Some(i) = app.instances.iter().find(|i| i.name == name) {
        app.inst.ram = i.max_ram_mb;
        app.inst.java = i.java_path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        app.inst.jvm = i.jvm_args.join(" ");
        app.inst.settings_for = name.to_string();
        app.inst.loader_pick = i.loader.as_ref().map(|l| l.kind.clone());
    }
    // modded instances open on their Mods list
    let modded = app.instances.iter().find(|i| i.name == name).map_or(false, |i| i.loader.is_some());
    app.inst.tab = if modded { DetailTab::Mods } else { DetailTab::Overview };
    app.inst.view = View::Details(name.to_string());
    if modded { check_updates(app, name); }
}

fn details(app: &mut App, ui: &mut egui::Ui, name: &str) {
    let p = app.p;
    let Some(inst) = app.instances.iter().find(|i| i.name == name).cloned() else { app.inst.view = View::List; return };
    if app.inst.settings_for != inst.name { open_details(app, name); }
    ui.horizontal(|ui| {
        if ui.button("‹ Instances").clicked() { app.inst.view = View::List; }
    });
    ui.add_space(6.0);
    // banner header
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 120.0), egui::Sense::hover());
    let tex = super::home::custom_banner(app, &inst).unwrap_or_else(|| app.banner_for(&inst.mc_version, inst.loader.as_ref().map(|l| l.kind.as_str())));
    art::paint_cover(ui.painter(), rect, &tex, 12.0, egui::Color32::from_gray(150));
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(16.0)).layout(egui::Layout::left_to_right(egui::Align::Center)));
    icon(app, &mut c, &inst, 64.0);
    c.vertical(|ui| {
        ui.label(RichText::new(&inst.name).size(24.0).strong().color(egui::Color32::WHITE));
        let l = inst.loader.as_ref().map(|l| format!("{} {}", super::cap(&l.kind), l.version)).unwrap_or_else(|| "Vanilla".into());
        ui.label(RichText::new(format!("Minecraft {} · {l} · {}", inst.mc_version, super::fmt_playtime(inst.playtime_secs))).color(egui::Color32::from_gray(230)));
    });
    c.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if app.playing.as_deref() == Some(&inst.name) { if widgets::danger(ui, &p, "■ Kill").clicked() { confirm_kill(app); } }
        else if widgets::primary_if(ui, &p, "▶ Play", app.playing.is_none()).clicked() { launch(app, inst.name.clone()); }
        widgets::dots_menu(ui, |ui| menu_entries(app, ui, &inst));
    });
    ui.add_space(8.0);

    let n_mods = mods::list_installed(&app.paths, &inst, mods::Kind::Mod).len();
    let n_upd = updates_for(app, &inst.name).len();
    let mods_label = if n_upd > 0 { format!("Mods ({n_mods}) · {n_upd} ⬆") } else { format!("Mods ({n_mods})") };
    let tabs = [(DetailTab::Mods, mods_label), (DetailTab::Overview, "Overview".into()), (DetailTab::ResourcePacks, "Resource packs".into()),
        (DetailTab::Shaders, "Shaders".into()), (DetailTab::Worlds, "Worlds & files".into()), (DetailTab::Backups, "Backups".into()), (DetailTab::Settings, "Settings".into())];
    super::library::update_offer(app, ui, &inst);
    if let Some(t) = app.section_tabs(ui, "inst-detail", app.inst.tab, &tabs) { app.inst.tab = t; }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match app.inst.tab {
        DetailTab::Overview => overview(app, ui, &inst),
        DetailTab::Mods => content_list(app, ui, &inst, mods::Kind::Mod),
        DetailTab::ResourcePacks => content_list(app, ui, &inst, mods::Kind::Resourcepack),
        DetailTab::Shaders => content_list(app, ui, &inst, mods::Kind::Shader),
        DetailTab::Worlds => files(app, ui, &inst),
        DetailTab::Backups => backups(app, ui, &inst),
        DetailTab::Settings => inst_settings(app, ui, &inst),
    });
}

/// Entries in a folder; the STClient Social mod (added by the launcher at launch) is not counted.
fn count_dir(p: &std::path::Path) -> usize {
    std::fs::read_dir(p).map(|r| r.flatten().filter(|e| !e.file_name().to_str().is_some_and(stclient::social_mod::is_ours)).count()).unwrap_or(0)
}

fn overview(app: &mut App, ui: &mut egui::Ui, inst: &Instance) {
    let p = app.p;
    let g = inst.game_dir(&app.paths);
    ui.horizontal_wrapped(|ui| {
        for (label, n) in [("Mods", count_dir(&g.join("mods"))), ("Resource packs", count_dir(&g.join("resourcepacks"))), ("Shaders", count_dir(&g.join("shaderpacks"))), ("Worlds", count_dir(&g.join("saves"))), ("Screenshots", count_dir(&g.join("screenshots")))] {
            widgets::fit(ui, 150.0);
            widgets::card(&p).inner_margin(12.0).show(ui, |ui| {
                ui.set_min_width(110.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(n.to_string()).size(22.0).strong());
                    ui.label(RichText::new(label).color(p.weak));
                });
            });
        }
    });
    ui.add_space(8.0);
    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::Grid::new("inst-ov").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
            ui.label(RichText::new("Minecraft").color(p.weak)); ui.label(&inst.mc_version); ui.end_row();
            ui.label(RichText::new("Loader").color(p.weak));
            ui.label(inst.loader.as_ref().map(|l| format!("{} {}", super::cap(&l.kind), l.version)).unwrap_or_else(|| "Vanilla".into())); ui.end_row();
            ui.label(RichText::new("Memory").color(p.weak)); ui.label(format!("{} MB", inst.max_ram_mb)); ui.end_row();
            if let Some(f) = &inst.imported_from { ui.label(RichText::new("Imported from").color(p.weak)); ui.label(f); ui.end_row(); }
            if inst.library_id.is_some() { ui.label(RichText::new("Source").color(p.weak)); ui.label("Community Library"); ui.end_row(); }
        });
        // the folder path can be long: its own row, cut with "…" (full path on hover)
        ui.horizontal(|ui| {
            ui.label(RichText::new("Folder").color(p.weak));
            ui.add_space(14.0);
            let path = g.display().to_string();
            let r = ui.add(egui::Label::new(RichText::new(&path).color(p.primary)).truncate().sense(egui::Sense::click()))
                .on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(&path);
            if r.clicked() { super::open_folder(&g); }
        });
    });
    ui.add_space(8.0);
    ui.label(RichText::new("Jump back in").strong().size(16.0));
    ui.add_space(4.0);
    super::game::recents(app, ui, inst, 8);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button("🔌 Find mods for this instance").clicked() {
            app.content.target = Some(inst.name.clone());
            app.content.dirty = true;
            app.go(Section::Content);
        }
        if app.is_creator() && ui.button("📚 Publish to the Library").clicked() {
            app.lib.start_create(Some(inst), false);
            app.go(Section::Library);
        }
    });
}

fn content_list(app: &mut App, ui: &mut egui::Ui, inst: &Instance, kind: mods::Kind) {
    let p = app.p;
    let dir = inst.game_dir(&app.paths).join(kind.folder());
    let files = mods::list_installed(&app.paths, inst, kind);
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{} {}", files.len(), kind.label().to_lowercase())).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("📁 Open folder").clicked() { super::open_folder(&dir); }
            if ui.button("➕ Add files…").clicked() {
                if let Some(fs) = rfd::FileDialog::new().pick_files() {
                    let mut n = 0;
                    for f in fs {
                        let Some(fname) = f.file_name() else { continue };
                        if std::fs::create_dir_all(&dir).and_then(|_| std::fs::copy(&f, dir.join(fname))).is_ok() { n += 1; }
                    }
                    app.toast(ToastKind::Success, format!("Added {n} file(s)"));
                }
            }
            if ui.button("🔍 Browse").clicked() {
                app.content.target = Some(inst.name.clone());
                app.content.tab = if kind == mods::Kind::Mod { super::content::Tab::Mods } else { super::content::Tab::ResourcePacks };
                app.content.dirty = true;
                app.go(Section::Content);
            }
        });
    });
    let ups = updates_for(app, &inst.name);
    let mine: Vec<mods::Update> = ups.iter().filter(|u| mods::Kind::ALL.iter().any(|k| *k == kind) && u.kind == kind.slug()).cloned().collect();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if app.inst.checking_updates { ui.spinner(); ui.label(RichText::new("Checking for updates…").color(p.weak)); }
        else if !mine.is_empty() {
            let busy = !app.inst.updating.is_empty();
            if widgets::primary_if(ui, &p, &format!("⬆ Update All ({})", mine.len()), !busy && app.playing.as_deref() != Some(&inst.name)).clicked() {
                for u in mine.clone() { update_one(app, &inst.name, u); }
            }
            ui.label(RichText::new(format!("Updates for Minecraft {} only; the instance stays on {}.", inst.mc_version, inst.mc_version)).small().color(p.weak));
        } else if app.inst.updates.as_ref().map_or(false, |(n, _)| n == &inst.name) {
            ui.label(RichText::new("✔ Everything is up to date").color(p.ok));
        }
        if !app.inst.checking_updates && ui.small_button("⟳ Check for updates").clicked() { check_updates(app, &inst.name); }
    });
    ui.add_space(4.0);
    if files.is_empty() { widgets::empty_state(ui, &p, "Nothing installed", "Browse Content to add some."); return; }
    for f in files {
        let enabled = !f.ends_with(".disabled");
        let tracked = inst.installed.iter().enumerate().find(|(_, m)| m.name == f || format!("{}.disabled", m.name) == f);
        widgets::subtle(&p).inner_margin(8.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let title = tracked.map(|(_, m)| if m.title.is_empty() { f.clone() } else { m.title.clone() }).unwrap_or_else(|| f.clone());
                ui.label(RichText::new(title).strong().color(if enabled { p.text } else { p.weak }));
                if let Some((_, m)) = tracked { ui.label(RichText::new(format!("{} {}", super::cap(&m.source), m.version)).small().color(p.weak)); }
                let upd = tracked.and_then(|(_, m)| mine.iter().find(|u| u.id == m.id && u.source == m.source).cloned());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(u) = upd.clone() {
                        if app.inst.updating.contains(&u.id) { ui.spinner(); }
                        else if ui.small_button(format!("⬆ {}", u.to)).on_hover_text(format!("Update from {} to {}", u.from, u.to)).clicked() { update_one(app, &inst.name, u); }
                    }
                    if ui.small_button("🗑").on_hover_text("Remove").clicked() {
                        let (path, f2, name, idx) = (dir.join(&f), f.clone(), inst.name.clone(), tracked.map(|(i, _)| i));
                        app.ask(format!("Remove {f}?"), "The file is deleted from this instance.", "Remove", true, None, move |a, _| {
                            if let Err(e) = std::fs::remove_file(&path) { a.toast(ToastKind::Error, format!("{e}")); return; }
                            if let (Some(i), Ok(mut inst)) = (idx, Instance::load(&a.paths, &name)) { inst.installed.remove(i); let _ = inst.save(&a.paths); }
                            a.refresh();
                            a.toast(ToastKind::Success, format!("Removed {f2}"));
                        });
                    }
                    if kind == mods::Kind::Mod {
                        let mut on = enabled;
                        if ui.checkbox(&mut on, "").on_hover_text("Enabled").changed() {
                            let (from, to) = if on { (dir.join(&f), dir.join(f.trim_end_matches(".disabled"))) } else { (dir.join(&f), dir.join(format!("{f}.disabled"))) };
                            let r = match tracked { Some((i, _)) => Instance::set_mod_enabled(&app.paths, &inst.name, i, on), None => std::fs::rename(&from, &to).map_err(Into::into) };
                            if let Err(e) = r { app.toast(ToastKind::Error, format!("{e:#}")); }
                            app.refresh();
                        }
                    }
                });
            });
        });
        ui.add_space(3.0);
    }
}

fn files(app: &mut App, ui: &mut egui::Ui, inst: &Instance) {
    let p = app.p;
    let g = inst.game_dir(&app.paths);
    ui.label(RichText::new("Worlds").strong());
    let mut worlds: Vec<String> = std::fs::read_dir(g.join("saves")).map(|r| r.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    worlds.sort();
    if worlds.is_empty() { ui.label(RichText::new("No worlds yet.").color(p.weak)); }
    for w in worlds { ui.horizontal(|ui| { ui.label(format!("🌍 {w}")); if ui.small_button("open").clicked() { super::open_folder(&g.join("saves").join(&w)); } }); }
    ui.add_space(10.0);
    ui.label(RichText::new("Folders").strong());
    ui.horizontal_wrapped(|ui| {
        for f in ["config", "screenshots", "saves", "resourcepacks", "shaderpacks", "mods", "logs"] {
            if ui.button(format!("📁 {f}")).clicked() { super::open_folder(&g.join(f)); }
        }
        if ui.button("📁 game folder").clicked() { super::open_folder(&g); }
    });
}

fn inst_settings(app: &mut App, ui: &mut egui::Ui, inst: &Instance) {
    let p = app.p;
    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Memory").strong());
        ui.add(egui::Slider::new(&mut app.inst.ram, 1024..=32768).step_by(512.0).suffix(" MB"));
        ui.add_space(6.0);
        ui.label(RichText::new("Java").strong());
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut app.inst.java).hint_text("automatic").desired_width(360.0));
            if ui.button("Browse…").clicked() { if let Some(f) = rfd::FileDialog::new().pick_file() { app.inst.java = f.display().to_string(); } }
        });
        ui.label(RichText::new("JVM arguments").strong());
        ui.add(egui::TextEdit::singleline(&mut app.inst.jvm).hint_text("-XX:+UseG1GC …").desired_width(f32::INFINITY));
        ui.add_space(6.0);
        if widgets::primary(ui, &p, "Save settings").clicked() {
            match Instance::load(&app.paths, &inst.name) {
                Ok(mut i) => {
                    i.max_ram_mb = app.inst.ram;
                    i.min_ram_mb = i.min_ram_mb.min(app.inst.ram);
                    i.java_path = Some(app.inst.java.trim()).filter(|s| !s.is_empty()).map(Into::into);
                    i.jvm_args = app.inst.jvm.split_whitespace().map(String::from).collect();
                    match i.save(&app.paths) { Ok(()) => { app.refresh(); app.toast(ToastKind::Success, "Saved"); } Err(e) => app.toast(ToastKind::Error, format!("{e:#}")) }
                }
                Err(e) => app.toast(ToastKind::Error, format!("{e:#}")),
            }
        }
    });
    ui.add_space(8.0);
    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Mod loader").strong());
        ui.label(RichText::new("Installs the newest loader build for this Minecraft version.").small().color(p.weak));
        ui.horizontal(|ui| {
            super::loader_combo(ui, "inst-loader", &mut app.inst.loader_pick);
            let current = inst.loader.as_ref().map(|l| l.kind.clone());
            if ui.add_enabled(app.inst.loader_pick != current || app.inst.loader_pick.is_some(), egui::Button::new("Install / change")).clicked() {
                set_loader(app, inst.name.clone(), inst.mc_version.clone(), app.inst.loader_pick.clone());
            }
        });
    });
}

pub fn set_loader(app: &mut App, name: String, mc: String, loader: Option<String>) {
    let (p, h) = (app.paths.clone(), app.http.clone());
    app.run("Loader", async move {
        let mut inst = Instance::load(&p, &name)?;
        inst.loader = match loader.as_deref().and_then(LoaderKind::parse) {
            Some(k) => Some(loader::install_loader(&p, &h, k, &mc, None, inst.java_path.clone()).await?),
            None => None,
        };
        inst.save(&p)?;
        Ok(inst.loader.map(|l| format!("{} {}", l.kind, l.version)).unwrap_or_else(|| "Vanilla".into()))
    }, |a, l| { a.refresh(); a.toast(ToastKind::Success, format!("Loader set to {l}")); });
}

fn create(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    if ui.button("‹ Instances").clicked() { app.inst.view = View::List; }
    ui.add_space(6.0);
    super::header(ui, &p, "New instance", "Pick a Minecraft version and, optionally, a mod loader.", |_| {});
    if app.inst.new_version.is_empty() { app.inst.new_version = app.latest.0.clone(); }
    widgets::card(&p).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(560.0));
        egui::Grid::new("create").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
            ui.label("Name");
            ui.add(egui::TextEdit::singleline(&mut app.inst.new_name).hint_text(if app.inst.new_version.is_empty() { "My world".to_string() } else { app.inst.new_version.clone() }));
            ui.end_row();
            ui.label("Minecraft version");
            if app.versions.is_empty() { ui.horizontal(|ui| { ui.spinner(); ui.label("loading versions…"); }); }
            else { let (r, s) = (app.versions.clone(), app.snapshots.clone()); super::version_combo(ui, "create-ver", &mut app.inst.new_version, &r, &s, &mut app.inst.snaps); }
            ui.end_row();
            ui.label("Mod loader");
            super::loader_combo(ui, "create-loader", &mut app.inst.new_loader);
            ui.end_row();
            ui.label("Icon");
            ui.horizontal(|ui| {
                let cur = app.inst.new_icon.clone().unwrap_or_else(|| art::default_icon(app.inst.new_loader.as_deref()).to_string());
                if let Some(t) = app.art.icon(&app.ctx, &cur) { ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(32.0, 32.0))); }
                if ui.button("Choose…").clicked() { app.inst.icon_for = Some(String::new()); }
            });
            ui.end_row();
        });
        ui.add_space(8.0);
        // preview banner
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 90.0), egui::Sense::hover());
        let (mc, l) = (app.inst.new_version.clone(), app.inst.new_loader.clone());
        let tex = app.banner_for(&mc, l.as_deref());
        art::paint_cover(ui.painter(), rect, &tex, 10.0, egui::Color32::WHITE);
        ui.add_space(8.0);
        let ok = !app.inst.new_version.is_empty() && !app.inst.creating;
        ui.horizontal(|ui| {
            if widgets::primary_if(ui, &p, if app.inst.creating { "Creating…" } else { "Create instance" }, ok).clicked() { do_create(app); }
            if app.inst.creating { ui.spinner(); }
        });
    });
}

fn do_create(app: &mut App) {
    let mc = app.inst.new_version.clone();
    let name = { let n = app.inst.new_name.trim(); if n.is_empty() { mc.clone() } else { n.to_string() } };
    let name = Instance::unique_name(&app.paths, &name);
    let (loader, icon) = (app.inst.new_loader.clone(), app.inst.new_icon.clone());
    let (p, h) = (app.paths.clone(), app.http.clone());
    app.inst.creating = true;
    let n2 = name.clone();
    app.spawn(async move {
        let r = async {
            let mut inst = Instance::create(&p, &n2, &mc, 4096)?;
            inst.icon = icon;
            inst.save(&p)?;
            let res = async {
                stclient::install::install_version(&p, &h, &mc, false).await?;
                if let Some(k) = loader.as_deref().and_then(LoaderKind::parse) {
                    inst.loader = Some(loader::install_loader(&p, &h, k, &mc, None, None).await?);
                    inst.save(&p)?;
                }
                anyhow::Ok(())
            }.await;
            if res.is_err() { let _ = Instance::delete(&p, &n2); }
            res
        }.await;
        Msg::Apply(Box::new(move |a: &mut App| {
            a.inst.creating = false;
            match r {
                Ok(()) => {
                    a.refresh();
                    a.settings.selected_instance = Some(name.clone());
                    a.save_settings();
                    a.inst.new_name.clear();
                    a.inst.new_icon = None;
                    a.inst.view = View::List;
                    a.toast(ToastKind::Success, format!("Created '{name}'"));
                }
                Err(e) => a.toast(ToastKind::Error, format!("Could not create the instance: {}", crate::friendly(&e))),
            }
        }))
    });
}

fn import(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    if ui.button("‹ Instances").clicked() { app.inst.view = View::List; }
    ui.add_space(6.0);
    super::header(ui, &p, "Import", "Copies instances from other launchers. The originals are never changed.", |_| {});
    // under the title, wrapping onto a second line when the window is narrow
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(!app.inst.scanning, egui::Button::new("⟳ Scan again")).clicked() { start_scan(app); }
        if ui.button("📦 Import a ZIP…").clicked() { import_zip(app); }
        if ui.button("🧩 Import a Modrinth pack (.mrpack)…").clicked() { import_mrpack(app); }
        if ui.button("📁 Choose a folder…").clicked() { pick_folder(app); }
    });
    ui.add_space(8.0);
    if app.inst.scanning {
        ui.horizontal(|ui| { ui.spinner(); ui.label("Looking for Minecraft launchers…"); });
        widgets::skeleton_cards(ui, &p, 3, 54.0);
        return;
    }
    let Some(found) = app.inst.scanned.clone() else { return };
    if found.is_empty() { widgets::empty_state(ui, &p, "No launchers found", "Choose a folder manually, or import a ZIP."); return; }
    let total: usize = app.inst.picks.len();
    ui.horizontal(|ui| {
        let can = total > 0 && !app.inst.importing;
        if widgets::primary_if(ui, &p, format!("Import selected ({total})"), can).clicked() { run_import(app, &found); }
        if app.inst.importing { ui.spinner(); ui.label("Copying files…"); }
    });
    ui.add_space(6.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let (known, unknown): (Vec<_>, Vec<_>) = found.iter().enumerate().partition(|(_, d)| d.known);
        for (title, group) in [("", known), ("Detected Minecraft Launchers", unknown)] {
            if group.is_empty() { continue; }
            if !title.is_empty() { ui.add_space(10.0); ui.label(RichText::new(title).size(16.0).strong()); ui.label(RichText::new("Folders that look like Minecraft installations from launchers STClient does not know by name.").small().color(p.weak)); }
            for (li, d) in group {
                widgets::card(&p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&d.launcher).strong().size(15.5));
                        ui.label(RichText::new(d.root.display().to_string()).small().color(p.weak));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("select all").clicked() {
                                for ii in 0..d.instances.len() { if d.instances[ii].problem.is_none() && !app.inst.picks.contains(&(li, ii)) { app.inst.picks.push((li, ii)); } }
                            }
                        });
                    });
                    for (ii, c) in d.instances.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let mut on = app.inst.picks.contains(&(li, ii));
                            let missing = !c.game_dir.exists();
                            if ui.add_enabled(!missing, egui::Checkbox::new(&mut on, RichText::new(&c.name).strong())).changed() {
                                if on { app.inst.picks.push((li, ii)); } else { app.inst.picks.retain(|x| *x != (li, ii)); }
                            }
                            let v = c.mc_version.clone().unwrap_or_else(|| "?".into());
                            ui.label(RichText::new(format!("{v} · {}", c.loader.as_deref().map(super::cap).unwrap_or_else(|| "Vanilla".into()))).color(p.weak));
                            let counts: Vec<String> = c.counts.iter().filter(|(_, n)| *n > 0).map(|(k, n)| format!("{n} {k}")).collect();
                            ui.label(RichText::new(counts.join(", ")).small().color(p.weak));
                            if c.mc_version.is_none() && !missing {
                                let e = app.inst.versions.entry((li, ii)).or_default();
                                egui::ComboBox::from_id_salt(("impver", li, ii)).selected_text(if e.is_empty() { "pick version".to_string() } else { e.clone() }).height(260.0).show_ui(ui, |ui| {
                                    for v in &app.versions { ui.selectable_value(e, v.clone(), v); }
                                });
                            }
                        });
                        if let Some(pb) = &c.problem { ui.label(RichText::new(format!("   ⚠ {pb}")).small().color(p.warn)); }
                    }
                });
                ui.add_space(6.0);
            }
        }
    });
}

fn run_import(app: &mut App, found: &[importer::Detected]) {
    let mut jobs = vec![];
    for (li, ii) in app.inst.picks.clone() {
        let d = &found[li];
        let c = d.instances[ii].clone();
        let mc = c.mc_version.clone().or_else(|| app.inst.versions.get(&(li, ii)).cloned().filter(|v| !v.is_empty()));
        let Some(mc) = mc else { app.toast(ToastKind::Error, format!("Pick a Minecraft version for '{}' first", c.name)); return };
        jobs.push((c, mc, d.launcher.clone()));
    }
    app.inst.importing = true;
    let p = app.paths.clone();
    let h = app.http.clone();
    app.spawn(async move {
        let mut done = vec![];
        let mut errors = vec![];
        for (c, mc, launcher) in jobs {
            let name = Instance::unique_name(&p, &c.name);
            let (p2, c2, mc2, l2, n2) = (p.clone(), c.clone(), mc.clone(), launcher.clone(), name.clone());
            match tokio::task::spawn_blocking(move || importer::import(&p2, &c2, &n2, &mc2, 4096, &l2)).await {
                Ok(Ok(mut inst)) => {
                    // the detected loader is installed too, so the instance launches as it did before
                    if let Some(k) = c.loader.as_deref().and_then(LoaderKind::parse) {
                        match loader::install_loader(&p, &h, k, &mc, c.loader_version.as_deref(), None).await {
                            Ok(l) => { inst.loader = Some(l); let _ = inst.save(&p); }
                            Err(e) => errors.push(format!("{}: copied, but the {} loader could not be installed ({})", c.name, k.as_str(), crate::friendly(&e))),
                        }
                    }
                    done.push(name);
                }
                Ok(Err(e)) => errors.push(format!("{}: {e:#}", c.name)),
                Err(e) => errors.push(format!("{}: {e}", c.name)),
            }
        }
        Msg::Apply(Box::new(move |a: &mut App| {
            a.inst.importing = false;
            a.inst.picks.clear();
            a.refresh();
            if !done.is_empty() { a.toast(ToastKind::Success, format!("Imported {}", done.join(", "))); a.inst.view = View::List; }
            for e in errors { a.toast(ToastKind::Error, e); }
        }))
    });
}

fn pick_folder(app: &mut App) {
    let Some(dir) = rfd::FileDialog::new().pick_folder() else { return };
    match importer::inspect(&dir) {
        Ok(d) => {
            let mut list = app.inst.scanned.take().unwrap_or_default();
            list.insert(0, d);
            app.inst.picks = app.inst.picks.iter().map(|(l, i)| (l + 1, *i)).collect();
            for ii in 0..list[0].instances.len() { if list[0].instances[ii].problem.is_none() { app.inst.picks.push((0, ii)); } }
            app.inst.versions = app.inst.versions.drain().map(|((l, i), v)| ((l + 1, i), v)).collect();
            app.inst.scanned = Some(list);
        }
        Err(e) => app.toast(ToastKind::Error, format!("{e:#}")),
    }
}

fn import_zip(app: &mut App) {
    let Some(f) = rfd::FileDialog::new().add_filter("Instance ZIP", &["zip"]).pick_file() else { return };
    let base = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Imported".into());
    let p = app.paths.clone();
    let name = Instance::unique_name(&p, &base);
    let fallback = Some(app.latest.0.clone()).filter(|s| !s.is_empty());
    app.run("Import ZIP", async move { tokio::task::spawn_blocking(move || importer::import_zip(&p, &f, &name, fallback.as_deref())).await? },
        |a, inst| { a.refresh(); a.inst.view = View::List; a.toast(ToastKind::Success, format!("Imported '{}' (Minecraft {})", inst.name, inst.mc_version)); });
}

fn import_mrpack(app: &mut App) {
    let Some(f) = rfd::FileDialog::new().add_filter("Modrinth modpack", &["mrpack"]).pick_file() else { return };
    let base = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Modpack".into());
    let (p, h) = (app.paths.clone(), app.http.clone());
    let name = Instance::unique_name(&p, &base);
    app.run("Import modpack", async move { stclient::mrpack::import(&p, &h, &f, &name).await }, |a, (inst, warnings)| {
        a.refresh();
        a.inst.view = View::List;
        a.toast(ToastKind::Success, format!("Imported '{}' (Minecraft {})", inst.name, inst.mc_version));
        if !warnings.is_empty() { a.toast(ToastKind::Info, format!("{} file(s) were skipped: {}", warnings.len(), warnings.join("; "))); }
    });
}

fn dialogs(app: &mut App, ctx: &egui::Context) {
    let p = app.p;
    if let Some((from, mut to)) = app.inst.rename.clone() {
        let (mut ok, mut cancel) = (false, false);
        egui::Window::new("Rename instance").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0)).show(ctx, |ui| {
            let r = ui.text_edit_singleline(&mut to);
            r.request_focus();
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { ok = true; }
            ui.horizontal(|ui| {
                if widgets::primary_if(ui, &p, "Rename", !to.trim().is_empty() && to.trim() != from).clicked() { ok = true; }
                if ui.button("Cancel").clicked() { cancel = true; }
            });
        });
        app.inst.rename = Some((from.clone(), to.clone()));
        if ok {
            match Instance::rename(&app.paths, &from, to.trim()) {
                Ok(inst) => {
                    if app.settings.selected_instance.as_deref() == Some(&from) { app.settings.selected_instance = Some(inst.name.clone()); app.save_settings(); }
                    if app.inst.view == View::Details(from.clone()) { app.inst.view = View::Details(inst.name.clone()); }
                    app.refresh();
                    app.inst.rename = None;
                }
                Err(e) => app.toast(ToastKind::Error, format!("{e:#}")),
            }
        }
        if cancel { app.inst.rename = None; }
    }
    if let Some(target) = app.inst.icon_for.clone() {
        let mut open = true;
        let mut picked: Option<Option<String>> = None;
        egui::Window::new("Choose an icon").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0)).show(ctx, |ui| {
            ui.set_max_width(ui.available_width().min(460.0));
            ui.horizontal_wrapped(|ui| {
                for def in art::ICONS {
                    if let Some(t) = app.art.icon(&app.ctx, def.id) {
                        let r = ui.add(egui::ImageButton::new(egui::Image::new(&t).fit_to_exact_size(egui::vec2(40.0, 40.0)))).on_hover_text(def.label);
                        if r.clicked() { picked = Some(Some(def.id.to_string())); }
                    }
                }
            });
            if ui.button("Automatic (from the loader)").clicked() { picked = Some(None); }
        });
        if let Some(choice) = picked {
            if target.is_empty() { app.inst.new_icon = choice; }
            else if let Err(e) = Instance::set_icon(&app.paths, &target, choice) { app.toast(ToastKind::Error, format!("{e:#}")); }
            app.refresh();
            app.inst.icon_for = None;
        } else if !open { app.inst.icon_for = None; }
    }
}



// ---------------- updates ----------------

fn updates_for(app: &App, inst: &str) -> Vec<mods::Update> {
    match &app.inst.updates { Some((n, v)) if n == inst => v.clone(), _ => vec![] }
}

pub fn check_updates(app: &mut App, name: &str) {
    if app.inst.checking_updates { return; }
    let Some(inst) = app.instances.iter().find(|i| i.name == name).cloned() else { return };
    if inst.installed.is_empty() { app.inst.updates = Some((inst.name.clone(), vec![])); return; }
    app.inst.checking_updates = true;
    let (p, h, cf) = (app.paths.clone(), app.http.clone(), mods::cf_key(&app.paths));
    app.spawn(async move {
        let (ups, warns) = mods::check_updates(&p, &h, cf.as_deref(), &inst).await;
        Msg::Apply(Box::new(move |a: &mut App| {
            a.inst.checking_updates = false;
            for w in warns { a.log_at(crate::Level::Warn, format!("update check: {w}")); }
            a.log(format!("{}: {} update(s) available", inst.name, ups.len()));
            a.inst.updates = Some((inst.name.clone(), ups));
        }))
    });
}

fn update_one(app: &mut App, inst: &str, u: mods::Update) {
    if !app.inst.updating.insert(u.id.clone()) { return; }
    let (p, h, name) = (app.paths.clone(), app.http.clone(), inst.to_string());
    app.spawn(async move {
        let r = mods::apply_update(&p, &h, &name, &u).await;
        Msg::Apply(Box::new(move |a: &mut App| {
            a.inst.updating.remove(&u.id);
            a.refresh();
            match r {
                Ok(()) => {
                    if let Some((n, v)) = a.inst.updates.as_mut() { if *n == name { v.retain(|x| !(x.id == u.id && x.source == u.source)); } }
                    a.toast(ToastKind::Success, format!("Updated {} to {}", u.title, u.to));
                }
                Err(e) => a.toast(ToastKind::Error, format!("{}: {}", u.title, crate::friendly(&e))),
            }
        }))
    });
}

// ---------------- backups ----------------

fn make_backup(app: &mut App, name: &str, note: String) {
    if app.inst.backing_up { return; }
    if app.playing.as_deref() == Some(name) { app.toast(ToastKind::Error, "Close the game first, so the backup is consistent"); return; }
    app.inst.backing_up = true;
    let (p, n) = (app.paths.clone(), name.to_string());
    app.spawn(async move {
        let r = tokio::task::spawn_blocking({ let (p, n) = (p.clone(), n.clone()); move || backup::create(&p, &n, &note) }).await
            .map_err(anyhow::Error::from).and_then(|r| r);
        Msg::Apply(Box::new(move |a: &mut App| {
            a.inst.backing_up = false;
            match r {
                Ok(b) => a.toast(ToastKind::Success, format!("Backed up {n} ({})", super::fmt_size(b.size))),
                Err(e) => a.toast(ToastKind::Error, format!("Backup failed: {}", crate::friendly(&e))),
            }
        }))
    });
}

fn backups(app: &mut App, ui: &mut egui::Ui, inst: &Instance) {
    let p = app.p;
    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Back up this instance").strong());
        ui.label(RichText::new("Saves everything: worlds, mods, configs, resource packs and settings. Nothing is backed up automatically.").small().color(p.weak));
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut app.inst.backup_note).hint_text("Note (optional), e.g. before 1.21 mods").desired_width(300.0));
            if app.inst.backing_up { ui.spinner(); ui.label("Backing up…"); }
            else if widgets::primary(ui, &p, "💾 Back up now").clicked() {
                let note = std::mem::take(&mut app.inst.backup_note);
                make_backup(app, &inst.name, note);
            }
            if ui.button("📁 Open backups folder").clicked() {
                let d = backup::dir(&app.paths, &inst.name);
                let _ = std::fs::create_dir_all(&d);
                super::open_folder(&d);
            }
        });
    });
    ui.add_space(8.0);
    let list = backup::list(&app.paths, &inst.name);
    if list.is_empty() { widgets::empty_state(ui, &p, "No backups yet", "Back up before big changes, then restore here if something breaks."); return; }
    for b in list {
        widgets::subtle(&p).inner_margin(8.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label("💾");
                ui.vertical(|ui| {
                    ui.set_max_width((ui.available_width() - 150.0).max(100.0));
                    widgets::trunc(ui, RichText::new(if b.note.is_empty() { super::game::ago_secs(b.created) } else { b.note.clone() }).strong());
                    ui.label(RichText::new(format!("{} · {}", super::game::ago_secs(b.created), super::fmt_size(b.size))).small().color(p.weak));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("🗑").on_hover_text("Delete this backup").clicked() {
                        let (path, n) = (b.path.clone(), inst.name.clone());
                        app.ask("Delete this backup?", "The backup file is deleted for good.", "Delete", true, None, move |a, _| {
                            match backup::delete(&a.paths, &n, &path) { Ok(()) => a.toast(ToastKind::Success, "Backup deleted"), Err(e) => a.toast(ToastKind::Error, format!("{e:#}")) }
                        });
                    }
                    if ui.add_enabled(app.playing.as_deref() != Some(&inst.name), egui::Button::new("↺ Restore")).clicked() {
                        let (path, n) = (b.path.clone(), inst.name.clone());
                        app.ask(format!("Restore {n}?"), "The instance goes back to exactly how it was in this backup. Everything changed since then (worlds included) is replaced. Tip: back up first if unsure.", "Restore", true, None, move |a, _| {
                            let (p, n2) = (a.paths.clone(), n.clone());
                            a.spawn(async move {
                                let r = tokio::task::spawn_blocking(move || backup::restore(&p, &n2, &path)).await.map_err(anyhow::Error::from).and_then(|r| r);
                                Msg::Apply(Box::new(move |a: &mut App| {
                                    a.refresh();
                                    match r { Ok(()) => a.toast(ToastKind::Success, format!("Restored {n}")), Err(e) => a.toast(ToastKind::Error, format!("{e:#}")) }
                                }))
                            });
                        });
                    }
                });
            });
        });
        ui.add_space(3.0);
    }
}
