//! Content: Modrinth + CurseForge browser (mods, resource packs, shaders) and community uploads.
use crate::{arr, s, widgets, App, Msg};
use eframe::egui::{self, RichText};
use serde_json::Value;
use stclient::{instance::Instance, library, mods::{self, Kind, Project, Source}};
use widgets::ToastKind;

#[derive(PartialEq, Clone, Copy, Default, Debug)]
pub enum Tab { #[default] Mods, ResourcePacks, Shaders, Community }

#[derive(Default)]
pub struct State {
    pub tab: Tab,
    pub query: String,
    /// None = both Modrinth and CurseForge
    pub source: Option<Source>,
    pub category: Option<String>,
    pub target: Option<String>,
    pub results: Vec<Project>,
    pub warnings: Vec<String>,
    pub searching: bool,
    pub offset: u32,
    pub more: bool,
    pub dirty: bool,
    pub installing: Vec<String>,
    pub detail: Option<Project>,
    pub hide_incompatible: bool,
    pub started: bool,
    // community uploads
    pub uploads: Option<Vec<Value>>,
    pub up_query: String,
    pub publish_open: bool,
    pub pub_file: Option<std::path::PathBuf>,
    pub pub_title: String,
    pub pub_desc: String,
    pub pub_kind: String,
    pub pub_version: String,
    pub apply_msg: String,
    pub can_apply: Option<bool>,
}

fn kind_of(t: Tab) -> Kind { match t { Tab::ResourcePacks => Kind::Resourcepack, Tab::Shaders => Kind::Shader, _ => Kind::Mod } }

fn target(app: &App) -> Option<Instance> {
    let n = app.content.target.clone().or_else(|| app.settings.selected_instance.clone())?;
    app.instances.iter().find(|i| i.name == n).cloned()
}

pub fn search(app: &mut App, append: bool) {
    if !append { app.content.offset = 0; app.content.results.clear(); app.content.detail = None; }
    let inst = target(app);
    let filter = mods::Filter {
        query: app.content.query.clone(),
        kind: kind_of(app.content.tab),
        mc_version: inst.as_ref().map(|i| i.mc_version.clone()),
        loader: inst.as_ref().and_then(|i| i.loader.as_ref().map(|l| l.kind.clone())),
        category: app.content.category.clone(),
    };
    let (h, key, src, off) = (app.http.clone(), mods::cf_key(&app.paths), app.content.source, app.content.offset);
    app.content.offset += mods::PAGE;
    app.content.searching = true;
    app.content.dirty = false;
    app.spawn(async move {
        let (projects, warnings) = mods::search_all(&h, key.as_deref(), src, &filter, off).await;
        Msg::Apply(Box::new(move |a: &mut App| {
            a.content.searching = false;
            a.content.more = projects.len() as u32 >= mods::PAGE / 2;
            // skip duplicates (same project from a later page)
            for p in projects { if !a.content.results.iter().any(|r| r.source == p.source && r.id == p.id) { a.content.results.push(p); } }
            a.content.warnings = warnings;
        }))
    });
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    let tabs = [(Tab::Mods, "Mods".to_string()), (Tab::ResourcePacks, "Resource Packs".into()), (Tab::Shaders, "Shaders".into()), (Tab::Community, "Community uploads".into())];
    if let Some(t) = app.section_tabs(ui, "content", app.content.tab, &tabs) {
        app.content.tab = t;
        app.content.category = None;
        app.content.dirty = true;
    }
    if app.content.tab == Tab::Community { return community(app, ui); }

    // toolbar
    let inst = target(app);
    ui.horizontal_wrapped(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut app.content.query).hint_text(format!("🔍 Search {}", kind_of(app.content.tab).label().to_lowercase())).desired_width(260.0));
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { app.content.dirty = true; }
        let src_label = app.content.source.map(|s| s.label()).unwrap_or("Both");
        widgets::fit(ui, widgets::combo_w(ui));
        egui::ComboBox::from_id_salt("src").selected_text(src_label).show_ui(ui, |ui| {
            let before = app.content.source;
            ui.selectable_value(&mut app.content.source, None, "Both");
            for s in Source::ALL { ui.selectable_value(&mut app.content.source, Some(s), s.label()); }
            if before != app.content.source { app.content.dirty = true; }
        });
        let cat = app.content.category.clone().map(|c| super::cap(&c.replace('-', " "))).unwrap_or_else(|| "All categories".into());
        widgets::fit(ui, widgets::combo_w(ui));
        egui::ComboBox::from_id_salt("cat").selected_text(cat).height(320.0).show_ui(ui, |ui| {
            let before = app.content.category.clone();
            ui.selectable_value(&mut app.content.category, None, "All categories");
            for c in mods::categories(kind_of(app.content.tab)) { ui.selectable_value(&mut app.content.category, Some(c.to_string()), super::cap(&c.replace('-', " "))); }
            if before != app.content.category { app.content.dirty = true; }
        });
        widgets::fit(ui, 70.0 + widgets::combo_w(ui));
        ui.label("Install to");
        let names: Vec<String> = app.instances.iter().map(|i| i.name.clone()).collect();
        let cur = inst.as_ref().map(|i| i.name.clone()).unwrap_or_else(|| "no instance".into());
        egui::ComboBox::from_id_salt("target").selected_text(&cur).show_ui(ui, |ui| {
            for n in names { if ui.selectable_label(cur == n, &n).clicked() { app.content.target = Some(n); app.content.dirty = true; } }
        });
        widgets::fit(ui, 140.0);
        ui.checkbox(&mut app.content.hide_incompatible, "only compatible");
        widgets::fit(ui, 80.0);
        if widgets::primary(ui, &p, "Search").clicked() { app.content.dirty = true; }
    });
    if let Some(i) = &inst {
        let l = i.loader.as_ref().map(|l| super::cap(&l.kind)).unwrap_or_else(|| "Vanilla".into());
        ui.label(RichText::new(format!("Showing results for Minecraft {} · {l}", i.mc_version)).small().color(p.weak));
        if app.content.tab == Tab::Mods && i.loader.is_none() {
            ui.label(RichText::new("This instance has no mod loader. Install Fabric, Quilt, Forge or NeoForge in the instance settings to use mods.").small().color(p.warn));
        }
    }
    for w in app.content.warnings.clone() { ui.label(RichText::new(format!("⚠ {w}")).small().color(p.warn)); }
    if (app.content.dirty || !app.content.started) && !app.content.searching { app.content.started = true; search(app, false); }
    ui.add_space(6.0);
    let detail_open = app.content.detail.is_some();
    if detail_open {
        egui::SidePanel::right("content-detail").resizable(true).default_width(340.0).frame(egui::Frame::none().inner_margin(egui::Margin { left: 12.0, ..Default::default() }))
            .show_inside(ui, |ui| detail_panel(app, ui, inst.as_ref()));
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if app.content.searching && app.content.results.is_empty() { widgets::skeleton_cards(ui, &p, 6, 64.0); return; }
        if app.content.results.is_empty() { widgets::empty_state(ui, &p, "No results", "Try another search, category or source."); return; }
        let kind = kind_of(app.content.tab);
        let results = app.content.results.clone();
        for pr in results {
            let compat = pr.compatible(inst.as_ref().map(|i| i.mc_version.as_str()), inst.as_ref().and_then(|i| i.loader.as_ref().map(|l| l.kind.as_str())), kind);
            if app.content.hide_incompatible && compat == Some(false) { continue; }
            result_row(app, ui, &pr, compat, inst.as_ref());
            ui.add_space(6.0);
        }
        if app.content.more {
            ui.vertical_centered(|ui| {
                if app.content.searching { ui.spinner(); } else if ui.button("Load more").clicked() { search(app, true); }
            });
        }
    });
}

