//! Settings -> Shared Storage: folders and files several instances use together (`stclient::shared`).
use crate::{widgets, App, Msg};
use eframe::egui::{self, RichText};
use stclient::{instance::Instance, shared::{self, Config, Entry, EntryStatus, Kind, Stats}};
use widgets::ToastKind;

#[derive(Default)]
pub struct State {
    pub cfg: Option<Config>,
    pub stats: Option<(Stats, Vec<EntryStatus>)>,
    pub loading: bool,
    pub working: bool,
    pub expanded: Option<String>,
}

/// Reloads the configuration and the link/size status in the background.
pub fn refresh(app: &mut App) {
    if app.set.storage.loading { return; }
    app.set.storage.loading = true;
    let p = app.paths.clone();
    app.spawn(async move {
        let r = tokio::task::spawn_blocking(move || { let c = Config::load(&p); let s = shared::status(&p, &c); (c, s) }).await;
        Msg::Apply(Box::new(move |a: &mut App| {
            a.set.storage.loading = false;
            if let Ok((c, s)) = r { a.set.storage.cfg = Some(c); a.set.storage.stats = Some(s); }
        }))
    });
}

/// Saves `cfg`, applies it to every instance, then refreshes. Problems become one toast.
fn apply(app: &mut App, cfg: Config, done: &str) {
    app.set.storage.working = true;
    app.set.storage.cfg = Some(cfg.clone());
    let p = app.paths.clone();
    let done = done.to_string();
    app.spawn(async move {
        let r = tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<String>> { cfg.save(&p)?; Ok(shared::apply_all(&p, &cfg)) }).await;
        Msg::Apply(Box::new(move |a: &mut App| {
            a.set.storage.working = false;
            match r {
                Ok(Ok(problems)) if problems.is_empty() => a.toast(ToastKind::Success, done),
                Ok(Ok(problems)) => {
                    for pr in &problems { a.log(format!("Shared storage: {pr}")); }
                    a.toast(ToastKind::Info, format!("{done}, with {} note(s): {}", problems.len(), problems.first().cloned().unwrap_or_default()));
                }
                Ok(Err(e)) => a.toast(ToastKind::Error, format!("Could not save shared storage: {}", crate::friendly(&e))),
                Err(e) => a.toast(ToastKind::Error, format!("Shared storage failed: {e}")),
            }
            refresh(a);
        }))
    });
}

/// Instances that would use `e` if it (or an instance override) were switched as given.
fn participants(app: &App, cfg: &Config, id: &str) -> Vec<Instance> {
    app.instances.iter().filter(|i| cfg.effective(&i.name, id)).cloned().collect()
}

/// Changes an entry or override; asks first, with the conflict warnings when something gets shared.
fn change(app: &mut App, new: Config, id: &str, turning_on: bool) {
    let Some(e) = new.get(id).cloned() else { return };
    let users = participants(app, &new, id);
    if turning_on {
        let mut body = format!("{} instance(s) will use one shared copy of '{}': {}.\n\nTheir existing files are moved into shared storage; nothing is deleted.",
            users.len(), e.rel, users.iter().map(|i| i.name.as_str()).collect::<Vec<_>>().join(", "));
        let warns = shared::compat_warnings(&app.paths, &e, &users);
        if !warns.is_empty() { body.push_str("\n\n⚠ "); body.push_str(&warns.join("\n\n⚠ ")); }
        let danger = warns.iter().any(|w| w.contains("crash") || w.contains("damage"));
        app.ask(format!("Share {}?", e.name), body, "Share", danger, None, move |a, _| apply(a, new, "Sharing updated"));
    } else {
        app.ask(format!("Stop sharing {}?", e.name), format!("Each instance that used the shared copy of '{}' gets its own copy back. Files kept aside earlier are restored.", e.rel),
            "Stop sharing", false, None, move |a, _| apply(a, new, "Sharing updated"));
    }
}

fn add_custom(app: &mut App, kind: Kind) {
    let start = app.selected().map(|i| i.game_dir(&app.paths)).unwrap_or_else(|| app.paths.instances());
    let picked = match kind {
        Kind::Folder => rfd::FileDialog::new().set_title("Folder to share").set_directory(&start).pick_folder(),
        Kind::File => rfd::FileDialog::new().set_title("File to share").set_directory(&start).pick_file(),
    };
    let Some(path) = picked else { return };
    let mut cfg = app.set.storage.cfg.clone().unwrap_or_else(|| Config::load(&app.paths));
    match shared::add_custom(&app.paths, &mut cfg, &path, kind) {
        Ok(e) => {
            if let Err(err) = cfg.save(&app.paths) { app.toast(ToastKind::Error, format!("{err:#}")); return; }
            app.set.storage.cfg = Some(cfg);
            app.set.storage.expanded = Some(e.id.clone());
            app.toast(ToastKind::Success, format!("Added '{}'. Switch it on to share it.", e.rel));
            refresh(app);
        }
        Err(err) => app.toast(ToastKind::Error, format!("{err:#}")),
    }
}

