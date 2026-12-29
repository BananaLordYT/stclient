//! Settings: appearance, accounts (Minecraft + STClient), updates, advanced.
use crate::{s, theme::{self, FontChoice, NavPos, ThemeMode}, widgets, App, FORGOT_PASSWORD_URL};
use eframe::egui::{self, RichText};
use serde_json::{json, Value};
use stclient::{auth, skin, updater};
use widgets::ToastKind;

#[derive(PartialEq, Clone, Copy, Default, Debug)]
pub enum Tab { #[default] Appearance, Accounts, Java, SharedStorage, Discord, Updates, Advanced, Log }

#[derive(Default)]
pub struct State {
    pub tab: Tab,
    pub user: String,
    pub pass: String,
    pub pass2: String,
    pub register: bool,
    pub busy: bool,
    pub new_pass: String,
    pub local_name: String,
    pub ms_busy: bool,
    /// The Microsoft sign-in in progress (Cancel stops it).
    pub ms_task: Option<tokio::task::AbortHandle>,
    pub cfg_loaded: bool,
    pub ms_id: String,
    pub update_repo: String,
    pub skin_slim: bool,
    // Java
    pub java_cfg: Option<stclient::java::Settings>,
    pub java_list: Option<Vec<(std::path::PathBuf, u32, bool)>>,
    pub java_scanning: bool,
    pub java_downloading: std::collections::HashSet<u32>,
    pub storage: super::storage::State,
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let tabs = [(Tab::Appearance, "Appearance".to_string()), (Tab::Accounts, "Accounts".into()), (Tab::Java, "Java".into()), (Tab::SharedStorage, "Shared Storage".into()), (Tab::Discord, "Discord".into()), (Tab::Updates, "Updates".into()), (Tab::Advanced, "Advanced".into()), (Tab::Log, "Log".into())];
    if let Some(t) = app.section_tabs(ui, "settings", app.set.tab, &tabs) { app.set.tab = t; }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(720.0));
        match app.set.tab {
            Tab::Appearance => appearance(app, ui),
            Tab::Accounts => accounts(app, ui),
            Tab::Java => java_tab(app, ui),
            Tab::SharedStorage => super::storage::tab(app, ui),
            Tab::Discord => discord_tab(app, ui),
            Tab::Updates => updates(app, ui),
            Tab::Advanced => advanced(app, ui),
            Tab::Log => {
                if ui.button("Open live log (Ctrl+E)").clicked() { app.live_log.open = true; }
                for l in app.log.iter().rev().take(300) { ui.label(RichText::new(format!("[{} {}] {}", l.when(), l.tag(), l.text)).monospace().small()); }
            }
        }
    });
}

