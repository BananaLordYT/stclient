//! Content: Modrinth + CurseForge browser (mods, resource packs, shaders) and community uploads.
use crate::{arr, s, widgets, App, Msg};
use eframe::egui::{self, RichText};
use serde_json::Value;
use stclient::{detect::{self, Detected}, instance::Instance, library, mods::{self, Kind, Project, Source}};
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
    /// The open dialog: publishing a new file, or editing one of my uploads.
    pub form: Option<Form>,
    pub mine_open: bool,
    pub mine: Option<Result<Vec<Value>, String>>,
    pub mine_dirty: bool,
    pub mine_loading: bool,
    pub apply_msg: String,
    pub can_apply: Option<bool>,
}

impl State {
    /// Signed in or out: "My uploads" and an open form belong to the account before.
    pub fn account_changed(&mut self) {
        self.mine = None;
        self.mine_open = false;
        self.mine_loading = false;
        self.form = None;
    }
}

/// Minecraft versions and loaders being edited (`targets_editor`).
#[derive(Default, Clone)]
pub struct Targets {
    pub mc: Vec<String>,
    pub loaders: Vec<String>,
    typed: String,
    error: Option<String>,
}

impl Targets {
    /// From a row of the uploads table.
    pub fn of(u: &Value) -> Self { Self { mc: strings(&u["mc_versions"]), loaders: strings(&u["loaders"]), ..Default::default() } }
}

#[derive(Default, Clone)]
pub struct Form {
    /// Some = editing this upload; None = publishing `file`.
    pub id: Option<String>,
    pub file: Option<std::path::PathBuf>,
    /// The picked file is being read.
    pub reading: bool,
    pub too_big: bool,
    pub kind: String,
    pub title: String,
    pub desc: String,
    pub version: String,
    pub targets: Targets,
    pub notes: Vec<String>,
    /// What was last filled in by itself. Text the creator changed is not replaced by another file's.
    pub auto: Detected,
}

impl Form {
    fn edit(u: &Value) -> Self {
        Self { id: Some(s(u, "id")), kind: s(u, "kind"), title: s(u, "title"), desc: s(u, "description"), version: s(u, "version"), targets: Targets::of(u), ..Default::default() }
    }

    pub fn fill(&mut self, d: Detected) {
        for (cur, was, new) in [(&mut self.title, &self.auto.title, &d.title), (&mut self.desc, &self.auto.description, &d.description), (&mut self.version, &self.auto.version, &d.version)] {
            if cur.trim().is_empty() || cur == was { *cur = new.clone(); }
        }
        self.kind = d.kind.clone();
        self.targets = Targets { mc: d.mc_versions.clone(), loaders: d.loaders.clone(), ..Default::default() };
        self.notes = d.notes.clone();
        self.auto = d;
    }

    /// Why this cannot be published or saved yet.
    pub fn problem(&self) -> Option<String> {
        if self.id.is_none() {
            let Some(f) = &self.file else { return Some("Choose a file first.".into()) };
            if self.reading { return Some("Reading the file…".into()); }
            if self.too_big { return Some("This file is larger than 50 MB.".into()); }
            if self.kind.is_empty() { return Some("Choose what kind of file this is.".into()); }
            let ext = f.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            let allowed = detect::extensions(&self.kind);
            if !allowed.contains(&ext.as_str()) { return Some(format!("A {} must be a .{} file.", kind_label(&self.kind).to_lowercase(), allowed.join(" or ."))); }
        }
        let title = self.title.trim().chars().count();
        if title < 3 { return Some("The title needs at least 3 characters.".into()); }
        if title > detect::MAX_TITLE { return Some(format!("The title is too long ({title} of {} characters).", detect::MAX_TITLE)); }
        let desc = self.desc.trim().chars().count();
        if desc > detect::MAX_DESCRIPTION { return Some(format!("The description is too long ({desc} of {} characters).", detect::MAX_DESCRIPTION)); }
        if self.version.trim().is_empty() { return Some("Enter a version number.".into()); }
        None
    }
}

fn strings(v: &Value) -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect() }

