//! Library: community instances (one-click full install) and the Create/publish flow.
use crate::{arr, s, widgets, App, Msg, Section};
use eframe::egui::{self, Color32, RichText};
use serde_json::Value;
use stclient::{instance::Instance, library::{self, PublishMeta, PublishSource}, mods};
use widgets::ToastKind;

/// Library subtabs. Everyone sees Default and Community; admins also see Manage defaults.
#[derive(PartialEq, Clone, Copy, Default, Debug)]
pub enum Tab { #[default] Default, Community, Manage }

#[derive(PartialEq, Clone, Copy, Default)]
pub enum SrcKind { #[default] Instance, Folder, Archive }

#[derive(Default)]
pub struct State {
    pub loaded: bool,
    pub loading: bool,
    pub error: Option<String>,
    pub list: Vec<Value>,
    pub query: String,
    pub tab: Tab,
    /// Entry ids whose Default flag is being changed.
    pub toggling: Vec<String>,
    pub detail: Option<Value>,
    pub installing: Vec<String>,
    // create
    pub creating: bool,
    pub src_kind: SrcKind,
    pub src_instance: String,
    pub src_path: Option<std::path::PathBuf>,
    pub name: String,
    pub desc: String,
    pub mc: String,
    pub loader: Option<String>,
    pub snaps: bool,
    pub banner_file: Option<std::path::PathBuf>,
    pub banner_color: [u8; 3],
    pub use_color: bool,
    pub publishing: bool,
    /// Publish into Default (admins only).
    pub publish_default: bool,
    /// Publish as a new version of this entry of mine (players who installed it get offered the update).
    pub replaces: Option<(String, String)>,
    pub my_entries: Option<Vec<Value>>,
    /// Update checks of installed Library instances: instance name -> newer entry (None = up to date).
    pub latest: std::collections::HashMap<String, Option<Value>>,
    pub updating_inst: Option<String>,
}

impl State {
    pub fn start_create(&mut self, inst: Option<&Instance>, as_default: bool) {
        self.creating = true;
        self.publish_default = as_default;
        self.src_kind = SrcKind::Instance;
        if let Some(i) = inst {
            self.src_instance = i.name.clone();
            self.name = i.name.clone();
            self.mc = i.mc_version.clone();
            self.loader = i.loader.as_ref().map(|l| l.kind.clone());
        }
        if self.banner_color == [0, 0, 0] { self.banner_color = [67, 160, 71]; }
    }
}

fn load(app: &mut App) {
    app.lib.loading = true;
    app.lib.loaded = true;
    app.lib.error = None;
    let q = app.lib.query.clone();
    let default = match app.lib.tab { Tab::Default => Some(true), Tab::Community => Some(false), Tab::Manage => None };
    app.spawn({
        let c = app.community.clone();
        async move {
            let r = c.lock().await.library_search(&q, None, default).await;
            Msg::Apply(Box::new(move |a: &mut App| {
                a.lib.loading = false;
                match r {
                    Ok(v) => { a.lib.list = arr(v); a.online = Some(true); }
                    Err(e) => {
                        let m = crate::friendly(&e);
                        if m == "No internet connection." { a.online = Some(false); }
                        a.lib.error = Some(m);
                    }
                }
            }))
        }
    });
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    if app.lib.creating { return create(app, ui); }
    let p = app.p;
    let subtitle = match app.lib.tab {
        Tab::Default => "Instances picked by the STClient team. One click installs everything.",
        Tab::Community => "Complete instances shared by the community. One click installs everything.",
        Tab::Manage => "Add instances to Default, or move Library entries in and out of Default.",
    };
    super::header(ui, &p, "Library", subtitle, |ui| {
        if app.lib.tab == Tab::Manage {
            if widgets::primary(ui, &p, "+ Add default").clicked() { let sel = app.selected().cloned(); app.lib.start_create(sel.as_ref(), true); }
        } else if app.is_creator() && widgets::primary(ui, &p, "+ Create").clicked() { let sel = app.selected().cloned(); app.lib.start_create(sel.as_ref(), false); }
        if ui.add_enabled(!app.lib.loading, egui::Button::new("⟳")).on_hover_text("Refresh").clicked() { load(app); }
    });
    let mut tabs = vec![(Tab::Default, "Default".to_string()), (Tab::Community, "Community".to_string())];
    if app.is_admin() { tabs.push((Tab::Manage, "Manage defaults".to_string())); }
    if !tabs.iter().any(|(t, _)| *t == app.lib.tab) { app.lib.tab = Tab::Default; app.lib.loaded = false; }
    if let Some(t) = app.section_tabs(ui, "library", app.lib.tab, &tabs) {
        if t != app.lib.tab { app.lib.tab = t; app.lib.detail = None; app.lib.list.clear(); app.lib.loaded = false; }
    }
    if app.online == Some(false) && !app.lib.loading {
        widgets::empty_state(ui, &p, "No internet connection.", "The Library needs a connection. Your installed instances still work offline.");
        if ui.vertical_centered(|ui| ui.button("Try again")).inner.clicked() { app.check_online(); load(app); }
        return;
    }
    if !app.lib.loaded { load(app); }
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut app.lib.query).hint_text("🔍 Search the Library").desired_width(280.0));
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { load(app); }
        if ui.button("Search").clicked() { load(app); }
    });
    if let Some(e) = app.lib.error.clone() { ui.label(RichText::new(e).color(p.danger)); }
    ui.add_space(8.0);

    if app.lib.detail.is_some() {
        egui::SidePanel::right("lib-detail").resizable(true).default_width(360.0).frame(egui::Frame::none().inner_margin(egui::Margin { left: 12.0, ..Default::default() }))
            .show_inside(ui, |ui| detail(app, ui));
    }
    if app.lib.tab == Tab::Manage { return manage(app, ui); }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if app.lib.loading && app.lib.list.is_empty() { widgets::skeleton_cards(ui, &p, 4, 150.0); return; }
        if app.lib.list.is_empty() { widgets::empty_state(ui, &p, "Nothing found", "Try another search."); return; }
        let w = ui.available_width();
        let cols = ((w / 340.0).floor() as usize).clamp(1, 4);
        let cw = (w - (cols as f32 - 1.0) * 12.0) / cols as f32;
        for row in app.lib.list.clone().chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for e in row { entry_card(app, ui, e, cw); }
            });
            ui.add_space(12.0);
        }
    });
}