fn appearance(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    let mut changed = false;
    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Theme").strong());
        ui.horizontal(|ui| {
            for (m, l) in [(ThemeMode::System, "System"), (ThemeMode::Light, "Light"), (ThemeMode::Dark, "Dark")] {
                changed |= ui.selectable_value(&mut app.settings.theme, m, l).changed();
            }
        });
        ui.add_space(8.0);
        ui.label(RichText::new("Colours").strong());
        ui.horizontal(|ui| {
            ui.label("Primary"); changed |= ui.color_edit_button_srgb(&mut app.settings.primary).changed();
            ui.add_space(12.0);
            ui.label("Secondary"); changed |= ui.color_edit_button_srgb(&mut app.settings.secondary).changed();
            if ui.button("Reset").clicked() { let d = theme::Settings::default(); app.settings.primary = d.primary; app.settings.secondary = d.secondary; changed = true; }
        });
        ui.horizontal(|ui| {
            for (name, c) in [("Green", [67, 160, 71]), ("Diamond", [38, 166, 154]), ("Lapis", [57, 102, 214]), ("Amethyst", [142, 84, 196]), ("Redstone", [211, 47, 47]), ("Gold", [230, 162, 0])] {
                let (r, _) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
                ui.painter().rect_filled(r, 5.0, theme::rgb(c));
                let resp = ui.interact(r, egui::Id::new(("preset", name)), egui::Sense::click()).on_hover_text(name);
                if resp.clicked() { app.settings.primary = c; changed = true; }
            }
        });
        ui.add_space(8.0);
        ui.label(RichText::new("Font").strong());
        let before = app.settings.font;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut app.settings.font, FontChoice::Default, "Default");
            ui.selectable_value(&mut app.settings.font, FontChoice::Minecraft, "Minecraft");
            let mc = theme::find_minecraftia(&app.paths).is_some();
            ui.selectable_value(&mut app.settings.font, FontChoice::Minecraftia, if mc { "Minecraftia" } else { "Minecraftia (not installed)" });
            ui.selectable_value(&mut app.settings.font, FontChoice::Custom, "Custom");
        });
        ui.horizontal(|ui| {
            if ui.button("Import Minecraftia .ttf…").on_hover_text("Minecraftia is a free font by Andrew Tyler; it is not bundled with STClient").clicked() {
                if let Some(f) = rfd::FileDialog::new().add_filter("Font", &["ttf", "otf"]).pick_file() {
                    match theme::import_font(&app.paths, &f, "Minecraftia.ttf") { Ok(_) => { app.settings.font = FontChoice::Minecraftia; changed = true; } Err(e) => app.toast(ToastKind::Error, format!("{e:#}")) }
                }
            }
            if ui.button("Upload custom font…").clicked() {
                if let Some(f) = rfd::FileDialog::new().add_filter("Font", &["ttf", "otf"]).pick_file() {
                    match theme::import_font(&app.paths, &f, "custom.ttf") { Ok(_) => { app.settings.font = FontChoice::Custom; changed = true; } Err(e) => app.toast(ToastKind::Error, format!("{e:#}")) }
                }
            }
        });
        if before != app.settings.font { changed = true; }
        if changed {
            if let Some(e) = theme::apply_font(&app.ctx, &app.paths, &app.settings) { app.toast(ToastKind::Error, e); }
        }
        ui.add_space(8.0);
        ui.label(RichText::new("Navigation").strong());
        ui.horizontal(|ui| {
            for (n, l) in [(NavPos::Left, "Left"), (NavPos::Right, "Right"), (NavPos::Top, "Top"), (NavPos::Bottom, "Bottom")] {
                changed |= ui.selectable_value(&mut app.settings.nav, n, l).changed();
            }
        });
        ui.add_space(8.0);
        changed |= background_controls(app, ui);
        ui.add_space(8.0);
        changed |= ui.checkbox(&mut app.settings.animations, "Animations").changed();
        changed |= ui.checkbox(&mut app.settings.compact, "Compact layout").changed();
    });
    if changed { theme::apply(&app.ctx, &app.settings); app.save_settings(); }
}

/// STClient login/register form (also used by the setup wizard). Username + password only.
pub fn stclient_form(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    ui.horizontal(|ui| {
        ui.selectable_value(&mut app.set.register, false, "Log in");
        ui.selectable_value(&mut app.set.register, true, "Register");
    });
    ui.add_space(4.0);
    egui::Grid::new("stc-form").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
        ui.label("Username");
        ui.add(egui::TextEdit::singleline(&mut app.set.user).char_limit(32).desired_width(240.0));
        ui.end_row();
        ui.label("Password");
        let r = ui.add(egui::TextEdit::singleline(&mut app.set.pass).password(true).desired_width(240.0));
        ui.end_row();
        if app.set.register {
            ui.label("Repeat password");
            ui.add(egui::TextEdit::singleline(&mut app.set.pass2).password(true).desired_width(240.0));
            ui.end_row();
        }
        let _ = r;
    });
    let user_ok = (3..=32).contains(&app.set.user.len()) && app.set.user.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let pass_ok = app.set.pass.len() >= if app.set.register { 8 } else { 1 };
    let same = !app.set.register || app.set.pass == app.set.pass2;
    if app.set.register {
        if !app.set.user.is_empty() && !user_ok { ui.label(RichText::new("3–32 letters, numbers or _").small().color(p.warn)); }
        if !app.set.pass.is_empty() && app.set.pass.len() < 8 { ui.label(RichText::new("At least 8 characters").small().color(p.warn)); }
        if !same && !app.set.pass2.is_empty() { ui.label(RichText::new("Passwords do not match").small().color(p.warn)); }
    }
    ui.horizontal(|ui| {
        let label = if app.set.busy { "Please wait…" } else if app.set.register { "Create account" } else { "Log in" };
        if widgets::primary_if(ui, &p, label, user_ok && pass_ok && same && !app.set.busy).clicked() { submit(app); }
        if app.set.busy { ui.spinner(); }
        if !app.set.register && ui.link("Forgot password?").on_hover_text("Ask the STClient team on Discord").clicked() { super::open_url(FORGOT_PASSWORD_URL); }
    });
    if app.sys["registration_open"] == false && app.set.register { ui.label(RichText::new("Registration is currently closed.").color(p.warn)); }
}