fn kind_label(k: &str) -> String { if k == "resourcepack" { "Resource pack".into() } else { super::cap(k) } }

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
    if app.content.mine_open {
        my_uploads(app, ui);
        form_dialog(app, ui.ctx());
        return;
    }
    if app.content.uploads.is_none() || app.content.dirty { app.content.dirty = false; load_uploads(app); }
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut app.content.up_query).hint_text("🔍 Search uploads").desired_width(260.0));
        if (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Search").clicked() { load_uploads(app); }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !app.is_creator() { return; }
            if widgets::primary(ui, &p, "+ Upload").clicked() { app.content.form = Some(Form::default()); }
            let r = ui.button("My uploads");
            widgets::test_hook(ui, "my-uploads", &r);
            if r.clicked() { app.content.mine_open = true; app.content.mine_dirty = true; }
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
                ui.horizontal(|ui| widgets::row_with_actions(ui, egui::Align::Center, |ui| {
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
                }, |ui| upload_info(ui, &p, &u)));
            });
            ui.add_space(5.0);
        }
    });
    form_dialog(app, ui.ctx());
}

/// Title, one line of description, and what the upload is for.
fn upload_info(ui: &mut egui::Ui, p: &crate::theme::Palette, u: &Value) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        widgets::trunc(ui, RichText::new(s(u, "title")).strong());
        let desc = s(u, "description");
        if !desc.trim().is_empty() {
            let r = widgets::one_line(ui, &desc, p.weak);
            widgets::test_hook(ui, "upload-description", &r);
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(kind_label(&s(u, "kind"))).small().color(p.secondary));
            let mut parts = vec![format!("v{}", s(u, "version").trim_start_matches(['v', 'V'])), format!("⬇ {}", u["downloads"].as_u64().unwrap_or(0))];
            let loaders: Vec<String> = strings(&u["loaders"]).iter().map(|l| super::cap(l)).collect();
            if !loaders.is_empty() { parts.push(loaders.join(", ")); }
            let mc = strings(&u["mc_versions"]);
            if !mc.is_empty() { parts.push(mc.join(", ")); }
            widgets::trunc(ui, RichText::new(parts.join(" · ")).small().color(p.weak));
        });
    });
}

// ------------------------------------------------------------------ my uploads

fn load_mine(app: &mut App) {
    app.content.mine_dirty = false;
    app.content.mine_loading = true;
    let (c, gen) = (app.community.clone(), app.me_gen);
    app.spawn(async move {
        let r = c.lock().await.my_uploads().await;
        Msg::Apply(Box::new(move |a: &mut App| {
            if a.me_gen != gen { return; } // another account by now
            a.content.mine_loading = false;
            a.content.mine = Some(r.map(arr).map_err(|e| crate::friendly(&e)));
        }))
    });
}

fn my_uploads(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    if (app.content.mine.is_none() || app.content.mine_dirty) && !app.content.mine_loading { load_mine(app); }
    ui.horizontal(|ui| {
        if ui.button("← All uploads").clicked() { app.content.mine_open = false; }
        ui.label(RichText::new("My uploads").strong().size(16.0));
        if app.content.mine_loading { ui.spinner(); }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if app.is_creator() && widgets::primary(ui, &p, "+ Upload").clicked() { app.content.form = Some(Form::default()); }
        });
    });
    ui.add_space(6.0);
    let list = match app.content.mine.clone() {
        None => return widgets::skeleton_cards(ui, &p, 3, 64.0),
        Some(Err(e)) => {
            widgets::empty_state(ui, &p, "Could not load your uploads", &e);
            ui.vertical_centered(|ui| if ui.button("Try again").clicked() { app.content.mine = None; });
            return;
        }
        Some(Ok(list)) => list,
    };
    egui::ScrollArea::vertical().id_salt("my-uploads").auto_shrink([false, false]).show(ui, |ui| {
        if list.is_empty() { widgets::empty_state(ui, &p, "You have not uploaded anything yet", "Press + Upload to share a mod, resource pack, shader or modpack."); }
        for u in list {
            widgets::card(&p).inner_margin(10.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| widgets::row_with_actions(ui, egui::Align::Center, |ui| {
                    if u["status"] == "removed" {
                        ui.label(RichText::new("Removed by staff").small().color(p.danger));
                        return;
                    }
                    let r = ui.button("🗑 Delete");
                    widgets::test_hook(ui, "upload-delete", &r);
                    if r.clicked() { ask_delete(app, &u); }
                    let r = ui.button("✏ Edit");
                    widgets::test_hook(ui, "upload-edit", &r);
                    if r.clicked() { app.content.form = Some(Form::edit(&u)); }
                }, |ui| upload_info(ui, &p, &u)));
            });
            ui.add_space(5.0);
        }
    });
}