fn hex(c: &str) -> Option<Color32> {
    let c = c.strip_prefix('#')?;
    if c.len() != 6 { return None; }
    let v = u32::from_str_radix(c, 16).ok()?;
    Some(Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

fn paint_banner(app: &mut App, ui: &egui::Ui, rect: egui::Rect, e: &Value, rounding: egui::Rounding) {
    if let Some(t) = app.library_banner(e) {
        let mut mesh = egui::Mesh::with_texture(t.id());
        let ts = t.size_vec2();
        let scale = (rect.width() / ts.x).max(rect.height() / ts.y);
        let (uw, uh) = (rect.width() / (ts.x * scale), rect.height() / (ts.y * scale));
        let uv = egui::Rect::from_min_max(egui::pos2((1.0 - uw) / 2.0, (1.0 - uh) / 2.0), egui::pos2((1.0 + uw) / 2.0, (1.0 + uh) / 2.0));
        mesh.add_rect_with_uv(rect, uv, Color32::WHITE);
        ui.painter().add(egui::epaint::RectShape { rect, rounding, fill: Color32::WHITE, stroke: egui::Stroke::NONE, blur_width: 0.0, fill_texture_id: t.id(), uv });
    } else if let Some(c) = e["banner_color"].as_str().and_then(hex) {
        ui.painter().rect_filled(rect, rounding, c);
    } else {
        let tex = app.banner_for(&s(e, "mc_version"), e["loader"].as_str());
        ui.painter().add(egui::epaint::RectShape { rect, rounding, fill: Color32::WHITE, stroke: egui::Stroke::NONE, blur_width: 0.0, fill_texture_id: tex.id(),
            uv: egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)) });
    }
}