fn submit(app: &mut App) {
    app.set.busy = true;
    let (u, pw, reg) = (app.set.user.trim().to_string(), app.set.pass.clone(), app.set.register);
    app.spawn({
        let c = app.community.clone();
        async move {
            let r = async {
                let mut g = c.lock().await;
                if reg { g.register(&u, &pw).await?; }
                g.login_password(&u, &pw).await?;
                g.me().await
            }.await;
            crate::Msg::Apply(Box::new(move |a: &mut App| {
                a.set.busy = false;
                match r {
                    Ok(me) => { a.set.pass.clear(); a.set.pass2.clear(); a.set_me(Some(me)); a.toast(ToastKind::Success, if reg { "Account created. Welcome!" } else { "Signed in" }); }
                    Err(e) => a.toast(ToastKind::Error, crate::friendly(&e)),
                }
            }))
        }
    });
}

/// Microsoft sign-in in the browser. Used here and in the wizard.
pub fn microsoft_login(app: &mut App) {
    if app.set.ms_busy { return; }
    app.set.ms_busy = true;
    let (p, h) = (app.paths.clone(), app.http.clone());
    app.set.ms_task = Some(app.spawn_abortable(async move {
        let r = auth::login(&p, &h, false).await;
        crate::Msg::Apply(Box::new(move |a: &mut App| {
            a.set.ms_busy = false;
            a.set.ms_task = None;
            match r {
                Ok(name) => { a.refresh(); load_skin(a); a.toast(ToastKind::Success, format!("Signed in as {name}")); }
                Err(e) => {
                    a.log(format!("Microsoft sign-in failed: {e:#}"));
                    a.toast(ToastKind::Error, format!("Microsoft sign-in failed: {}", crate::friendly(&e)));
                }
            }
        }))
    }));
}

/// Stops the Microsoft sign-in in progress so it can be started again.
pub fn cancel_microsoft_login(app: &mut App) {
    if let Some(t) = app.set.ms_task.take() { t.abort(); }
    *auth::LOGIN_URL.lock().unwrap() = None;
    app.set.ms_busy = false;
    app.toast(ToastKind::Info, "Microsoft sign-in cancelled");
}

/// While signing in: Cancel, plus the sign-in link in case no browser opened.
pub fn microsoft_login_pending(app: &mut App, ui: &mut egui::Ui) {
    if !app.set.ms_busy { return; }
    let url = auth::LOGIN_URL.lock().unwrap().clone();
    ui.horizontal_wrapped(|ui| {
        ui.spinner();
        if ui.button("Cancel").clicked() { cancel_microsoft_login(app); }
        if let Some(u) = url {
            if ui.link("Browser didn't open? Open the sign-in page").clicked() { super::open_url(&u); }
            if ui.small_button("Copy link").clicked() { ui.ctx().copy_text(u); }
        }
    });
}

pub fn add_local(app: &mut App) -> bool {
    match auth::add_local(&app.paths, app.set.local_name.trim()) {
        Ok(()) => { app.set.local_name.clear(); app.refresh(); load_skin(app); app.toast(ToastKind::Success, "Local account added"); true }
        Err(e) => { app.toast(ToastKind::Error, format!("{e:#}")); false }
    }
}

fn accounts(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    // ---- Minecraft accounts
    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Minecraft accounts").strong().size(16.0));
        if app.accounts.is_empty() { ui.label(RichText::new(format!("None. You will play offline as '{}'.", app.settings.offline_name)).color(p.weak)); }
        for a in app.accounts.iter().map(|a| (a.username.clone(), a.active, a.local)).collect::<Vec<_>>() {
            ui.horizontal(|ui| {
                widgets::avatar(ui, None, &a.0, 26.0, None);
                ui.label(RichText::new(&a.0).strong());
                ui.label(RichText::new(if a.2 { "Local (offline)" } else { "Microsoft" }).small().color(p.weak));
                if a.1 { ui.label(RichText::new("• active").color(p.ok)); }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Remove").clicked() {
                        let n = a.0.clone();
                        app.ask(format!("Remove {n}?"), "The account is removed from this computer.", "Remove", true, None, move |app, _| {
                            if let Err(e) = auth::remove(&app.paths, &n) { app.toast(ToastKind::Error, format!("{e:#}")); }
                            app.refresh();
                            load_skin(app);
                        });
                    }
                    if !a.1 && ui.small_button("Use").clicked() {
                        if let Err(e) = auth::set_active(&app.paths, &a.0) { app.toast(ToastKind::Error, format!("{e:#}")); }
                        app.refresh();
                        load_skin(app);
                    }
                });
            });
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if widgets::primary_if(ui, &p, if app.set.ms_busy { "Waiting for the browser…" } else { "Add Microsoft account" }, !app.set.ms_busy).clicked() { microsoft_login(app); }
            ui.add(egui::TextEdit::singleline(&mut app.set.local_name).hint_text("local name").char_limit(16).desired_width(140.0));
            if ui.add_enabled(app.set.local_name.trim().len() >= 3, egui::Button::new("Add local account")).clicked() { add_local(app); }
        });
        microsoft_login_pending(app, ui);
        ui.horizontal(|ui| {
            ui.label("Offline name when no account is selected");
            if ui.add(egui::TextEdit::singleline(&mut app.settings.offline_name).char_limit(16).desired_width(140.0)).lost_focus() { app.save_settings(); }
        });
    });
    ui.add_space(8.0);
    skin_card(app, ui);
    ui.add_space(8.0);
    // ---- STClient account
    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("STClient account").strong().size(16.0));
        ui.label(RichText::new("Free. Needed for Social, publishing and your profile. Local Minecraft accounts cannot use Social.").small().color(p.weak));
        ui.add_space(4.0);
        match app.me.clone() {
            Some(me) => {
                ui.horizontal(|ui| {
                    ui.label(format!("Signed in as {}", s(&me, "username")));
                    if ui.button("Sign out").clicked() { app.sign_out(); }
                });
                if me["account_kind"] == "password" {
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut app.set.new_pass).password(true).hint_text("new password (8+)").desired_width(200.0));
                        if ui.add_enabled(app.set.new_pass.len() >= 8, egui::Button::new("Change password")).clicked() {
                            let np = std::mem::take(&mut app.set.new_pass);
                            app.act("Password changed", move |c| async move { c.lock().await.change_password(&np).await });
                        }
                    });
                }
            }
            None => {
                stclient_form(app, ui);
                if auth::active_is_microsoft(&app.paths) {
                    ui.add_space(6.0);
                    if ui.button("Or sign in with your Microsoft account").clicked() { app.connect_community(true); }
                }
            }
        }
    });
}