fn ask_delete(app: &mut App, u: &Value) {
    let (id, title) = (s(u, "id"), s(u, "title"));
    app.ask(format!("Delete \"{title}\"?"), format!("\"{title}\" and its file are deleted for everyone. This cannot be undone. People who already installed it keep it."), "Delete", true, None, move |a, _| {
        let gone = id.clone();
        a.cm("Delete", move |c| async move { c.lock().await.delete_upload(&id).await }, move |a, ()| {
            if let Some(Ok(l)) = a.content.mine.as_mut() { l.retain(|u| s(u, "id") != gone); }
            a.content.uploads = None;
            a.toast(ToastKind::Success, format!("Deleted {title}"));
        });
    });
}

// ------------------------------------------------------------------ publish / edit dialog

pub fn pick_file(app: &mut App, file: std::path::PathBuf) {
    let Some(form) = app.content.form.as_mut() else { return };
    form.too_big = std::fs::metadata(&file).map_or(false, |m| m.len() > stclient::archive::MAX_PART);
    form.reading = true;
    form.notes.clear();
    form.file = Some(file.clone());
    let releases = app.versions.clone();
    app.spawn(async move {
        let f = file.clone();
        let r = tokio::task::spawn_blocking(move || detect::detect(&f, &releases)).await.map_err(anyhow::Error::from).and_then(|r| r);
        Msg::Apply(Box::new(move |a: &mut App| {
            // the dialog may be closed, or show another file by now
            let Some(form) = a.content.form.as_mut().filter(|f| f.file.as_ref() == Some(&file)) else { return };
            form.reading = false;
            match r {
                Ok(d) => form.fill(d),
                Err(e) => form.fill(Detected { version: "1.0.0".into(), notes: vec![format!("Could not read the file: {e:#}")], ..Default::default() }),
            }
        }))
    });
}

/// Checkboxes for the loaders, and the Minecraft versions as buttons that remove them, with ways to add more.
pub fn targets_editor(ui: &mut egui::Ui, p: &crate::theme::Palette, t: &mut Targets, releases: &[String]) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Loaders");
        for l in detect::LOADERS {
            let mut on = t.loaders.iter().any(|x| x == l);
            if ui.checkbox(&mut on, super::cap(l)).changed() { if on { t.loaders.push(l.into()); } else { t.loaders.retain(|x| x != l); } }
        }
    });
    ui.horizontal(|ui| {
        ui.label(format!("Minecraft versions ({})", t.mc.len()));
        if !t.mc.is_empty() && ui.small_button("Remove all").clicked() { t.mc.clear(); }
    });
    let mut remove = None;
    if !t.mc.is_empty() {
        egui::ScrollArea::vertical().id_salt("mc-list").max_height(84.0).show(ui, |ui| ui.horizontal_wrapped(|ui| {
            for v in &t.mc { if ui.small_button(format!("{v} ✖")).on_hover_text("Remove").clicked() { remove = Some(v.clone()); } }
        }));
    }
    if let Some(v) = remove { t.mc.retain(|x| *x != v); }
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut t.typed).hint_text("1.21, 1.20-1.20.4 or 1.19.x").desired_width(190.0));
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (ui.button("Add").clicked() || enter) && !t.typed.trim().is_empty() {
            match detect::parse_versions(&t.typed, releases) {
                Ok(v) => { t.mc.extend(v); detect::sort_versions(&mut t.mc); t.typed.clear(); t.error = None; }
                Err(e) => t.error = Some(e),
            }
        }
        egui::ComboBox::from_id_salt("mc-add").selected_text("choose…").height(260.0).show_ui(ui, |ui| {
            for v in releases {
                let has = t.mc.contains(v);
                if ui.selectable_label(has, v).clicked() {
                    if has { t.mc.retain(|x| x != v); } else { t.mc.push(v.clone()); detect::sort_versions(&mut t.mc); }
                }
            }
        });
    });
    if let Some(e) = &t.error { ui.label(RichText::new(e).small().color(p.danger)); }
}