fn stat(ui: &mut egui::Ui, p: &crate::theme::Palette, value: String, label: &str) {
    let need = 140.0f32.max(ui.fonts(|f| f.layout_no_wrap(label.into(), egui::TextStyle::Small.resolve(ui.style()), p.weak).size().x) + 30.0);
    widgets::fit(ui, need);
    widgets::card(p).inner_margin(10.0).show(ui, |ui| {
        ui.set_min_width(110.0);
        ui.vertical(|ui| {
            ui.label(RichText::new(value).size(18.0).strong().color(p.primary));
            ui.label(RichText::new(label).small().color(p.weak));
        });
    });
}

pub fn tab(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    if app.set.storage.cfg.is_none() && !app.set.storage.loading { refresh(app); }
    ui.label(RichText::new("Choose folders and files that several instances use together. One copy is kept in STClient's shared folder and the instances link to it.").color(p.weak));
    ui.add_space(8.0);
    let busy = app.set.storage.working || app.set.storage.loading;
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(!busy, egui::Button::new("📁 Add Shared Folder")).clicked() { add_custom(app, Kind::Folder); }
        if ui.add_enabled(!busy, egui::Button::new("📄 Add Shared File")).clicked() { add_custom(app, Kind::File); }
        if ui.add_enabled(!busy, egui::Button::new("⟳ Refresh")).clicked() { refresh(app); }
        if ui.add_enabled(!busy, egui::Button::new("🔧 Repair links")).on_hover_text("Re-creates missing links and shared folders for every instance").clicked() {
            if let Some(c) = app.set.storage.cfg.clone() { apply(app, c, "Links checked"); }
        }
        if ui.button("📂 Open shared folder").clicked() {
            let d = shared::shared_root(&app.paths);
            let _ = std::fs::create_dir_all(&d);
            super::open_folder(&d);
        }
        if busy { ui.spinner(); }
    });
    ui.add_space(8.0);
    let Some(cfg) = app.set.storage.cfg.clone() else { widgets::skeleton_cards(ui, &p, 4, 54.0); return };
    let (stats, status) = app.set.storage.stats.clone().unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        stat(ui, &p, super::fmt_size(stats.total), "shared storage used");
        stat(ui, &p, super::fmt_size(stats.saved), "saved by sharing");
        stat(ui, &p, stats.folders.to_string(), "shared folders");
        stat(ui, &p, stats.files.to_string(), "shared files");
        stat(ui, &p, stats.instances.to_string(), "linked instances");
    });
    ui.add_space(10.0);
    for e in cfg.entries.clone() {
        let st = status.iter().find(|s| s.id == e.id).cloned().unwrap_or_default();
        entry_card(app, ui, &cfg, &e, &st, busy);
        ui.add_space(6.0);
    }
    ui.add_space(4.0);
    ui.label(RichText::new("Account and login files can never be shared. Deleting an instance removes only its links, never shared data. On Windows, folders use junctions and files use symbolic links when allowed (otherwise they are copied in before the game starts and back after it closes).").small().color(p.weak));
}