fn skin_card(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Skin").strong().size(16.0));
        let ms = auth::active_is_microsoft(&app.paths);
        ui.label(RichText::new(if ms { "Uploads to your Minecraft profile." } else { "Used in offline play through a local resource pack." }).small().color(p.weak));
        if let Some((t, d, slim)) = app.skin.clone() { draw_skin(ui, &t, d, slim, 5.0); }
        ui.horizontal(|ui| {
            ui.checkbox(&mut app.set.skin_slim, "Slim arms");
            if ui.button("Upload skin…").clicked() {
                if let Some(f) = rfd::FileDialog::new().add_filter("Skin PNG", &["png"]).pick_file() {
                    match std::fs::read(&f).map_err(anyhow::Error::from).and_then(|b| skin::validate(&b).map(|_| b)) {
                        Ok(bytes) if ms => {
                            let (pp, h, slim) = (app.paths.clone(), app.http.clone(), app.set.skin_slim);
                            app.run("Skin", async move {
                                let a = auth::active_account(&pp, &h).await?.ok_or_else(|| anyhow::anyhow!("no account"))?;
                                skin::upload(&h, &a.access_token, bytes, slim).await
                            }, |a, ()| { a.toast(ToastKind::Success, "Skin uploaded"); load_skin(a); });
                        }
                        Ok(bytes) => match skin::save_local(&app.paths, &app.player_name(), &bytes) {
                            Ok(()) => { app.toast(ToastKind::Success, "Skin saved for offline play"); load_skin(app); }
                            Err(e) => app.toast(ToastKind::Error, format!("{e:#}")),
                        },
                        Err(e) => app.toast(ToastKind::Error, format!("{e:#}")),
                    }
                }
            }
            if ui.button("Reset skin").clicked() {
                if ms {
                    let (pp, h) = (app.paths.clone(), app.http.clone());
                    app.run("Skin", async move {
                        let a = auth::active_account(&pp, &h).await?.ok_or_else(|| anyhow::anyhow!("no account"))?;
                        skin::reset(&h, &a.access_token).await
                    }, |a, ()| { a.toast(ToastKind::Success, "Skin reset"); load_skin(a); });
                } else {
                    let _ = skin::clear_local(&app.paths, &app.player_name());
                    app.toast(ToastKind::Success, "Local skin removed");
                    load_skin(app);
                }
            }
        });
    });
}