fn entry_card(app: &mut App, ui: &mut egui::Ui, e: &Value, w: f32) {
    let p = app.p;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 250.0), egui::Sense::click());
    let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let r = rect.translate(egui::vec2(0.0, -2.0 * hover));
    ui.painter().rect(r, 12.0, p.card, egui::Stroke::new(1.0f32, if hover > 0.0 { p.primary.gamma_multiply(0.5 + 0.5 * hover) } else { p.border }));
    // YouTube-like wide banner (16:9 crop of a 2560x1440 style image, shown 2.3:1 in the card)
    let br = egui::Rect::from_min_size(r.min, egui::vec2(r.width(), (r.width() / 2.3).min(140.0)));
    paint_banner(app, ui, br, e, egui::Rounding { nw: 12.0, ne: 12.0, sw: 0.0, se: 0.0 });
    let painter = ui.painter().with_clip_rect(r);
    let y = br.bottom() + 16.0;
    let inner = r.width() - 28.0;
    let fit = |pos: egui::Pos2, align, text: String, size: f32, color, w: f32| widgets::paint_text_fit(&painter, pos, align, text, egui::FontId::proportional(size), color, w);
    fit(egui::pos2(r.left() + 14.0, y), egui::Align2::LEFT_CENTER, s(e, "name"), 16.0, p.text, inner);
    let loader = e["loader"].as_str().map(super::cap).unwrap_or_else(|| "Vanilla".into());
    fit(egui::pos2(r.left() + 14.0, y + 21.0), egui::Align2::LEFT_CENTER, format!("Minecraft {} · {loader}", s(e, "mc_version")), 13.0, p.weak, inner);
    let likes = app.likes.counts.get(&s(e, "id")).copied().unwrap_or(e["likes"].as_u64().unwrap_or(0));
    let stats = if e["is_default"] == true { format!("⬇ {}", mods::fmt_count(e["downloads"].as_u64().unwrap_or(0))) }
        else { format!("♥ {}   ⬇ {}", mods::fmt_count(likes), mods::fmt_count(e["downloads"].as_u64().unwrap_or(0))) };
    // stats on the right first, so the creator name gets only the room that is left
    let sr = fit(egui::pos2(r.right() - 14.0, y + 41.0), egui::Align2::RIGHT_CENTER, stats, 13.0, p.weak, inner * 0.5);
    let creator_col = e["role_color"].as_str().and_then(hex).unwrap_or(p.weak);
    fit(egui::pos2(r.left() + 14.0, y + 41.0), egui::Align2::LEFT_CENTER, format!("by {}", s(e, "creator_name")), 13.0, creator_col, (sr.left() - r.left() - 24.0).max(20.0));
    fit(egui::pos2(r.left() + 14.0, y + 62.0), egui::Align2::LEFT_CENTER, s(e, "description").replace('\n', " "), 12.5, p.weak, inner);
    let painter = ui.painter();
    if e["is_default"] == true {
        let badge = egui::Rect::from_min_size(br.min + egui::vec2(10.0, 10.0), egui::vec2(70.0, 20.0));
        painter.rect_filled(badge, 10.0, Color32::from_black_alpha(150));
        painter.text(badge.center(), egui::Align2::CENTER_CENTER, "★ Default", egui::FontId::proportional(11.5), Color32::WHITE);
    }
    if resp.clicked() { app.lib.detail = Some(e.clone()); }
}

fn detail(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    let Some(e) = app.lib.detail.clone() else { return };
    ui.horizontal(|ui| { ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| if ui.button("✖").clicked() { app.lib.detail = None; }); });
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ui.available_width() / 2.3), egui::Sense::hover());
    paint_banner(app, ui, rect, &e, egui::Rounding::same(10.0));
    ui.add_space(6.0);
    ui.label(RichText::new(s(&e, "name")).size(20.0).strong());
    ui.horizontal(|ui| {
        ui.label(RichText::new("by").color(p.weak));
        let creator = s(&e, "creator_name");
        if ui.link(RichText::new(&creator).color(e["role_color"].as_str().and_then(hex).unwrap_or(p.primary))).clicked() && app.me.is_some() {
            super::social::open_profile(app, &creator);
        }
    });
    let loader = e["loader"].as_str().map(|l| format!("{} {}", super::cap(l), e["loader_version"].as_str().unwrap_or(""))).unwrap_or_else(|| "Vanilla".into());
    ui.label(RichText::new(format!("Minecraft {} · {loader}", s(&e, "mc_version"))).color(p.weak));
    let parts = e["part_count"].as_u64().unwrap_or(0);
    let mods_n = e["mods"].as_array().map_or(0, |m| m.len());
    let size = e["total_size"].as_u64().map(super::fmt_size).unwrap_or_default();
    ui.label(RichText::new(format!("{mods_n} projects · {} downloads{}", e["downloads"].as_u64().unwrap_or(0), if parts > 0 { format!(" · {size} of files") } else { String::new() })).small().color(p.weak));
    ui.add_space(6.0);
    let id = s(&e, "id");
    ui.horizontal(|ui| {
        if app.lib.installing.contains(&id) { ui.spinner(); ui.label("Installing…"); }
        else if widgets::primary(ui, &p, "⬇ Install").clicked() { install(app, &e); }
        super::likes::button(app, ui, "library", &id, e["likes"].as_u64().unwrap_or(0), &s(&e, "creator_id"), e["is_default"] == true);
        if app.me.is_some() && ui.button("⚑ Report").clicked() { app.report = Some(("library".into(), id.clone(), s(&e, "name"))); }
    });
    ui.add_space(6.0);
    egui::ScrollArea::vertical().id_salt("libdesc").show(ui, |ui| {
        ui.label(s(&e, "description"));
        if mods_n > 0 {
            ui.add_space(8.0);
            ui.label(RichText::new("Included projects").strong());
            for m in e["mods"].as_array().into_iter().flatten().take(200) {
                let n = m["title"].as_str().or(m["name"].as_str()).unwrap_or("?");
                ui.label(RichText::new(format!("• {n}")).small());
            }
        }
    });
}