fn form_dialog(app: &mut App, ctx: &egui::Context) {
    let p = app.p;
    let releases = detect::releases_or_builtin(&app.versions);
    let Some(form) = app.content.form.as_mut() else { return };
    let (mut open, mut go, mut picked) = (true, false, None);
    let new = form.id.is_none();
    egui::Window::new(if new { "Upload to STClient" } else { "Edit upload" }).id(egui::Id::new("upload-form")).open(&mut open).collapsible(false).resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0)).show(ctx, |ui| {
        ui.set_width(460.0);
        egui::ScrollArea::vertical().id_salt("form-scroll").max_height((ctx.screen_rect().height() - 170.0).max(200.0)).show(ui, |ui| {
            if new {
                ui.horizontal(|ui| {
                    if ui.button("Choose file…").clicked() { picked = rfd::FileDialog::new().add_filter("Mod / pack", &["jar", "zip", "mrpack"]).pick_file(); }
                    if form.reading { ui.spinner(); }
                    let name = form.file.as_ref().and_then(|f| f.file_name()).map(|f| f.to_string_lossy().into_owned());
                    widgets::trunc(ui, name.unwrap_or_else(|| "no file (max 50 MB)".into()));
                });
                if form.file.is_none() { ui.label(RichText::new("The details below are filled in from the file. You can change all of them.").small().color(p.weak)); }
                for n in &form.notes { ui.label(RichText::new(format!("⚠ {n}")).small().color(p.warn)); }
            }
            ui.horizontal(|ui| {
                ui.label("Type");
                if new {
                    let label = if form.kind.is_empty() { "choose…".into() } else { kind_label(&form.kind) };
                    egui::ComboBox::from_id_salt("pubkind").selected_text(label).show_ui(ui, |ui| {
                        for k in ["mod", "resourcepack", "shader", "modpack"] { ui.selectable_value(&mut form.kind, k.to_string(), kind_label(k)); }
                    });
                } else { ui.label(kind_label(&form.kind)); }
                ui.label("Version");
                ui.add(egui::TextEdit::singleline(&mut form.version).hint_text("1.0.0").desired_width(130.0));
            });
            ui.label("Title");
            ui.add(egui::TextEdit::singleline(&mut form.title).desired_width(f32::INFINITY));
            ui.label("Description");
            egui::ScrollArea::vertical().id_salt("form-desc").max_height(110.0).show(ui, |ui| {
                ui.add(egui::TextEdit::multiline(&mut form.desc).desired_rows(4).desired_width(f32::INFINITY));
            });
            targets_editor(ui, &p, &mut form.targets, &releases);
        });
        ui.add_space(6.0);
        let problem = form.problem();
        ui.horizontal(|ui| {
            let r = widgets::primary_if(ui, &p, if new { "Publish" } else { "Save" }, problem.is_none());
            widgets::test_hook(ui, "form-submit", &r);
            if r.clicked() { go = true; }
            if let Some(m) = &problem { widgets::trunc(ui, RichText::new(m).small().color(p.weak)); }
        });
    });
    if let Some(f) = picked { pick_file(app, f); }
    if go { submit(app); } else if !open { app.content.form = None; }
}

/// Publishes or saves the open form. If that fails, the form comes back with everything still in it.
fn submit(app: &mut App) {
    let Some(form) = app.content.form.take() else { return };
    let (c, gen) = (app.community.clone(), app.me_gen);
    app.spawn(async move {
        let (title, desc, version, t) = (form.title.trim(), form.desc.trim(), form.version.trim(), &form.targets);
        let r = match (&form.id, &form.file) {
            (Some(id), _) => c.lock().await.update_upload(id, title, desc, version, &t.mc, &t.loaders).await,
            (None, Some(f)) => c.lock().await.publish(f, &form.kind, title, desc, version, &t.mc, &t.loaders).await.map(|_| ()),
            (None, None) => Err(anyhow::anyhow!("choose a file first")),
        };
        Msg::Apply(Box::new(move |a: &mut App| match r {
            Ok(()) => {
                a.content.uploads = None;
                a.content.mine_dirty = true;
                a.toast(ToastKind::Success, if form.id.is_some() { "Saved" } else { "Published" });
            }
            Err(e) => {
                a.toast(ToastKind::Error, format!("{}: {}", if form.id.is_some() { "Edit" } else { "Upload" }, crate::friendly(&e)));
                if a.me_gen == gen && a.content.form.is_none() { a.content.form = Some(form); }
            }
        }))
    });
}