fn updates(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(format!("STClient {}", updater::CURRENT)).strong().size(16.0));
        ui.label(RichText::new(format!("{} {} · updates come from GitHub Releases and are verified (signature + SHA-256) before installing.", updater::os(), updater::arch())).small().color(p.weak));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if widgets::primary_if(ui, &p, if app.update.checking { "Checking…" } else { "Check for updates" }, !app.update.checking).clicked() { app.check_updates(true); }
            if app.update.checking { ui.spinner(); }
            // found and downloaded: install right here
            if app.update.staged.is_some() {
                let busy = app.update.installing;
                if widgets::primary_if(ui, &p, if busy { "Installing…" } else { "Restart now" }, !busy)
                    .on_hover_text("Installs the update and starts STClient again").clicked() { app.restart_to_update(); }
                if busy { ui.spinner(); }
            }
        });
        if let Some(st) = app.update.staged.clone() {
            ui.add_space(6.0);
            ui.label(RichText::new(format!("Version {} is downloaded and verified.", st.version)).color(p.ok));
            if updater::deb_install() {
                ui.label(RichText::new("Restart now asks for your password, installs the new .deb and starts STClient again.").small().color(p.weak));
            } else if ui.button("Later").on_hover_text("STClient asks again the next time it starts").clicked() {
                app.update.dismissed = true; app.toast(ToastKind::Info, "STClient asks again the next time it starts");
            }
        } else if let Some(av) = app.update.available.clone() {
            ui.add_space(6.0);
            ui.label(RichText::new(format!("Version {} is out.", av.version)).color(p.ok));
            if widgets::primary(ui, &p, "Download .deb").clicked() { super::open_url("https://stclient.run.place/downloads/direct-deb/?update=1"); }
        }
        if let Some(e) = &app.update.error { ui.label(RichText::new(format!("Last check failed: {e}")).small().color(p.warn)); }
    });
}

fn load_cfg(app: &mut App) -> Value {
    std::fs::read(app.paths.root.join("config.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({}))
}

/// The STClient Social mod setting (shown in Settings → Advanced and on the Social page).
pub fn social_mod_toggle(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    ui.label(RichText::new("STClient Social mod (in Minecraft)").strong());
    if app.me.is_none() {
        // signed out: the mod is off (and taken out at the next start); the saved choice comes back after signing in
        ui.add_enabled(false, egui::Checkbox::new(&mut false, "Add the STClient Social mod to Fabric and Quilt instances"));
        ui.label(RichText::new("Off while you're not signed in to STClient. Sign in under Settings → Accounts to use it.").small().color(p.warn));
    } else if ui.checkbox(&mut app.settings.social_mod, "Add the STClient Social mod to Fabric and Quilt instances").changed() { app.save_settings(); }
    ui.label(RichText::new("Chat with friends, see who is online and get message pop-ups without leaving the game, signed in through the launcher. Checked and added every time a Fabric or Quilt instance starts (Minecraft 1.14.4 – 26.4); it is not listed with the instance's mods. Turn off to remove it again at the next start.").small().color(p.weak));
}

fn advanced(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        social_mod_toggle(app, ui);
    });
    ui.add_space(8.0);
    if !app.set.cfg_loaded {
        let c = load_cfg(app);
        app.set.ms_id = c["ms_client_id"].as_str().unwrap_or("").into();
        app.set.update_repo = c["update_repo"].as_str().unwrap_or("").into();
        app.set.cfg_loaded = true;
    }
    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::Grid::new("adv").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            ui.label("Microsoft client ID"); ui.add(egui::TextEdit::singleline(&mut app.set.ms_id).hint_text("built in").desired_width(320.0)); ui.end_row();
            ui.label("Update repository"); ui.add(egui::TextEdit::singleline(&mut app.set.update_repo).hint_text(updater::DEFAULT_REPO).desired_width(320.0)); ui.end_row();
        });
        if widgets::primary(ui, &p, "Save").clicked() {
            let mut c = load_cfg(app);
            c["ms_client_id"] = app.set.ms_id.trim().into();
            if app.set.update_repo.trim().is_empty() { if let Some(o) = c.as_object_mut() { o.remove("update_repo"); } } else { c["update_repo"] = app.set.update_repo.trim().into(); }
            match std::fs::write(app.paths.root.join("config.json"), serde_json::to_vec_pretty(&c).unwrap_or_default()) {
                Ok(()) => app.toast(ToastKind::Success, "Saved"),
                Err(e) => app.toast(ToastKind::Error, format!("{e}")),
            }
        }
    });
    ui.add_space(8.0);
    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let root = app.paths.root.clone();
        ui.horizontal(|ui| {
            widgets::row_with_actions(ui, egui::Align::Center, |ui| {
                if ui.button("Open").clicked() { super::open_folder(&root); }
            }, |ui| widgets::trunc(ui, format!("Data folder: {}", root.display())));
        });
        if ui.button("Run the setup wizard again").clicked() {
            app.settings.setup_done = false;
            app.save_settings();
            app.wizard = Some(crate::wizard::Wizard::new());
        }
    });
}

// ------------------------------------------------------------------ background image

const BG_EXTS: [&str; 3] = ["png", "jpg", "jpeg"];

