//! First-time setup: STClient account › Minecraft account › first instance › done.
use crate::{art, pages, s, widgets, App, Section};
use eframe::egui::{self, RichText};
use serde_json::Value;

#[derive(PartialEq, Clone, Copy)]
pub enum Step { Account, Minecraft, Instance, Done }

pub struct Wizard {
    pub step: Step,
    pub changed: f64,
    pub default_lib: Option<Option<Value>>,
}

impl Wizard {
    pub fn new() -> Self { Self { step: Step::Account, changed: 0.0, default_lib: None } }
}

fn goto(app: &mut App, step: Step) {
    let t = app.ctx.input(|i| i.time);
    if let Some(w) = app.wizard.as_mut() { w.step = step; w.changed = t; }
}

fn finish(app: &mut App) {
    app.settings.setup_done = true;
    app.save_settings();
    app.wizard = None;
    app.refresh();
    app.go(Section::Home);
}

const SETUP_BG: &[u8] = include_bytes!("../../../assets/setup-bg.jpg");

/// Background of the first-start pages (terms + setup), decoded once.
pub fn setup_background(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let id = egui::Id::new("setup_bg_tex");
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) { return Some(t); }
    let img = widgets::decode_image(SETUP_BG, 1920)?;
    let tex = ctx.load_texture("setup_bg", img, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    Some(tex)
}

/// Paints the setup background over `rect` (falls back to the generated banner).
pub fn paint_setup_background(app: &mut App, ui: &egui::Ui, rect: egui::Rect) {
    let p = app.p;
    let tex = match setup_background(ui.ctx()) {
        Some(t) => t,
        None => { let latest = app.latest.0.clone(); app.banner_for(&latest, None) }
    };
    art::paint_cover(ui.painter(), rect, &tex, 0.0, egui::Color32::from_gray(if p.dark { 175 } else { 225 }));
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let p = app.p;
    let Some(step) = app.wizard.as_ref().map(|w| w.step) else { return };
    egui::CentralPanel::default().frame(egui::Frame::none().fill(p.bg)).show(ctx, |ui| {
        let rect = ui.max_rect();
        paint_setup_background(app, ui, rect);
        let t = ((ctx.input(|i| i.time) - app.wizard.as_ref().map_or(0.0, |w| w.changed)) / 0.25).clamp(0.0, 1.0) as f32;
        if app.settings.animations && t < 1.0 { ctx.request_repaint(); }
        let ease = if app.settings.animations { 1.0 - (1.0 - t).powi(3) } else { 1.0 };
        let w = 560.0f32.min(rect.width() - 40.0);
        let card_rect = egui::Rect::from_center_size(rect.center() + egui::vec2((1.0 - ease) * 40.0, 0.0), egui::vec2(w, (rect.height() - 40.0).min(560.0)));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(card_rect));
        child.set_opacity(ease);
        widgets::card(&p).shadow(ctx.style().visuals.window_shadow).inner_margin(26.0).show(&mut child, |ui| {
            ui.set_width(w - 52.0);
            ui.set_min_height(card_rect.height() - 52.0);
            ui.vertical_centered(|ui| art::pixel_heading(ui, "STCLIENT", 4.0, p.primary));
            ui.add_space(6.0);
            // step dots
            ui.vertical_centered(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(120.0, 10.0), egui::Sense::hover());
                let idx = match step { Step::Account => 0, Step::Minecraft => 1, Step::Instance => 2, Step::Done => 3 };
                for i in 0..4 {
                    let c = egui::pos2(r.left() + 15.0 + i as f32 * 30.0, r.center().y);
                    ui.painter().circle_filled(c, if i == idx { 5.0 } else { 4.0 }, if i <= idx { p.primary } else { p.border });
                }
            });
            ui.add_space(12.0);
            egui::ScrollArea::vertical().show(ui, |ui| match step {
                Step::Account => account(app, ui),
                Step::Minecraft => minecraft(app, ui),
                Step::Instance => instance(app, ui),
                Step::Done => done(app, ui),
            });
        });
    });
}

fn title(ui: &mut egui::Ui, p: &crate::theme::Palette, t: &str, sub: &str) {
    ui.label(RichText::new(t).size(22.0).strong());
    ui.label(RichText::new(sub).color(p.weak));
    ui.add_space(10.0);
}

fn account(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    title(ui, &p, "Your STClient account", "A free account for friends, messages, your profile and sharing. Just a username and password.");
    if let Some(me) = app.me.clone() {
        ui.label(RichText::new(format!("Signed in as {}", s(&me, "username"))).color(p.ok).strong());
        ui.add_space(10.0);
        if widgets::primary(ui, &p, "Continue").clicked() { goto(app, Step::Minecraft); }
        return;
    }
    if app.online == Some(false) { ui.label(RichText::new("No internet connection. You can skip this and sign in later in Settings.").color(p.warn)); }
    pages::settings::stclient_form(app, ui);
    ui.add_space(14.0);
    if ui.link("Skip for now").on_hover_text("You can sign in later in Settings › Accounts").clicked() { goto(app, Step::Minecraft); }
}