fn installed_in(inst: Option<&Instance>, pr: &Project) -> bool {
    let src = match pr.source { Source::Modrinth => "modrinth", Source::CurseForge => "curseforge" };
    inst.map_or(false, |i| i.installed.iter().any(|m| m.source == src && m.id == pr.id))
}

fn result_row(app: &mut App, ui: &mut egui::Ui, pr: &Project, compat: Option<bool>, inst: Option<&Instance>) {
    let p = app.p;
    let selected = app.content.detail.as_ref().map_or(false, |d| d.id == pr.id);
    let resp = widgets::click_frame(ui, widgets::card(&p).inner_margin(10.0).fill(if selected { p.card_hover } else { p.card }), |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let tex = pr.icon_url.clone().and_then(|u| app.url_image(&u));
            match tex {
                Some(t) => { ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(52.0, 52.0)).rounding(8.0)); }
                None => widgets::skeleton(ui, &p, egui::vec2(52.0, 52.0)),
            }
            let key = format!("{:?}:{}", pr.source, pr.id);
            widgets::row_with_actions(ui, egui::Align::Center, |ui| {
                if installed_in(inst, pr) { ui.label(RichText::new("Installed").color(p.ok)); }
                else if app.content.installing.contains(&key) { ui.spinner(); }
                else {
                    let no_loader = app.content.tab == Tab::Mods && inst.map_or(false, |i| i.loader.is_none());
                    let r = widgets::primary_if(ui, &p, "Install", inst.is_some() && compat != Some(false) && !no_loader);
                    let r = if no_loader { r.on_hover_text("This instance has no mod loader") } else { r };
                    if r.clicked() { install(app, pr.clone()); }
                }
            }, |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    widgets::trunc(ui, RichText::new(&pr.title).strong().size(15.5));
                    widgets::trunc(ui, RichText::new(format!("by {} · {}", pr.author, pr.source.label())).small().color(p.weak));
                    let d: String = pr.description.chars().take(160).collect();
                    widgets::trunc(ui, RichText::new(d).color(p.weak));
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("⬇ {}", mods::fmt_count(pr.downloads))).small().color(p.weak));
                        match compat {
                            Some(true) => { ui.label(RichText::new("✔ compatible").small().color(p.ok)); }
                            Some(false) => { ui.label(RichText::new("✖ not for this version/loader").small().color(p.danger)); }
                            None => {}
                        }
                        // categories only while there is room for them
                        for c in pr.categories.iter().take(4) {
                            if ui.available_width() < 90.0 { break; }
                            ui.label(RichText::new(c.replace('-', " ")).small().background_color(p.card_hover));
                        }
                    });
                });
            });
        });
    }).response;
    if resp.clicked() { app.content.detail = Some(pr.clone()); }
}