/// Loads <data dir>/background.(png|jpg|jpeg) as a texture, downscaled to at most 1920px.
pub fn load_bg(ctx: &egui::Context, paths: &stclient::paths::Paths) -> Option<egui::TextureHandle> {
    let path = BG_EXTS.iter().map(|e| paths.root.join(format!("background.{e}"))).find(|p| p.exists())?;
    let img = widgets::decode_image(&std::fs::read(path).ok()?, 1920)?;
    Some(ctx.load_texture("background", img, egui::TextureOptions::LINEAR))
}

fn background_controls(app: &mut App, ui: &mut egui::Ui) -> bool {
    let mut changed = false;
    ui.label(RichText::new("Background").strong());
    ui.horizontal(|ui| {
        if ui.button("Choose background image…").clicked() {
            if let Some(src) = rfd::FileDialog::new().add_filter("Image", &BG_EXTS).pick_file() {
                let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("png").to_ascii_lowercase();
                match std::fs::read(&src) {
                    Ok(b) if widgets::decode_image(&b, 64).is_some() => {
                        for e in BG_EXTS { let _ = std::fs::remove_file(app.paths.root.join(format!("background.{e}"))); }
                        match std::fs::write(app.paths.root.join(format!("background.{ext}")), b) {
                            Ok(()) => { app.bg = load_bg(&app.ctx, &app.paths); changed = true; }
                            Err(e) => app.toast(ToastKind::Error, format!("{e}")),
                        }
                    }
                    Ok(_) => app.toast(ToastKind::Error, "That file is not a readable image"),
                    Err(e) => app.toast(ToastKind::Error, format!("{e}")),
                }
            }
        }
        if app.bg.is_some() && ui.button("Remove").clicked() {
            for e in BG_EXTS { let _ = std::fs::remove_file(app.paths.root.join(format!("background.{e}"))); }
            app.bg = None;
        }
    });
    if app.bg.is_some() {
        changed |= ui.add(egui::Slider::new(&mut app.settings.panel_alpha, 60..=255).text("Panel opacity")).changed();
    }
    changed
}

// ------------------------------------------------------------------ skin preview

/// Loads the active account's skin: from Minecraft for Microsoft accounts, the local file otherwise.
pub fn load_skin(app: &mut App) {
    if auth::active_is_microsoft(&app.paths) {
        let (p, h) = (app.paths.clone(), app.http.clone());
        app.run("~", async move {
            let Some(a) = auth::active_account(&p, &h).await? else { return Ok(None) };
            match skin::current(&h, &a.access_token).await? {
                Some(i) => Ok(Some((skin::download(&h, &i.url).await?, i.slim))),
                None => Ok(None),
            }
        }, |a, r: Option<(Vec<u8>, bool)>| set_skin(a, r));
    } else {
        let r = std::fs::read(skin::local_path(&app.paths, &app.player_name())).ok().map(|b| (b, false));
        set_skin(app, r);
    }
}

fn set_skin(app: &mut App, r: Option<(Vec<u8>, bool)>) {
    app.skin = r.and_then(|(b, slim)| {
        let (w, h) = skin::png_size(&b)?;
        let img = widgets::decode_image(&b, 512)?;
        Some((app.ctx.load_texture("skin", img, egui::TextureOptions::NEAREST), [w, h], slim))
    });
}

fn skin_uv(d: [u32; 2], x: f32, y: f32, w: f32, h: f32, flip: bool) -> egui::Rect {
    let (u0, u1) = (x / d[0] as f32, (x + w) / d[0] as f32);
    let (v0, v1) = (y / d[1] as f32, (y + h) / d[1] as f32);
    egui::Rect::from_min_max(egui::pos2(if flip { u1 } else { u0 }, v0), egui::pos2(if flip { u0 } else { u1 }, v1))
}

/// Front view of a skin (head, body, arms, legs, hat layer).
pub fn draw_skin(ui: &mut egui::Ui, tex: &egui::TextureHandle, d: [u32; 2], slim: bool, scale: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0 * scale, 32.0 * scale), egui::Sense::hover());
    let painter = ui.painter().clone();
    let part = |dx: f32, dy: f32, w: f32, h: f32, ux: f32, uy: f32, flip: bool| {
        let r = egui::Rect::from_min_size(rect.min + egui::vec2(dx, dy) * scale, egui::vec2(w, h) * scale);
        painter.image(tex.id(), r, skin_uv(d, ux, uy, w, h, flip), egui::Color32::WHITE);
    };
    let legacy = d[1] < 64;
    let aw = if slim { 3.0 } else { 4.0 };
    part(4.0, 0.0, 8.0, 8.0, 8.0, 8.0, false);
    part(4.0, 8.0, 8.0, 12.0, 20.0, 20.0, false);
    part(4.0 - aw, 8.0, aw, 12.0, 44.0, 20.0, false);
    if legacy { part(12.0, 8.0, aw, 12.0, 44.0, 20.0, true); } else { part(12.0, 8.0, aw, 12.0, 36.0, 52.0, false); }
    part(4.0, 20.0, 4.0, 12.0, 4.0, 20.0, false);
    if legacy { part(8.0, 20.0, 4.0, 12.0, 4.0, 20.0, true); } else { part(8.0, 20.0, 4.0, 12.0, 20.0, 52.0, false); }
    part(4.0, 0.0, 8.0, 8.0, 40.0, 8.0, false);
}