fn minecraft(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    title(ui, &p, "Minecraft account", "Sign in with Microsoft to play online, or use a local account for offline play.");
    let accounts = app.accounts.iter().map(|a| (a.username.clone(), a.local)).collect::<Vec<_>>();
    for (n, local) in &accounts { ui.label(RichText::new(format!("✔ {n} ({})", if *local { "local" } else { "Microsoft" })).color(p.ok)); }
    ui.add_space(6.0);
    if widgets::primary_if(ui, &p, if app.set.ms_busy { "Finish signing in in your browser…" } else { "Sign in with Microsoft" }, !app.set.ms_busy).clicked() { pages::settings::microsoft_login(app); }
    pages::settings::microsoft_login_pending(app, ui);
    ui.add_space(10.0);
    ui.label(RichText::new("Local account").strong());
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut app.set.local_name).hint_text("player name (3–16)").char_limit(16).desired_width(200.0));
        if ui.add_enabled(app.set.local_name.trim().len() >= 3, egui::Button::new("Add")).clicked() { pages::settings::add_local(app); }
    });
    ui.add_space(16.0);
    ui.horizontal(|ui| {
        if ui.button("‹ Back").clicked() { goto(app, Step::Account); }
        let label = if accounts.is_empty() { "Skip" } else { "Continue" };
        if widgets::primary(ui, &p, label).clicked() { goto(app, Step::Instance); }
    });
}

fn instance(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    title(ui, &p, "Your first instance", "Choose how to start. You can add more instances any time.");
    if !app.instances.is_empty() {
        ui.label(RichText::new(format!("✔ You have {} instance(s): {}", app.instances.len(), app.instances.iter().map(|i| i.name.as_str()).take(4).collect::<Vec<_>>().join(", "))).color(p.ok));
        ui.add_space(6.0);
    }
    // the recommended Library instance = the most downloaded Default entry
    if app.wizard.as_ref().map_or(false, |w| w.default_lib.is_none()) && app.online != Some(false) {
        if let Some(w) = app.wizard.as_mut() { w.default_lib = Some(None); }
        app.cm("~", |c| async move { c.lock().await.library_search("", None, Some(true)).await }, |a, v| {
            if let Some(w) = a.wizard.as_mut() { w.default_lib = Some(v.get(0).cloned()); }
        });
    }
    let default = app.wizard.as_ref().and_then(|w| w.default_lib.clone()).flatten();
    let option = |ui: &mut egui::Ui, icon: &str, t: &str, d: &str| -> bool {
        widgets::subtle(&p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon).size(22.0));
                ui.vertical(|ui| { ui.label(RichText::new(t).strong()); ui.label(RichText::new(d).small().color(p.weak)); });
            });
        }).response.interact(egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    };
    if let Some(d) = &default {
        let busy = app.lib.installing.contains(&s(d, "id"));
        if option(ui, "⭐", &format!("Install \"{}\"{}", s(d, "name"), if busy { " (installing…)" } else { "" }), &format!("Recommended by the STClient team · Minecraft {}", s(d, "mc_version"))) && !busy {
            app.lib.detail = Some(d.clone());
            install_default(app, d.clone());
        }
    }
    if option(ui, "+", "Create a new instance", "Pick a Minecraft version and a mod loader") {
        app.inst.view = pages::instances::View::Create;
        finish(app);
        app.go(Section::Instances);
        return;
    }
    if option(ui, "📚", "Browse the Community Library", "Complete instances shared by other players") { finish(app); app.go(Section::Library); return; }
    if option(ui, "📥", "Import from another launcher", "Official launcher, Prism, MultiMC, FastClient, SKLauncher and more") {
        finish(app);
        pages::instances::open_import(app);
        app.go(Section::Instances);
        return;
    }
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        if ui.button("‹ Back").clicked() { goto(app, Step::Minecraft); }
        if widgets::primary(ui, &p, "Continue").clicked() { goto(app, Step::Done); }
    });
}

fn install_default(app: &mut App, e: Value) {
    let id = s(&e, "id");
    let name = stclient::instance::Instance::unique_name(&app.paths, &s(&e, "name"));
    app.lib.installing.push(id.clone());
    let (p, h, cf, c) = (app.paths.clone(), app.http.clone(), stclient::mods::cf_key(&app.paths), app.community.clone());
    let n2 = name.clone();
    app.spawn(async move {
        let r = stclient::library::install(&p, &h, &mut *c.lock().await, cf.as_deref(), &id, &n2).await;
        crate::Msg::Apply(Box::new(move |a: &mut App| {
            a.lib.installing.retain(|x| x != &id);
            a.refresh();
            match r {
                Ok(_) => { a.settings.selected_instance = Some(name.clone()); a.save_settings(); a.toast(widgets::ToastKind::Success, format!("Installed '{name}'")); }
                Err(e) => a.toast(widgets::ToastKind::Error, format!("Install failed: {}", crate::friendly(&e))),
            }
        }))
    });
}

fn done(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    title(ui, &p, "All set!", "Your settings are saved. This wizard will not appear again (you can rerun it from Settings › Advanced).");
    ui.label(format!("Playing as: {}", app.player_name()));
    ui.label(format!("STClient account: {}", app.me.as_ref().map(|m| s(m, "username")).unwrap_or_else(|| "not signed in".into())));
    ui.label(format!("Instances: {}", app.instances.len()));
    ui.add_space(16.0);
    ui.horizontal(|ui| {
        if ui.button("‹ Back").clicked() { goto(app, Step::Instance); }
        if widgets::primary(ui, &p, "Go to the launcher").clicked() { finish(app); }
    });
}