/// Admins: every Library entry with a switch to move it in or out of Default.
fn manage(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if app.lib.loading && app.lib.list.is_empty() { ui.spinner(); return; }
        if app.lib.list.is_empty() { widgets::empty_state(ui, &p, "Nothing found", "Use + Add default to publish an instance straight into Default."); return; }
        for e in app.lib.list.clone() {
            let id = s(&e, "id");
            let is_default = e["is_default"] == true;
            widgets::subtle(&p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                widgets::row_with_actions(ui, egui::Align::Center, |ui| {
                    if app.lib.toggling.contains(&id) { ui.spinner(); }
                    else if ui.button(if is_default { "Remove from Default" } else { "Add to Default" }).clicked() { set_default(app, &id, !is_default); }
                }, |ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            if is_default { ui.label(RichText::new("★ Default").small().color(p.primary)); }
                            widgets::trunc(ui, RichText::new(s(&e, "name")).strong());
                        });
                        let loader = e["loader"].as_str().map(super::cap).unwrap_or_else(|| "Vanilla".into());
                        widgets::trunc(ui, RichText::new(format!("Minecraft {} · {loader} · by {} · ⬇ {}", s(&e, "mc_version"), s(&e, "creator_name"),
                            mods::fmt_count(e["downloads"].as_u64().unwrap_or(0)))).small().color(p.weak));
                    });
                });
            });
            ui.add_space(6.0);
        }
    });
}

fn set_default(app: &mut App, id: &str, value: bool) {
    app.lib.toggling.push(id.to_string());
    let id = id.to_string();
    let c = app.community.clone();
    app.spawn(async move {
        let r = c.lock().await.admin_set_library_default(&id, value).await;
        Msg::Apply(Box::new(move |a: &mut App| {
            a.lib.toggling.retain(|x| x != &id);
            match r {
                Ok(()) => {
                    if let Some(e) = a.lib.list.iter_mut().find(|e| e["id"].as_str() == Some(id.as_str())) { e["is_default"] = Value::Bool(value); }
                    a.toast(ToastKind::Success, if value { "Added to Default" } else { "Removed from Default" });
                }
                Err(e) => a.toast(ToastKind::Error, format!("Could not change Default: {}", crate::friendly(&e))),
            }
        }))
    });
}

fn install(app: &mut App, e: &Value) {
    let id = s(e, "id");
    let name = Instance::unique_name(&app.paths, &s(e, "name"));
    app.lib.installing.push(id.clone());
    let (p, h, cf, c) = (app.paths.clone(), app.http.clone(), mods::cf_key(&app.paths), app.community.clone());
    let n2 = name.clone();
    let id2 = id.clone();
    app.spawn(async move {
        let r = library::install(&p, &h, &mut *c.lock().await, cf.as_deref(), &id2, &n2).await;
        Msg::Apply(Box::new(move |a: &mut App| {
            a.lib.installing.retain(|x| x != &id);
            a.refresh();
            match r {
                Ok(warn) => {
                    a.settings.selected_instance = Some(name.clone());
                    a.save_settings();
                    a.toast(ToastKind::Success, format!("Installed '{name}'"));
                    for w in warn.into_iter().take(5) { a.toast(ToastKind::Error, w); }
                }
                Err(e) => a.toast(ToastKind::Error, format!("Install failed: {}", crate::friendly(&e))),
            }
        }))
    });
}