/// The skin's face (with hat layer), used as the player avatar.
pub fn draw_head(ui: &mut egui::Ui, tex: &egui::TextureHandle, d: [u32; 2], size: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    ui.painter().image(tex.id(), rect, skin_uv(d, 8.0, 8.0, 8.0, 8.0, false), egui::Color32::WHITE);
    ui.painter().image(tex.id(), rect, skin_uv(d, 40.0, 8.0, 8.0, 8.0, false), egui::Color32::WHITE);
    resp
}


// ---------------- Java ----------------

fn scan_java(app: &mut App) {
    if app.set.java_scanning { return; }
    app.set.java_scanning = true;
    let p = app.paths.clone();
    app.spawn(async move {
        let list = tokio::task::spawn_blocking(move || {
            let root = p.java();
            stclient::java::detect(&p).into_iter().map(|j| { let b = j.path.starts_with(&root); (j.path, j.major, b) }).collect::<Vec<_>>()
        }).await.unwrap_or_default();
        crate::Msg::Apply(Box::new(move |a: &mut App| { a.set.java_scanning = false; a.set.java_list = Some(list); }))
    });
}

fn download_java(app: &mut App, major: u32) {
    if !app.set.java_downloading.insert(major) { return; }
    let (p, h) = (app.paths.clone(), app.http.clone());
    app.spawn(async move {
        let r = stclient::java::download_runtime(&p, &h, major, None).await;
        crate::Msg::Apply(Box::new(move |a: &mut App| {
            a.set.java_downloading.remove(&major);
            match r {
                Ok(_) => a.toast(ToastKind::Success, format!("Java {major} installed")),
                Err(e) => a.toast(ToastKind::Error, format!("Java {major}: {}", crate::friendly(&e))),
            }
            a.set.java_list = None;
        }))
    });
}

