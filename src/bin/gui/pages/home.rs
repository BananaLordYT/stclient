//! Home: Play button, selected instance, account, recent instances, updates and announcements.
use crate::{art, s, widgets, App, Section};
use eframe::egui::{self, RichText};

#[derive(Default, PartialEq, Clone, Copy, Debug)]
pub enum Tab { #[default] Overview, Logs }

#[derive(Default)]
pub struct State { pub tab: Tab }

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    // The Logs subtab appears once a game has been started.
    if app.game.output.is_some() {
        let running = app.playing.is_some();
        let tabs = [(Tab::Overview, "Home".to_string()), (Tab::Logs, if running { "Logs ●".into() } else { "Logs".into() })];
        if let Some(t) = app.section_tabs(ui, "home", app.home.tab, &tabs) { app.home.tab = t; }
        if app.home.tab == Tab::Logs { super::game::logs(app, ui); return; }
    } else {
        app.home.tab = Tab::Overview;
    }
    let p = app.p;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        // announcement from the owner (System Settings)
        let expired = app.sys["announcement_until"].as_u64().map_or(false, |u| crate::now_secs() >= u);
        if let Some(a) = app.sys["announcement"].as_str().filter(|a| !a.trim().is_empty() && !expired) {
            widgets::card(&p).fill(p.primary.gamma_multiply(0.12)).stroke(egui::Stroke::new(1.0f32, p.primary)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("📣 Announcement").strong().color(p.primary));
                ui.label(a);
            });
            ui.add_space(10.0);
        }
        // update ready
        if let Some(st) = app.update.staged.clone() {
            if !app.update.dismissed {
                widgets::card(&p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(format!("STClient {} is ready", st.version)).strong());
                            let notes = app.update.available.as_ref().map(|a| a.notes.clone()).unwrap_or_default();
                            ui.label(RichText::new(if notes.is_empty() { "Verified and downloaded. Restart to install it.".into() } else { notes }).color(p.weak));
                            if stclient::updater::deb_install() { ui.label(RichText::new("Your system will ask for your password to install it.").small().color(p.weak)); }
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Later").on_hover_text("It will be installed the next time STClient starts").clicked() { app.update.dismissed = true; }
                            let busy = app.update.installing;
                            if widgets::primary_if(ui, &p, if busy { "Installing…" } else { "Restart now" }, !busy).clicked() { app.restart_to_update(); }
                        });
                    });
                });
                ui.add_space(10.0);
            }
        }

        // update available, but installed with the .deb package (cannot update itself)
        if let (None, Some(av)) = (app.update.staged.clone(), app.update.available.clone()) {
            if !app.update.dismissed {
                widgets::card(&p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(format!("STClient {} is out", av.version)).strong());
                            ui.label(RichText::new("You installed STClient with the .deb package: download the new .deb and open it to update.").color(p.weak));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Later").clicked() { app.update.dismissed = true; }
                            if widgets::primary(ui, &p, "Download .deb").clicked() { super::open_url("https://stclient.run.place/downloads/direct-deb/"); }
                        });
                    });
                });
                ui.add_space(10.0);
            }
        }
        // hero: selected instance with banner + PLAY
        let sel = app.selected().cloned();
        if let Some(i) = &sel { super::library::update_offer(app, ui, i); }
        let hero_h = 230.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), hero_h), egui::Sense::hover());
        let banner = sel.as_ref().and_then(|i| custom_banner(app, i));
        let tex = banner.unwrap_or_else(|| {
            let (mc, l) = sel.as_ref().map(|i| (i.mc_version.clone(), i.loader.as_ref().map(|l| l.kind.clone()))).unwrap_or((app.latest.0.clone(), None));
            app.banner_for(&mc, l.as_deref())
        });
        art::paint_cover(ui.painter(), rect, &tex, 14.0, egui::Color32::WHITE);
        // dark gradient for legible text
        let mut mesh = egui::Mesh::default();
        let (top, bot) = (egui::Color32::from_black_alpha(10), egui::Color32::from_black_alpha(190));
        mesh.colored_vertex(rect.left_top(), top); mesh.colored_vertex(rect.right_top(), top);
        mesh.colored_vertex(rect.right_bottom(), bot); mesh.colored_vertex(rect.left_bottom(), bot);
        mesh.add_triangle(0, 1, 2); mesh.add_triangle(0, 2, 3);
        ui.painter().add(egui::Shape::mesh(mesh));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(22.0)).layout(egui::Layout::bottom_up(egui::Align::LEFT)));
        match &sel {
            Some(inst) => {
                child.horizontal(|ui| {
                    if app.playing.is_some() {
                        if widgets::kill_button(ui, &p, "KILL", true, 250.0).on_hover_text("Stop the running game").clicked() { super::instances::confirm_kill(app); }
                    } else if widgets::play_button(ui, &p, "PLAY", true, 250.0).clicked() { super::instances::launch(app, inst.name.clone()); }
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.add_space(14.0);
                        let other: Vec<String> = app.instances.iter().map(|i| i.name.clone()).collect();
                        let mut pick = app.settings.selected_instance.clone().unwrap_or_default();
                        egui::ComboBox::from_id_salt("home-inst").selected_text(RichText::new(&pick).strong()).width(220.0).show_ui(ui, |ui| {
                            for n in &other { ui.selectable_value(&mut pick, n.clone(), n); }
                        });
                        if Some(&pick) != app.settings.selected_instance.as_ref() { app.settings.selected_instance = Some(pick); app.save_settings(); }
                    });
                });
                child.add_space(8.0);
                let loader = inst.loader.as_ref().map(|l| format!(" · {} {}", super::cap(&l.kind), l.version)).unwrap_or_default();
                child.label(RichText::new(format!("Minecraft {}{} · {} · playing as {}", inst.mc_version, loader, super::fmt_playtime(inst.playtime_secs), app.player_name())).color(egui::Color32::from_gray(220)));
                art::pixel_heading(&mut child, &inst.name.chars().take(28).collect::<String>(), 3.0, egui::Color32::WHITE);
            }
            None => {
                child.horizontal(|ui| {
                    if widgets::primary(ui, &p, "Create an instance").clicked() { app.inst.view = super::instances::View::Create; app.go(Section::Instances); }
                    if ui.button("Import from another launcher").clicked() { super::instances::open_import(app); app.go(Section::Instances); }
                    if ui.button("Browse the Library").clicked() { app.go(Section::Library); }
                });
                child.add_space(6.0);
                child.label(RichText::new("You have no instances yet.").color(egui::Color32::from_gray(225)));
                art::pixel_heading(&mut child, "WELCOME", 4.0, egui::Color32::WHITE);
            }
        }
        ui.add_space(16.0);

        ui.columns(2, |cols| {
            // recent instances
            let ui = &mut cols[0];
            ui.label(RichText::new("Recent instances").strong().size(16.0));
            ui.add_space(4.0);
            let mut recent: Vec<_> = app.instances.clone();
            recent.sort_by(|a, b| b.last_played.cmp(&a.last_played).then(b.created.cmp(&a.created)));
            if recent.is_empty() { ui.label(RichText::new("Nothing here yet.").color(p.weak)); }
            for inst in recent.iter().take(5) {
                let selected = app.settings.selected_instance.as_deref() == Some(&inst.name);
                let r = widgets::card(&p).inner_margin(8.0).fill(if selected { p.primary.gamma_multiply(0.1) } else { p.card }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        super::instances::icon(app, ui, inst, 34.0);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&inst.name).strong());
                            let l = inst.loader.as_ref().map(|l| super::cap(&l.kind)).unwrap_or_else(|| "Vanilla".into());
                            ui.label(RichText::new(format!("{} · {l} · {}", inst.mc_version, super::fmt_playtime(inst.playtime_secs))).small().color(p.weak));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add_enabled(app.playing.is_none(), egui::Button::new("▶")).on_hover_text("Play").clicked() { super::instances::launch(app, inst.name.clone()); }
                        });
                    });
                }).response.interact(egui::Sense::click());
                if r.clicked() { app.settings.selected_instance = Some(inst.name.clone()); app.save_settings(); }
                ui.add_space(4.0);
            }

            // servers and worlds of the selected instance
            if let Some(inst) = &sel {
                ui.add_space(10.0);
                ui.label(RichText::new("Jump back in").strong().size(16.0));
                ui.add_space(4.0);
                super::game::recents(app, ui, inst, 4);
            }

            // account + status
            let ui = &mut cols[1];
            ui.label(RichText::new("Account").strong().size(16.0));
            ui.add_space(4.0);
            widgets::card(&p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let active = app.accounts.iter().find(|a| a.active).map(|a| (a.username.clone(), a.local));
                ui.horizontal(|ui| {
                    match app.skin.clone() {
                        Some((t, d, _)) => { super::settings::draw_head(ui, &t, d, 36.0); }
                        None => { widgets::avatar(ui, None, &app.player_name(), 36.0, None); }
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new(app.player_name()).strong());
                        ui.label(RichText::new(match &active { Some((_, false)) => "Microsoft account", Some((_, true)) => "Local account (offline)", None => "No Minecraft account (offline name)" }).small().color(p.weak));
                    });
                });
                ui.separator();
                match &app.me {
                    Some(me) => {
                        ui.label(format!("STClient: {}", s(me, "username")));
                        let (n, r) = (app.counts.unread_messages, app.counts.pending_requests);
                        if n + r > 0 {
                            if ui.link(format!("{n} unread messages · {r} friend requests")).clicked() { app.go(Section::Social); }
                        } else { ui.label(RichText::new("No new messages").small().color(p.weak)); }
                    }
                    None => {
                        ui.label(RichText::new("Not signed in to STClient. Social features need a free STClient account.").small().color(p.weak));
                        if ui.button("Sign in or register").clicked() { app.set.tab = super::settings::Tab::Accounts; app.go(Section::Settings); }
                    }
                }
                if app.online == Some(false) { ui.label(RichText::new("No internet connection. Offline play still works.").color(p.warn)); }
            });
            ui.add_space(8.0);
            if app.playing.is_some() || !stclient::progress::snapshot().is_empty() {
                ui.label(RichText::new("Activity").strong().size(16.0));
                for t in stclient::progress::snapshot().iter().take(3) {
                    ui.label(RichText::new(&t.label).small());
                    widgets::progress(ui, &p, t.fraction(), 6.0);
                }
                if let Some(n) = &app.playing { ui.label(RichText::new(format!("{n} is running")).color(p.ok)); }
            }
        });
    });
}

/// Custom banner image of an instance, loaded from disk once.
pub fn custom_banner(app: &mut App, inst: &stclient::instance::Instance) -> Option<egui::TextureHandle> {
    let path = inst.banner_path(&app.paths)?;
    let stamp = std::fs::metadata(&path).and_then(|m| m.modified()).ok().map(|t| t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)).unwrap_or(0);
    let key = format!("instbanner:{}:{stamp}", path.display());
    app.image(&key, move || async move { Ok(tokio::fs::read(path).await?) })
}