fn create(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    if ui.button("‹ Library").clicked() { app.lib.creating = false; return; }
    let title = if app.lib.publish_default { "Add to Default" } else { "Publish to the Library" };
    super::header(ui, &p, title, "Everything is public as soon as you publish. Uploads are limited to 50 MB per file (large instances are split automatically).", |_| {});
    if app.online == Some(false) { ui.label(RichText::new("No internet connection.").color(p.danger)); }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        widgets::card(&p).show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(640.0));
            ui.label(RichText::new("1. What do you want to publish?").strong());
            ui.horizontal(|ui| {
                ui.selectable_value(&mut app.lib.src_kind, SrcKind::Instance, "One of my instances");
                ui.selectable_value(&mut app.lib.src_kind, SrcKind::Folder, "A folder");
                ui.selectable_value(&mut app.lib.src_kind, SrcKind::Archive, "A modpack file");
            });
            match app.lib.src_kind {
                SrcKind::Instance => {
                    let names: Vec<_> = app.instances.iter().map(|i| (i.name.clone(), i.mc_version.clone(), i.loader.as_ref().map(|l| l.kind.clone()))).collect();
                    egui::ComboBox::from_id_salt("pubinst").selected_text(if app.lib.src_instance.is_empty() { "choose…" } else { &app.lib.src_instance }).show_ui(ui, |ui| {
                        for (n, mc, l) in names {
                            if ui.selectable_label(app.lib.src_instance == n, &n).clicked() {
                                app.lib.src_instance = n.clone();
                                if app.lib.name.is_empty() { app.lib.name = n; }
                                app.lib.mc = mc; app.lib.loader = l;
                            }
                        }
                    });
                }
                SrcKind::Folder | SrcKind::Archive => {
                    ui.horizontal(|ui| {
                        if ui.button("Choose…").clicked() {
                            app.lib.src_path = if app.lib.src_kind == SrcKind::Folder { rfd::FileDialog::new().pick_folder() }
                                else { rfd::FileDialog::new().add_filter("Modpack", &["zip", "mrpack"]).pick_file() };
                            if let Some(d) = app.lib.src_path.clone().filter(|_| app.lib.src_kind == SrcKind::Folder) {
                                // fill in version/loader from the folder when it is recognisable
                                if let Ok(det) = stclient::importer::inspect(&d) {
                                    if let Some(c) = det.instances.first() {
                                        if let Some(v) = &c.mc_version { app.lib.mc = v.clone(); }
                                        if c.loader.is_some() { app.lib.loader = c.loader.clone(); }
                                        if app.lib.name.is_empty() { app.lib.name = c.name.clone(); }
                                    }
                                }
                            }
                        }
                        ui.label(app.lib.src_path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "nothing chosen".into()));
                    });
                }
            }
            ui.add_space(10.0);
            ui.label(RichText::new("2. Banner").strong());
            ui.label(RichText::new("A wide image (like a YouTube banner, 2560×1440 or 16:9) or a solid colour.").small().color(p.weak));
            ui.horizontal(|ui| {
                ui.radio_value(&mut app.lib.use_color, false, "Image");
                ui.radio_value(&mut app.lib.use_color, true, "Solid colour");
            });
            if app.lib.use_color {
                ui.color_edit_button_srgb(&mut app.lib.banner_color);
            } else {
                ui.horizontal(|ui| {
                    if ui.button("Choose image…").clicked() { app.lib.banner_file = rfd::FileDialog::new().add_filter("Image", &["png", "jpg", "jpeg", "webp"]).pick_file(); }
                    ui.label(app.lib.banner_file.as_ref().and_then(|f| f.file_name()).map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| "none (a banner is generated)".into()));
                });
            }
            // preview
            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width().min(560.0), 120.0), egui::Sense::hover());
            if app.lib.use_color {
                ui.painter().rect_filled(rect, 10.0, crate::theme::rgb(app.lib.banner_color));
            } else if let Some(f) = app.lib.banner_file.clone() {
                let key = format!("preview:{}", f.display());
                if let Some(t) = app.image(&key, move || async move { Ok(tokio::fs::read(f).await?) }) { crate::art::paint_cover(ui.painter(), rect, &t, 10.0, Color32::WHITE); }
            } else {
                let (mc, l) = (app.lib.mc.clone(), app.lib.loader.clone());
                let t = app.banner_for(&mc, l.as_deref());
                crate::art::paint_cover(ui.painter(), rect, &t, 10.0, Color32::WHITE);
            }
            ui.add_space(10.0);
            ui.label(RichText::new("3. Details").strong());
            egui::Grid::new("pubgrid").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                ui.label("Name"); ui.add(egui::TextEdit::singleline(&mut app.lib.name).desired_width(360.0)); ui.end_row();
                ui.label("Description"); ui.add(egui::TextEdit::multiline(&mut app.lib.desc).desired_rows(4).desired_width(360.0)); ui.end_row();
                ui.label("Update of");
                if app.lib.my_entries.is_none() {
                    app.lib.my_entries = Some(vec![]);
                    let me = app.me.as_ref().map(|m| s(m, "id")).unwrap_or_default();
                    app.cm("~", move |c| async move { c.lock().await.library_search("", None, None).await }, move |a, v| {
                        a.lib.my_entries = Some(arr(v).into_iter().filter(|e| s(e, "creator_id") == me).collect());
                    });
                }
                let mine = app.lib.my_entries.clone().unwrap_or_default();
                let cur = app.lib.replaces.as_ref().map(|r| r.1.clone()).unwrap_or_else(|| "Nothing (new instance)".into());
                egui::ComboBox::from_id_salt("lib-replaces").width(360.0).selected_text(cur).show_ui(ui, |ui| {
                    if ui.selectable_label(app.lib.replaces.is_none(), "Nothing (new instance)").clicked() { app.lib.replaces = None; }
                    for e in &mine {
                        let (id, n) = (s(e, "id"), s(e, "name"));
                        if ui.selectable_label(app.lib.replaces.as_ref().map(|r| &r.0) == Some(&id), &n).clicked() { app.lib.replaces = Some((id, n)); }
                    }
                }).response.on_hover_text("Publishing as an update replaces your old entry. Players who installed it get an Update button and keep their worlds.");
                ui.end_row();
                ui.label("Minecraft");
                let (r, s) = (app.versions.clone(), app.snapshots.clone());
                super::version_combo(ui, "pubver", &mut app.lib.mc, &r, &s, &mut app.lib.snaps);
                ui.end_row();
                ui.label("Loader"); super::loader_combo(ui, "publoader", &mut app.lib.loader); ui.end_row();
            });
            if app.is_admin() {
                ui.add_space(6.0);
                ui.checkbox(&mut app.lib.publish_default, "Publish to Default (instead of Community)");
            }
            ui.add_space(10.0);
            let src_ok = match app.lib.src_kind { SrcKind::Instance => !app.lib.src_instance.is_empty(), _ => app.lib.src_path.is_some() };
            let ok = src_ok && app.lib.name.trim().len() >= 3 && !app.lib.mc.is_empty() && !app.lib.publishing;
            ui.horizontal(|ui| {
                if widgets::primary_if(ui, &p, if app.lib.publishing { "Publishing…" } else { "Publish" }, ok).clicked() { publish(app); }
                if app.lib.publishing { ui.spinner(); }
            });
        });
    });
}