fn detail_panel(app: &mut App, ui: &mut egui::Ui, inst: Option<&Instance>) {
    let p = app.p;
    let Some(pr) = app.content.detail.clone() else { return };
    ui.horizontal(|ui| {
        if let Some(t) = pr.icon_url.clone().and_then(|u| app.url_image(&u)) { ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(64.0, 64.0)).rounding(10.0)); }
        widgets::row_with_actions(ui, egui::Align::Min, |ui| {
            if ui.button("✖").on_hover_text("Close").clicked() { app.content.detail = None; }
        }, |ui| {
            ui.vertical(|ui| {
                ui.add(egui::Label::new(RichText::new(&pr.title).strong().size(18.0)).wrap());
                widgets::trunc(ui, RichText::new(format!("by {} · {}", pr.author, pr.source.label())).color(p.weak));
            });
        });
    });
    ui.add_space(6.0);
    egui::ScrollArea::vertical().id_salt("detail-scroll").show(ui, |ui| {
        ui.label(&pr.description);
        ui.add_space(6.0);
        ui.label(RichText::new(format!("{} downloads", mods::fmt_count(pr.downloads))).color(p.weak));
        if !pr.categories.is_empty() { ui.label(format!("Categories: {}", pr.categories.join(", "))); }
        if !pr.loaders.is_empty() { ui.label(format!("Loaders: {}", pr.loaders.iter().map(|l| super::cap(l)).collect::<Vec<_>>().join(", "))); }
        if !pr.game_versions.is_empty() {
            let mut v = pr.game_versions.clone();
            v.reverse();
            let shown: Vec<String> = v.into_iter().take(12).collect();
            ui.label(format!("Minecraft: {}{}", shown.join(", "), if pr.game_versions.len() > 12 { " …" } else { "" }));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if installed_in(inst, &pr) { ui.label(RichText::new("Installed in this instance").color(p.ok)); }
            else if widgets::primary_if(ui, &p, "Install", inst.is_some()).clicked() { install(app, pr.clone()); }
            if ui.button("Open website").clicked() { super::open_url(&pr.url); }
        });
    });
}