fn java_tab(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    if app.set.java_cfg.is_none() { app.set.java_cfg = Some(stclient::java::Settings::load(&app.paths)); }
    if app.set.java_list.is_none() && !app.set.java_scanning { scan_java(app); }
    let list = app.set.java_list.clone().unwrap_or_default();
    let mut cfg = app.set.java_cfg.clone().unwrap_or_default();
    let before = cfg.clone();

    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Built-in Java").strong());
        ui.label(RichText::new("STClient downloads the right Java automatically when an instance needs it. You can also get them here.").small().color(p.weak));
        ui.add_space(4.0);
        for major in stclient::java::MAJORS {
            ui.horizontal(|ui| {
                let used_for = match major { 8 => "Minecraft 1.16 and older", 17 => "1.17 – 1.20.4", 21 => "1.20.5 – 1.21.x", _ => "26.x and newer" };
                ui.label(RichText::new(format!("Java {major}")).strong());
                ui.label(RichText::new(used_for).small().color(p.weak));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let built = list.iter().find(|(_, m, b)| *m == major && *b).cloned();
                    if app.set.java_downloading.contains(&major) { ui.spinner(); ui.label("Downloading…"); }
                    else if let Some((path, _, _)) = built {
                        if ui.small_button("🗑").on_hover_text("Remove this built-in Java").clicked() {
                            match stclient::java::remove_builtin(&app.paths, &path) { Ok(()) => app.set.java_list = None, Err(e) => app.toast(ToastKind::Error, format!("{e:#}")) }
                        }
                        if ui.small_button("Reinstall").clicked() { download_java(app, major); }
                        ui.label(RichText::new("✔ Installed").color(p.ok));
                    } else if ui.button(format!("⬇ Download Java {major}")).clicked() { download_java(app, major); }
                });
            });
        }
    });
    ui.add_space(8.0);
    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("Java used for each version").strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if app.set.java_scanning { ui.spinner(); } else if ui.small_button("⟳ Rescan").clicked() { app.set.java_list = None; }
            });
        });
        ui.label(RichText::new("Automatic picks an installed Java of the right version. Instances can still override this in their own settings.").small().color(p.weak));
        egui::Grid::new("java-pick").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
            for major in stclient::java::MAJORS {
                ui.label(format!("Java {major}"));
                let cur = cfg.overrides.get(&major).cloned();
                let text = cur.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "Automatic".into());
                egui::ComboBox::from_id_salt(("java-ov", major)).width(420.0).selected_text(text).show_ui(ui, |ui| {
                    if ui.selectable_label(cur.is_none(), "Automatic").clicked() { cfg.overrides.remove(&major); }
                    for (path, m, b) in list.iter().filter(|(_, m, _)| *m >= major) {
                        let label = format!("Java {m}{} — {}", if *b { " (built-in)" } else { "" }, path.display());
                        if ui.selectable_label(cur.as_ref() == Some(path), label).clicked() { cfg.overrides.insert(major, path.clone()); }
                    }
                    if ui.button("Browse…").clicked() {
                        if let Some(f) = rfd::FileDialog::new().pick_file() { cfg.overrides.insert(major, f); }
                    }
                });
                ui.end_row();
            }
        });
        if !list.is_empty() {
            ui.collapsing(format!("All Java found on this computer ({})", list.len()), |ui| {
                for (path, m, b) in &list { ui.label(RichText::new(format!("Java {m}{}  {}", if *b { " · built-in" } else { "" }, path.display())).small().monospace()); }
            });
        }
    });
    ui.add_space(8.0);
    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Memory for new instances").strong());
        let mut max = if cfg.default_max_ram_mb == 0 { 4096 } else { cfg.default_max_ram_mb };
        let mut min = if cfg.default_min_ram_mb == 0 { 512 } else { cfg.default_min_ram_mb };
        ui.horizontal(|ui| { ui.label("Maximum"); ui.add(egui::Slider::new(&mut max, 1024..=32768).step_by(512.0).suffix(" MB")); });
        ui.horizontal(|ui| { ui.label("Minimum"); ui.add(egui::Slider::new(&mut min, 256..=8192).step_by(256.0).suffix(" MB")); });
        if max != if before.default_max_ram_mb == 0 { 4096 } else { before.default_max_ram_mb } { cfg.default_max_ram_mb = max; }
        if min != if before.default_min_ram_mb == 0 { 512 } else { before.default_min_ram_mb } { cfg.default_min_ram_mb = min; }
        ui.add_space(6.0);
        ui.label(RichText::new("Default JVM arguments").strong());
        ui.label(RichText::new("Used by instances that have no JVM arguments of their own.").small().color(p.weak));
        ui.add(egui::TextEdit::singleline(&mut cfg.jvm_args).hint_text("-XX:+UseG1GC -XX:MaxGCPauseMillis=50").desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            if ui.small_button("Use recommended (G1GC)").clicked() { cfg.jvm_args = "-XX:+UseG1GC -XX:+UnlockExperimentalVMOptions -XX:G1NewSizePercent=20 -XX:G1ReservePercent=20 -XX:MaxGCPauseMillis=50 -XX:G1HeapRegionSize=32M".into(); }
            if ui.small_button("Clear").clicked() { cfg.jvm_args.clear(); }
        });
    });
    if cfg != before {
        if let Err(e) = cfg.save(&app.paths) { app.toast(ToastKind::Error, format!("{e:#}")); }
        app.set.java_cfg = Some(cfg);
    }
}


// ---------------- Discord ----------------

fn discord_tab(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    let mut changed = false;
    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Discord Rich Presence").strong());
        ui.label(RichText::new("Shows what you're playing on your Discord profile (Discord must be running on this computer).").small().color(p.weak));
        ui.add_space(6.0);
        changed |= ui.checkbox(&mut app.settings.discord_rpc, "Show STClient on my Discord profile").changed();
        ui.add_enabled_ui(app.settings.discord_rpc, |ui| {
            changed |= ui.checkbox(&mut app.settings.discord_show_name, "Show my STClient username (so people can add me as a friend)").changed();
            changed |= ui.checkbox(&mut app.settings.discord_show_server, "Show the server I'm playing on").changed();
        });
        if stclient::discord::app_id(&app.paths).is_none() {
            ui.add_space(6.0);
            ui.label(RichText::new("Discord status is not set up in this version yet (no Discord application ID).").small().color(p.warn));
        }
    });
    ui.add_space(8.0);
    if let Some(a) = app.discord_activity() {
        widgets::card(&p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Preview").strong());
            ui.horizontal(|ui| {
                if let Some(t) = &app.logo { ui.add(egui::Image::new(t).fit_to_exact_size(egui::vec2(56.0, 56.0)).rounding(8.0)); }
                ui.vertical(|ui| {
                    ui.label(RichText::new("STClient").strong());
                    ui.label(&a.details);
                    if !a.state.is_empty() { ui.label(&a.state); }
                    ui.label(RichText::new(&a.large_text).small().color(p.weak));
                });
            });
        });
    }
    if changed { app.save_settings(); }
}