fn publish(app: &mut App) {
    let l = &app.lib;
    let src = match l.src_kind {
        SrcKind::Instance => PublishSource::Instance(l.src_instance.clone()),
        SrcKind::Folder => PublishSource::Folder(l.src_path.clone().unwrap()),
        SrcKind::Archive => PublishSource::Archive(l.src_path.clone().unwrap()),
    };
    let meta = PublishMeta {
        name: l.name.trim().to_string(),
        description: l.desc.trim().to_string(),
        mc_version: l.mc.clone(),
        loader: l.loader.clone(),
        loader_version: if l.src_kind == SrcKind::Instance { app.instances.iter().find(|i| i.name == l.src_instance).and_then(|i| i.loader.as_ref().map(|x| x.version.clone())) } else { None },
        banner_image: if l.use_color { None } else { l.banner_file.clone() },
        banner_color: if l.use_color { Some(format!("#{:02x}{:02x}{:02x}", l.banner_color[0], l.banner_color[1], l.banner_color[2])) } else { None },
        is_default: l.publish_default && app.is_admin(),
    };
    app.lib.publishing = true;
    let replaces = app.lib.replaces.take();
    app.lib.my_entries = None;
    let (p, c) = (app.paths.clone(), app.community.clone());
    app.spawn(async move {
        let r = library::publish_full(&p, &mut *c.lock().await, src, meta).await;
        let r = match (r, replaces) {
            (Ok(new_id), Some((old, _))) => c.lock().await.library_replace(&old, &new_id).await.map(|_| new_id).map_err(|e| e.context("published, but could not mark it as an update")),
            (r, _) => r,
        };
        Msg::Apply(Box::new(move |a: &mut App| {
            a.lib.publishing = false;
            match r {
                Ok(_) => {
                    a.toast(ToastKind::Success, if a.lib.publish_default { "Added to Default" } else { "Published to the Library" });
                    if a.lib.publish_default { a.lib.tab = Tab::Default; }
                    a.lib.creating = false;
                    a.lib.name.clear(); a.lib.desc.clear(); a.lib.banner_file = None; a.lib.src_path = None;
                    a.lib.loaded = false;
                    a.go(Section::Library);
                }
                Err(e) => a.toast(ToastKind::Error, format!("Publish failed: {}", crate::friendly(&e))),
            }
        }))
    });
}