fn entry_card(app: &mut App, ui: &mut egui::Ui, cfg: &Config, e: &Entry, st: &EntryStatus, busy: bool) {
    let p = app.p;
    let (status, color) = if e.native() { ("Shared by STClient".to_string(), p.ok) }
        else if st.missing { ("Shared copy missing".into(), p.danger) }
        else if !st.broken.is_empty() { (format!("{} broken link(s)", st.broken.len()), p.danger) }
        else if !st.pending.is_empty() { (format!("{} waiting to link", st.pending.len()), p.warn) }
        else if !st.users.is_empty() { ("Active".into(), p.ok) }
        else if e.enabled { ("On (no instances)".into(), p.weak) }
        else { ("Off".into(), p.weak) };
    widgets::card(&p).inner_margin(10.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let mut on = e.enabled;
            let toggle = ui.add_enabled(!busy && !e.native(), egui::Checkbox::without_text(&mut on))
                .on_hover_text(if e.native() { "STClient always keeps this once for all instances" } else if e.enabled { "Stop sharing" } else { "Share between instances" });
            if toggle.changed() {
                let mut new = cfg.clone();
                if let Some(x) = new.entries.iter_mut().find(|x| x.id == e.id) { x.enabled = on; }
                change(app, new, &e.id, on);
            }
            ui.label(if e.kind == Kind::Folder { "📁" } else { "📄" });
            // leave room for the status and buttons on the right; long paths are cut with "…"
            let right = if e.builtin { 230.0 } else { 300.0 };
            let left_w = (ui.available_width() - right).max(120.0);
            ui.vertical(|ui| {
                ui.set_max_width(left_w);
                ui.horizontal(|ui| {
                    ui.set_max_width(left_w);
                    ui.label(RichText::new(&e.name).strong());
                    if !e.builtin { ui.label(RichText::new("custom").small().color(p.secondary)); }
                    widgets::trunc(ui, RichText::new(if e.kind == Kind::Folder { format!("{}/", e.rel) } else { e.rel.clone() }).monospace().small().color(p.weak));
                });
                let original = if e.native() { "STClient data folder (same for every instance)".to_string() }
                    else { e.origin.clone().unwrap_or_else(|| format!("<instance>/game/{}", e.rel)) };
                widgets::trunc(ui, RichText::new(format!("Original: {original}")).small().color(p.weak)).on_hover_text(&original);
                let at = shared::dest(&app.paths, e).display().to_string();
                widgets::trunc(ui, RichText::new(format!("Shared at: {at}")).small().color(p.weak)).on_hover_text(at);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !e.builtin && ui.add_enabled(!busy, egui::Button::new(RichText::new("Remove").color(p.danger))).clicked() {
                    let (id, name) = (e.id.clone(), e.name.clone());
                    app.ask(format!("Remove {name}?"), "Every instance that uses it gets its own copy back first. Then the shared copy is deleted (it is kept if no instance received a copy).",
                        "Remove", true, None, move |a, _| remove(a, id));
                }
                let open = app.set.storage.expanded.as_deref() == Some(e.id.as_str());
                if !e.native() && ui.button(if open { "Instances ▴" } else { "Instances ▾" }).clicked() {
                    app.set.storage.expanded = if open { None } else { Some(e.id.clone()) };
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new(&status).color(color).strong());
                    let users = if e.native() { app.instances.len() } else { st.users.len() };
                    let mut line = format!("{users} instance(s) · {}", super::fmt_size(st.size));
                    if let Some(m) = st.method.filter(|_| !e.native()) { line.push_str(&format!(" · {}", m.label())); }
                    let r = ui.label(RichText::new(line).small().color(p.weak));
                    if !st.users.is_empty() && !e.native() { r.on_hover_text(st.users.join("\n")); }
                    if st.conflicts > 0 { ui.label(RichText::new(format!("{} file(s) kept aside", st.conflicts)).small().color(p.warn)); }
                });
            });
        });
        if app.set.storage.expanded.as_deref() == Some(e.id.as_str()) && !e.native() {
            ui.separator();
            ui.label(RichText::new("Per instance (overrides the switch above):").small().color(p.weak));
            for inst in app.instances.clone() {
                let cur = cfg.overrides.get(&inst.name).and_then(|m| m.get(&e.id)).copied();
                let using = st.users.contains(&inst.name);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&inst.name).strong());
                    let loader = inst.loader.as_ref().map(|l| super::cap(&l.kind)).unwrap_or_else(|| "Vanilla".into());
                    ui.label(RichText::new(format!("{} {loader}", inst.mc_version)).small().color(p.weak));
                    if using { ui.label(RichText::new("linked").small().color(p.ok)); }
                    if st.broken.contains(&inst.name) { ui.label(RichText::new("broken link").small().color(p.danger)); }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut pick = cur;
                        let label = |v: Option<bool>| match v { None => format!("Default ({})", if e.enabled { "on" } else { "off" }), Some(true) => "Always share".into(), Some(false) => "Never share".into() };
                        ui.add_enabled_ui(!busy, |ui| {
                            egui::ComboBox::from_id_salt(("share-ovr", &e.id, &inst.name)).width(150.0).selected_text(label(cur)).show_ui(ui, |ui| {
                                for v in [None, Some(true), Some(false)] { ui.selectable_value(&mut pick, v, label(v)); }
                            });
                        });
                        if pick != cur {
                            let mut new = cfg.clone();
                            new.set_override(&inst.name, &e.id, pick);
                            let was = cfg.effective(&inst.name, &e.id);
                            let now = new.effective(&inst.name, &e.id);
                            if was == now { apply(app, new, "Saved"); } else { change(app, new, &e.id, now); }
                        }
                    });
                });
            }
        }
    });
}

fn remove(app: &mut App, id: String) {
    let Some(mut cfg) = app.set.storage.cfg.clone() else { return };
    app.set.storage.working = true;
    let p = app.paths.clone();
    app.spawn(async move {
        let r = tokio::task::spawn_blocking(move || -> anyhow::Result<(Config, Option<std::path::PathBuf>)> {
            let kept = shared::remove_entry(&p, &mut cfg, &id)?;
            cfg.save(&p)?;
            Ok((cfg, kept))
        }).await;
        Msg::Apply(Box::new(move |a: &mut App| {
            a.set.storage.working = false;
            match r {
                Ok(Ok((c, kept))) => {
                    a.set.storage.cfg = Some(c);
                    match kept {
                        Some(path) => a.toast(ToastKind::Info, format!("Removed. No instance used it, so its data was kept at {}", path.display())),
                        None => a.toast(ToastKind::Success, "Removed; every instance has its own copy again"),
                    }
                }
                Ok(Err(e)) => a.toast(ToastKind::Error, format!("Could not remove it: {}", crate::friendly(&e))),
                Err(e) => a.toast(ToastKind::Error, format!("{e}")),
            }
            refresh(a);
        }))
    });
}

#[cfg(test)]
pub fn change_for_test(app: &mut App, new: Config) { change(app, new, "saves", true); }