fn install(app: &mut App, pr: Project) {
    let Some(inst) = target(app) else { app.toast(ToastKind::Error, "Create or select an instance first"); return };
    let kind = kind_of(app.content.tab);
    let key = format!("{:?}:{}", pr.source, pr.id);
    app.content.installing.push(key.clone());
    let (p, h, cf) = (app.paths.clone(), app.http.clone(), mods::cf_key(&app.paths));
    let title = pr.title.clone();
    app.spawn(async move {
        let r = async {
            let items = mods::install(&p, &h, cf.as_deref(), pr.source, &pr.id, kind, &inst).await?;
            let n = items.len();
            Instance::record(&p, &inst.name, items)?;
            anyhow::Ok(n)
        }.await;
        Msg::Apply(Box::new(move |a: &mut App| {
            a.content.installing.retain(|k| k != &key);
            a.refresh();
            match r {
                Ok(n) => a.toast(ToastKind::Success, if n > 1 { format!("Installed {title} and {} dependencies", n - 1) } else { format!("Installed {title}") }),
                Err(e) => a.toast(ToastKind::Error, format!("{title}: {}", crate::friendly(&e))),
            }
        }))
    });
}

// ------------------------------------------------------------------ community uploads (existing feature)

fn load_uploads(app: &mut App) {
    app.content.uploads = Some(vec![]);
    let q = app.content.up_query.clone();
    app.cm("Community uploads", move |c| async move { c.lock().await.search_uploads(&q, None).await }, |a, v| a.content.uploads = Some(arr(v)));
    if app.me.is_some() && !app.is_creator() {
        app.cm("~", |c| async move { c.lock().await.my_standing_can_apply().await }, |a, ok| a.content.can_apply = Some(ok));
    }
}

fn community(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    if app.online == Some(false) { widgets::empty_state(ui, &p, "No internet connection.", "Community uploads need a connection."); return; }
    if app.content.uploads.is_none() || app.content.dirty { app.content.dirty = false; load_uploads(app); }
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut app.content.up_query).hint_text("🔍 Search uploads").desired_width(260.0));
        if (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Search").clicked() { load_uploads(app); }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if app.is_creator() && widgets::primary(ui, &p, "+ Upload").clicked() { app.content.publish_open = true; }
        });
    });
    // creator application
    if app.me.is_some() && !app.is_creator() {
        widgets::subtle(&p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            match app.content.can_apply {
                Some(false) => { ui.label(RichText::new("You cannot apply to become a creator right now (pending application or suspended).").color(p.weak)); }
                _ => {
                    ui.label("Want to share your own mods and instances? Apply to become a creator.");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut app.content.apply_msg).hint_text("tell the admins what you make").desired_width(320.0));
                        if ui.add_enabled(app.content.apply_msg.trim().len() >= 3, egui::Button::new("Apply")).clicked() {
                            let m = std::mem::take(&mut app.content.apply_msg);
                            app.cm("Application", move |c| async move { c.lock().await.apply_creator(m.trim()).await },
                                |a, ()| { a.content.can_apply = Some(false); a.toast(ToastKind::Success, "Application sent. You will get a notification when it is reviewed."); });
                        }
                    });
                }
            }
        });
    }
    ui.add_space(6.0);
    let list = app.content.uploads.clone().unwrap_or_default();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if list.is_empty() { widgets::empty_state(ui, &p, "Nothing here yet", "Uploads from STClient creators show up here."); }
        for u in list {
            widgets::card(&p).inner_margin(10.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(s(&u, "title")).strong());
                            ui.label(RichText::new(super::cap(&s(&u, "kind"))).small().color(p.secondary));
                            ui.label(RichText::new(format!("v{}", s(&u, "version"))).small().color(p.weak));
                        });
                        ui.label(RichText::new(s(&u, "description").chars().take(200).collect::<String>()).color(p.weak));
                        let mc: Vec<String> = u["mc_versions"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
                        ui.label(RichText::new(format!("⬇ {} · {}", u["downloads"].as_u64().unwrap_or(0), mc.join(", "))).small().color(p.weak));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if app.me.is_some() && ui.small_button("⚑").on_hover_text("Report").clicked() { app.report = Some(("upload".into(), s(&u, "id"), s(&u, "title"))); }
                        super::likes::button(app, ui, "upload", &s(&u, "id"), u["likes"].as_u64().unwrap_or(0), &s(&u, "creator_id"), false);
                        if widgets::primary_if(ui, &p, "Install", target(app).is_some()).clicked() {
                            let (paths, id, title) = (app.paths.clone(), s(&u, "id"), s(&u, "title"));
                            let inst = target(app).unwrap();
                            app.cm("Install", move |c| async move {
                                let item = library::install_upload(&paths, &mut *c.lock().await, &inst, &id).await?;
                                Instance::record(&paths, &inst.name, vec![item])
                            }, move |a, ()| { a.refresh(); a.toast(ToastKind::Success, format!("Installed {title}")); });
                        }
                    });
                });
            });
            ui.add_space(5.0);
        }
    });
    publish_dialog(app, ui.ctx());
}