// ---------------- updates of installed Library instances ----------------

/// Checks once whether the creator published a newer version of this instance.
pub fn check_latest(app: &mut App, inst: &Instance) {
    let Some(lid) = inst.library_id.clone() else { return };
    if app.lib.latest.contains_key(&inst.name) { return; }
    app.lib.latest.insert(inst.name.clone(), None);
    let n = inst.name.clone();
    app.cm("~", move |c| async move { c.lock().await.library_latest(&lid).await }, move |a, v| {
        if let Some(e) = &v { a.log(format!("{n}: Library update available ({})", s(e, "name"))); }
        a.lib.latest.insert(n, v);
    });
}

/// "An update is available" bar for an installed Library instance.
pub fn update_offer(app: &mut App, ui: &mut egui::Ui, inst: &Instance) {
    check_latest(app, inst);
    let Some(Some(e)) = app.lib.latest.get(&inst.name).cloned() else { return };
    let p = app.p;
    widgets::card(&p).fill(p.primary.gamma_multiply(0.12)).stroke(egui::Stroke::new(1.0f32, p.primary)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(format!("⬆ Update available for {}", inst.name)).strong().color(p.primary));
                let loader = e["loader"].as_str().map(super::cap).unwrap_or_else(|| "Vanilla".into());
                ui.label(RichText::new(format!("New version: {} · Minecraft {} · {loader}. Your worlds, settings and screenshots are kept.", s(&e, "name"), s(&e, "mc_version"))).small().color(p.weak));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if app.lib.updating_inst.as_deref() == Some(&inst.name) { ui.spinner(); ui.label("Updating…"); return; }
                if ui.small_button("Not now").clicked() { app.lib.latest.insert(inst.name.clone(), None); }
                let can = app.playing.as_deref() != Some(&inst.name) && app.lib.updating_inst.is_none();
                if widgets::primary_if(ui, &p, "Update", can).clicked() { update_installed(app, inst.name.clone(), s(&e, "id")); }
            });
        });
    });
    ui.add_space(8.0);
}

fn update_installed(app: &mut App, inst: String, new_id: String) {
    app.lib.updating_inst = Some(inst.clone());
    let (p, h, cf, c) = (app.paths.clone(), app.http.clone(), mods::cf_key(&app.paths), app.community.clone());
    app.spawn(async move {
        let r = library::update_instance(&p, &h, &mut *c.lock().await, cf.as_deref(), &inst, &new_id).await;
        Msg::Apply(Box::new(move |a: &mut App| {
            a.lib.updating_inst = None;
            a.refresh();
            match r {
                Ok(w) => {
                    a.lib.latest.insert(inst.clone(), None);
                    a.toast(ToastKind::Success, format!("Updated {inst}"));
                    for x in w.into_iter().take(5) { a.toast(ToastKind::Error, x); }
                }
                Err(e) => a.toast(ToastKind::Error, format!("Update failed: {}", crate::friendly(&e))),
            }
        }))
    });
}