fn publish_dialog(app: &mut App, ctx: &egui::Context) {
    if !app.content.publish_open { return; }
    let p = app.p;
    let mut open = true;
    let mut go = false;
    if app.content.pub_kind.is_empty() { app.content.pub_kind = "mod".into(); app.content.pub_version = "1.0.0".into(); }
    egui::Window::new("Upload to STClient").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0)).show(ctx, |ui| {
        ui.set_width(420.0);
        ui.horizontal(|ui| {
            if ui.button("Choose file…").clicked() { app.content.pub_file = rfd::FileDialog::new().add_filter("Mod / pack", &["jar", "zip", "mrpack"]).pick_file(); }
            ui.label(app.content.pub_file.as_ref().and_then(|f| f.file_name()).map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| "no file (max 50 MB)".into()));
        });
        ui.add(egui::TextEdit::singleline(&mut app.content.pub_title).hint_text("title"));
        ui.add(egui::TextEdit::multiline(&mut app.content.pub_desc).hint_text("description").desired_rows(3));
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("pubkind").selected_text(super::cap(&app.content.pub_kind)).show_ui(ui, |ui| {
                for k in ["mod", "resourcepack", "shader", "modpack"] { ui.selectable_value(&mut app.content.pub_kind, k.to_string(), super::cap(k)); }
            });
            ui.add(egui::TextEdit::singleline(&mut app.content.pub_version).desired_width(80.0));
        });
        let inst = target(app);
        ui.label(RichText::new(format!("Minecraft {} · {}", inst.as_ref().map(|i| i.mc_version.clone()).unwrap_or_default(),
            inst.as_ref().and_then(|i| i.loader.as_ref().map(|l| l.kind.clone())).unwrap_or_else(|| "any loader".into()))).small().color(p.weak));
        let ok = app.content.pub_file.is_some() && app.content.pub_title.trim().len() >= 3;
        if widgets::primary_if(ui, &p, "Publish", ok).clicked() { go = true; }
    });
    if go {
        let f = app.content.pub_file.take().unwrap();
        let (t, d, k, v) = (app.content.pub_title.clone(), app.content.pub_desc.clone(), app.content.pub_kind.clone(), app.content.pub_version.clone());
        let inst = target(app);
        let mcs: Vec<String> = inst.as_ref().map(|i| vec![i.mc_version.clone()]).unwrap_or_default();
        let loaders: Vec<String> = inst.and_then(|i| i.loader.map(|l| vec![l.kind])).unwrap_or_default();
        app.cm("Upload", move |c| async move { c.lock().await.publish(&f, &k, &t, &d, &v, &mcs, &loaders).await },
            |a, _| { a.content.pub_title.clear(); a.content.pub_desc.clear(); a.content.dirty = true; a.toast(ToastKind::Success, "Published"); });
        app.content.publish_open = false;
    } else if !open { app.content.publish_open = false; }
}
