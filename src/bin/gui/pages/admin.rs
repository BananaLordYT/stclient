//! Administration. Every action is re-checked by the server (RLS + security-definer functions);
//! the UI only hides what the signed-in role cannot do.
use crate::{ago, arr, s, widgets, App};
use eframe::egui::{self, Color32, RichText};
use serde_json::{json, Value};
use widgets::ToastKind;

#[derive(PartialEq, Clone, Copy, Default, Debug)]
pub enum Tab { #[default] Dashboard, People, Reports, Applications, Roles, Banners, Logs, System }

#[derive(Default)]
pub struct State {
    pub tab: Tab,
    pub dirty: bool,
    pub dash: Option<Value>,
    pub query: String,
    pub last_query: String,
    pub suggestions: Vec<Value>,
    /// Everyone, for the People list (None until loaded).
    pub everyone: Option<Vec<Value>>,
    pub person: Option<Value>,
    pub person_id: Option<String>,
    pub ban_days: String,
    pub reports: Vec<Value>,
    pub apps: Vec<Value>,
    pub roles: Vec<Value>,
    pub new_role: (String, [u8; 3], bool, bool),
    pub logs: Vec<Value>,
    pub log_sel: Vec<String>,
    pub log_filter: String,
    pub sys_announcement: String,
    /// How long the announcement stays, in days (1..=30).
    pub sys_ann_days: u32,
    pub sys_loaded: bool,
    pub edit: Option<Edit>,
    /// Version banners: edited names by version, and the add form (version, name).
    pub vb_titles: std::collections::HashMap<String, String>,
    pub vb_new: (String, String),
}

pub struct Edit { pub kind: String, pub id: String, pub name: String, pub desc: String, pub mc: String, pub loader: Option<String>, pub color: Option<[u8; 3]>,
    /// Uploads: every Minecraft version and loader (Library entries have one of each, above).
    pub targets: super::content::Targets }

fn reload(app: &mut App) {
    app.admin.dirty = false;
    match app.admin.tab {
        Tab::Dashboard => app.cm("Dashboard", |c| async move { c.lock().await.admin_dashboard().await }, |a, v| a.admin.dash = Some(v)),
        Tab::People => {
            app.cm("People", |c| async move { c.lock().await.admin_people_list().await }, |a, v| a.admin.everyone = Some(arr(v)));
            if let Some(id) = app.admin.person_id.clone() { load_person(app, &id) }
        }
        Tab::Reports => app.cm("Reports", |c| async move { c.lock().await.staff_reports().await }, |a, v| a.admin.reports = arr(v)),
        Tab::Applications => app.cm("Applications", |c| async move { c.lock().await.admin_applications_full().await }, |a, v| a.admin.apps = arr(v)),
        Tab::Roles => app.cm("Roles", |c| async move { c.lock().await.admin_roles().await }, |a, v| a.admin.roles = arr(v)),
        Tab::Logs => app.cm("Logs", |c| async move { c.lock().await.admin_logs_full(500).await }, |a, v| { a.admin.logs = arr(v); a.admin.log_sel.clear(); }),
        Tab::System => { app.load_system_settings(); app.admin.sys_loaded = false; }
        Tab::Banners => { app.admin.vb_titles.clear(); app.sync_version_banners(); }
    }
    if app.is_owner() || app.is_admin() {
        // roles are needed for role assignment in People too
        if app.admin.roles.is_empty() { app.cm("~", |c| async move { c.lock().await.admin_roles().await }, |a, v| a.admin.roles = arr(v)); }
    }
}

/// The list of every account, filtered by what is typed in the search box.
fn everyone(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    let Some(all) = app.admin.everyone.clone() else {
        ui.horizontal(|ui| { ui.spinner(); ui.label(RichText::new("Loading everyone…").color(p.weak)); });
        return;
    };
    let q = app.admin.query.trim().to_lowercase();
    let shown: Vec<&Value> = all.iter().filter(|v| q.is_empty() || s(v, "username").to_lowercase().contains(&q)).collect();
    ui.label(RichText::new(if q.is_empty() { format!("{} people", all.len()) } else { format!("{} of {} people match", shown.len(), all.len()) }).small().color(p.weak));
    ui.add_space(4.0);
    if shown.is_empty() { widgets::empty_state(ui, &p, "Nobody found", "No username contains that text."); return; }
    let mut open = None;
    let row_h = 40.0;
    egui::ScrollArea::vertical().id_salt("admin-everyone").auto_shrink([false, false]).show_rows(ui, row_h, shown.len(), |ui, range| {
        for v in &shown[range] {
            let (id, name) = (s(v, "id"), s(v, "username"));
            let r = widgets::card(&p).inner_margin(6.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let av = app.profile_image(&id, "avatar", v["avatar_id"].as_str());
                    let (_, online, playing) = crate::presence(v);
                    widgets::avatar(ui, av.as_ref(), &name, 26.0, Some(widgets::status_color(&p, online, playing)));
                    ui.label(RichText::new(&name).strong());
                    if v["is_creator"] == true { ui.label(RichText::new("Creator").small().color(p.ok)); }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format!("joined {}", s(v, "created_at").get(0..10).unwrap_or(""))).small().color(p.weak));
                    });
                });
            }).response.interact(egui::Sense::click());
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { open = Some(id); }
        }
    });
    if let Some(id) = open { load_person(app, &id); }
}

fn load_person(app: &mut App, id: &str) {
    app.admin.person_id = Some(id.to_string());
    let id = id.to_string();
    app.cm("Person", move |c| async move { c.lock().await.admin_person(&id).await }, |a, v| a.admin.person = Some(v));
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    let mut tabs = vec![(Tab::Dashboard, "Dashboard".to_string())];
    if app.is_admin() { tabs.push((Tab::People, "People".into())); }
    tabs.push((Tab::Reports, "Reports".into()));
    if app.is_admin() { tabs.push((Tab::Applications, "Applications".into())); }
    if app.is_owner() { tabs.push((Tab::Roles, "Roles".into())); }
    if app.is_admin() { tabs.push((Tab::Banners, "Version banners".into())); }
    if app.is_admin() { tabs.push((Tab::Logs, "Logs".into())); }
    if app.is_owner() { tabs.push((Tab::System, "System Settings".into())); }
    if !tabs.iter().any(|(t, _)| *t == app.admin.tab) { app.admin.tab = Tab::Dashboard; app.admin.dirty = true; }
    if let Some(t) = app.section_tabs(ui, "admin", app.admin.tab, &tabs) { app.admin.tab = t; app.admin.dirty = true; }
    if app.admin.dirty { reload(app); }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match app.admin.tab {
        Tab::Dashboard => dashboard(app, ui),
        Tab::People => people(app, ui),
        Tab::Reports => reports(app, ui),
        Tab::Applications => applications(app, ui),
        Tab::Roles => roles(app, ui),
        Tab::Banners => version_banners(app, ui),
        Tab::Logs => logs(app, ui),
        Tab::System => system(app, ui),
    });
    edit_dialog(app, ui.ctx());
    let _ = p;
}

fn dashboard(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    let Some(d) = app.admin.dash.clone() else { widgets::skeleton_cards(ui, &p, 2, 80.0); return };
    let stats = [("users", "Users"), ("online", "Online now"), ("new_users_7d", "New this week"), ("creators", "Creators"), ("library", "Library entries"),
                 ("open_reports", "Open reports"), ("pending_applications", "Applications"), ("bans", "Active bans")];
    // as many equal columns as fit the window
    let w = ui.available_width();
    let cols = ((w + 10.0) / 170.0).floor().clamp(1.0, 4.0) as usize;
    let cw = (w - (cols as f32 - 1.0) * 10.0) / cols as f32;
    for row in stats.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            for (k, label) in row {
                ui.allocate_ui(egui::vec2(cw, 90.0), |ui| {
                    widgets::card(&p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(d[*k].as_u64().unwrap_or(0).to_string()).size(26.0).strong());
                        widgets::trunc(ui, RichText::new(*label).color(p.weak));
                    });
                });
            }
        });
        ui.add_space(4.0);
    }
    if ui.button("⟳ Refresh").clicked() { app.admin.dirty = true; }
}

fn people(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut app.admin.query).hint_text("🔍 search people").desired_width(260.0));
        if app.admin.query != app.admin.last_query {
            app.admin.last_query = app.admin.query.clone();
            let q = app.admin.query.trim().to_string();
            if q.is_empty() { app.admin.suggestions.clear(); }
            else { app.cm("~", move |c| async move { c.lock().await.admin_people_suggest(&q).await }, |a, v| a.admin.suggestions = arr(v)); }
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            if let Some(f) = app.admin.suggestions.first().cloned() { app.admin.suggestions.clear(); load_person(app, &s(&f, "id")); }
        }
    });
    // the list below already filters as you type; the drop-down helps while a person is open
    if !app.admin.suggestions.is_empty() && app.admin.person.is_some() {
        widgets::card(&p).inner_margin(6.0).show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(260.0));
            for sug in app.admin.suggestions.clone() {
                if ui.selectable_label(false, s(&sug, "username")).clicked() {
                    app.admin.query = s(&sug, "username");
                    app.admin.last_query = app.admin.query.clone();
                    app.admin.suggestions.clear();
                    load_person(app, &s(&sug, "id"));
                }
            }
        });
    }
    ui.add_space(8.0);
    let Some(d) = app.admin.person.clone() else { everyone(app, ui); return };
    if ui.button("← All people").clicked() { app.admin.person = None; app.admin.person_id = None; return; }
    let prof = d["profile"].clone();
    let (id, name) = (s(&prof, "id"), s(&prof, "username"));
    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let av = app.profile_image(&id, "avatar", prof["avatar_id"].as_str());
            let (_, online, playing) = crate::presence(&prof);
            widgets::avatar(ui, av.as_ref(), &name, 56.0, Some(widgets::status_color(&p, online, playing)));
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&name).size(20.0).strong());
                    if let Some(r) = d["role"].as_object() { ui.label(RichText::new(r.get("name").and_then(|v| v.as_str()).unwrap_or("")).strong().color(p.primary)); }
                    if prof["is_creator"] == true { ui.label(RichText::new("Creator").color(p.ok)); }
                });
                ui.add(egui::Label::new(RichText::new(format!("Joined {} · {} account · {} device(s) · {} reports against", s(&prof, "created_at").get(0..10).unwrap_or(""),
                    prof["account_kind"].as_str().unwrap_or("minecraft"), d["devices"].as_u64().unwrap_or(0), d["reports_against"].as_u64().unwrap_or(0))).small().color(p.weak)).wrap());
                if let Some(mc) = prof["mc_name"].as_str() { ui.label(RichText::new(format!("Minecraft: {mc}")).small().color(p.weak)); }
                if !d["ban"].is_null() {
                    let until = d["ban"]["until"].as_str().map(|u| format!(" until {}", u.get(0..10).unwrap_or(u))).unwrap_or_else(|| " permanently".into());
                    ui.label(RichText::new(format!("BANNED{until}: {}", d["ban"]["reason"].as_str().unwrap_or(""))).color(p.danger).strong());
                }
                if d["device_banned"] == true { ui.label(RichText::new("Device banned").color(p.danger)); }
                let st = &d["standing"];
                if st["permanent"] == true { ui.label(RichText::new("Permanently suspended from creating").color(p.danger)); }
                else if st["suspensions"].as_u64().unwrap_or(0) > 0 { ui.label(RichText::new(format!("Creator suspensions: {}", st["suspensions"])).color(p.warn)); }
            });
        });
        if let Some(a) = prof["about"].as_str().filter(|a| !a.is_empty()) { ui.label(RichText::new(a).color(p.weak)); }
        ui.separator();
        // actions — all with confirmation
        ui.horizontal_wrapped(|ui| {
            let self_view = id == app.my_id();
            if d["ban"].is_null() {
                widgets::fit(ui, 180.0);
                ui.add(egui::TextEdit::singleline(&mut app.admin.ban_days).hint_text("days (empty = permanent)").desired_width(170.0));
                if widgets::danger(ui, &p, "Ban").clicked() && !self_view {
                    let days: Option<i32> = app.admin.ban_days.trim().parse().ok();
                    let (i, n) = (id.clone(), name.clone());
                    app.ask(format!("Ban {name}?"), format!("Are you sure you want to ban {name}{}? They are signed out everywhere.", days.map(|d| format!(" for {d} days")).unwrap_or_default()),
                        "Confirm", true, Some("reason (shown in the logs)"), move |a, why| { let i2 = i.clone(); a.act(&format!("{n} was banned"), move |c| async move { c.lock().await.admin_ban(&i2, &why, days).await }); reload_person_later(a, i); });
                }
            } else if ui.button("Unban").clicked() {
                let (i, n) = (id.clone(), name.clone());
                app.ask(format!("Unban {name}?"), format!("Are you sure you want to unban {name}?"), "Confirm", false, None, move |a, _| { let i2 = i.clone(); a.act(&format!("{n} was unbanned"), move |c| async move { c.lock().await.admin_unban(&i2).await }); reload_person_later(a, i); });
            }
            if ui.button("Kick").on_hover_text("Signs them out of every session").clicked() && !self_view {
                let (i, n) = (id.clone(), name.clone());
                app.ask(format!("Kick {name}?"), format!("Are you sure you want to kick {name}? They are signed out and can sign in again."), "Confirm", true, Some("reason"),
                    move |a, why| { let i2 = i.clone(); a.act(&format!("{n} was kicked"), move |c| async move { c.lock().await.admin_kick(&i2, &why).await }); reload_person_later(a, i); });
            }
            if d["device_banned"] != true && ui.button("Ban device").on_hover_text("Bans every device and address this account used").clicked() && !self_view {
                let (i, n) = (id.clone(), name.clone());
                app.ask(format!("Ban {name}'s devices?"), format!("Are you sure you want to ban every device {name} has used? New accounts from those devices will be blocked too."), "Confirm", true, Some("reason"),
                    move |a, why| { let i2 = i.clone(); a.act(&format!("{n}'s devices were banned"), move |c| async move { c.lock().await.admin_ban_device(&i2, &why).await }); reload_person_later(a, i); });
            }
            ui.separator();
            let st = &d["standing"];
            if prof["is_creator"] == true {
                if ui.button("Suspend creator").clicked() {
                    let (i, n) = (id.clone(), name.clone());
                    let second = st["suspensions"].as_u64().unwrap_or(0) >= 1;
                    app.ask(format!("Suspend {name} as a creator?"), format!("{name} loses creator rights. Their creations stay public.{}", if second { " This is their second suspension: it becomes PERMANENT and they cannot apply again." } else { " They may apply again later." }),
                        "Suspend", true, Some("reason (sent to the creator)"), move |a, why| {
                            let i2 = i.clone();
                            a.cm("Suspend", move |c| async move { c.lock().await.admin_suspend_creator(&i2, &why).await }, move |a, r| { a.toast(ToastKind::Success, format!("{n} was {}", if r == "permanent" { "permanently suspended" } else { "suspended" })); load_person(a, &i); });
                        });
                }
            }
            if st["permanent"] == true || st["suspensions"].as_u64().unwrap_or(0) > 0 {
                if ui.button("Unsuspend / allow applying").on_hover_text("Restores the ability to apply. It does not make them a creator.").clicked() {
                    let (i, n) = (id.clone(), name.clone());
                    app.ask(format!("Unsuspend {name}?"), format!("{name} will be able to apply to become a creator again."), "Confirm", false, None,
                        move |a, _| { let i2 = i.clone(); a.act(&format!("{n} can apply again"), move |c| async move { c.lock().await.admin_revoke_permanent(&i2).await }); reload_person_later(a, i); });
                }
            }
            if app.is_owner() && !app.admin.roles.is_empty() {
                ui.separator();
                let cur = d["role"]["id"].as_str().map(String::from);
                let cur_name = d["role"]["name"].as_str().unwrap_or("No role").to_string();
                widgets::fit(ui, widgets::combo_w(ui));
                egui::ComboBox::from_id_salt("setrole").selected_text(cur_name).show_ui(ui, |ui| {
                    let mut choice: Option<Option<String>> = None;
                    if ui.selectable_label(cur.is_none(), "No role").clicked() { choice = Some(None); }
                    for r in app.admin.roles.clone() { if ui.selectable_label(cur.as_deref() == r["id"].as_str(), s(&r, "name")).clicked() { choice = Some(Some(s(&r, "id"))); } }
                    if let Some(role) = choice {
                        let (i, n) = (id.clone(), name.clone());
                        let rn = role.as_ref().and_then(|r| app.admin.roles.iter().find(|x| x["id"].as_str() == Some(r))).map(|x| s(x, "name")).unwrap_or_else(|| "no role".into());
                        app.ask(format!("Change {name}'s role?"), format!("Are you sure you want to give {name} the role '{rn}'?"), "Confirm", false, None,
                            move |a, _| { let i2 = i.clone(); a.act(&format!("{n}'s role changed"), move |c| async move { c.lock().await.admin_set_role(&i2, role.as_deref()).await }); reload_person_later(a, i); });
                    }
                });
            }
        });
    });
    ui.add_space(8.0);
    // creations
    let lib = d["library"].as_array().cloned().unwrap_or_default();
    let ups = d["uploads"].as_array().cloned().unwrap_or_default();
    ui.label(RichText::new(format!("Creations ({})", lib.len() + ups.len())).strong().size(16.0));
    if lib.is_empty() && ups.is_empty() { ui.label(RichText::new("None").color(p.weak)); }
    for (kind, item) in lib.iter().map(|x| ("library", x)).chain(ups.iter().map(|x| ("upload", x))) {
        let title = if kind == "library" { s(item, "name") } else { s(item, "title") };
        widgets::subtle(&p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(&title).strong());
                ui.label(RichText::new(format!("{} · {} · ⬇ {}", if kind == "library" { "Library" } else { "Upload" }, s(item, "status"), item["downloads"].as_u64().unwrap_or(0))).small().color(p.weak));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("🗑 Delete").clicked() {
                        let (k, cid, pid) = (kind.to_string(), s(item, "id"), id.clone());
                        app.ask(format!("Delete \"{title}\"?"), format!("Are you sure you want to delete \"{title}\"? Its files are removed too."), "Delete", true, None,
                            move |a, _| { a.act("Creation deleted", move |c| async move { c.lock().await.admin_delete_creation(&k, &cid).await }); reload_person_later(a, pid); });
                    }
                    if ui.small_button("✏ Edit").clicked() {
                        let color = item["banner_color"].as_str().and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok()).map(|v| [(v >> 16) as u8, (v >> 8) as u8, v as u8]);
                        let mc = s(item, "mc_version");
                        let loader = item["loader"].as_str().map(String::from);
                        app.admin.edit = Some(Edit { kind: kind.into(), id: s(item, "id"), name: title.clone(), desc: s(item, "description"), mc, loader, color, targets: super::content::Targets::of(item) });
                    }
                });
            });
        });
        ui.add_space(3.0);
    }
    ui.add_space(8.0);
    ui.label(RichText::new("Activity").strong().size(16.0));
    let logs = d["logs"].as_array().cloned().unwrap_or_default();
    if logs.is_empty() { ui.label(RichText::new("No activity recorded.").color(p.weak)); }
    for l in logs { log_line(app, ui, &l); }
}

/// Reloads the person shown in People shortly after an action (the action runs first).
fn reload_person_later(app: &mut App, id: String) {
    app.spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(900)).await;
        crate::Msg::Apply(Box::new(move |a: &mut App| if a.admin.person_id.as_deref() == Some(&id) { load_person(a, &id) }))
    });
}

fn log_line(app: &App, ui: &mut egui::Ui, l: &Value) {
    let p = app.p;
    // long summaries continue on the next line instead of running past the window
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(s(l, "created_at").replace('T', " ").get(0..16).unwrap_or("").to_string()).small().monospace().color(p.weak));
        let summary = l["summary"].as_str().map(String::from).unwrap_or_else(|| format!("{} {}", s(l, "action"), s(l, "target")));
        ui.label(summary);
        if let Some(r) = l["details"]["reason"].as_str() { ui.label(RichText::new(format!("— {r}")).small().color(p.weak)); }
        if let Some(a) = l["actor_name"].as_str() { ui.label(RichText::new(format!("by {a}")).small().color(p.secondary)); }
    });
}

fn edit_dialog(app: &mut App, ctx: &egui::Context) {
    let p = app.p;
    let releases = stclient::detect::releases_or_builtin(&app.versions);
    let Some(e) = app.admin.edit.as_mut() else { return };
    let (mut save, mut open) = (false, true);
    egui::Window::new("Edit creation").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0)).show(ctx, |ui| {
        ui.set_width(420.0);
        ui.label("Name"); ui.text_edit_singleline(&mut e.name);
        ui.label("Description"); ui.add(egui::TextEdit::multiline(&mut e.desc).desired_rows(4));
        if e.kind != "library" { super::content::targets_editor(ui, &p, &mut e.targets, &releases); }
        else {
            ui.horizontal(|ui| { ui.label("Minecraft"); ui.add(egui::TextEdit::singleline(&mut e.mc).desired_width(90.0)); ui.label("Loader"); super::loader_combo(ui, "editloader", &mut e.loader); });
            ui.horizontal(|ui| {
                let mut use_c = e.color.is_some();
                ui.checkbox(&mut use_c, "Solid banner colour");
                if use_c { let c = e.color.get_or_insert([67, 160, 71]); ui.color_edit_button_srgb(c); } else { e.color = None; }
            });
        }
        if widgets::primary_if(ui, &p, "Save", e.name.trim().len() >= 3).clicked() { save = true; }
    });
    if save {
        let e = app.admin.edit.take().unwrap();
        let pid = app.admin.person_id.clone();
        app.act("Creation updated", move |c| async move {
            let mut g = c.lock().await;
            if e.kind == "library" {
                let col = e.color.map(|c| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]));
                g.admin_edit_library(&e.id, e.name.trim(), e.desc.trim(), &e.mc, e.loader.as_deref().unwrap_or(""), col.as_deref(), None).await
            } else {
                g.admin_edit_upload(&e.id, e.name.trim(), e.desc.trim(), &e.targets.mc, &e.targets.loaders).await
            }
        });
        if let Some(i) = pid { reload_person_later(app, i); }
    } else if !open { app.admin.edit = None; }
}

fn reports(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    if ui.button("⟳ Refresh").clicked() { app.admin.dirty = true; }
    if app.admin.reports.is_empty() { widgets::empty_state(ui, &p, "No open reports", "All clear."); return; }
    for r in app.admin.reports.clone() {
        widgets::card(&p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let tt = s(&r, "target_type");
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{} · {}", super::cap(&tt), r["target_name"].as_str().unwrap_or("(deleted)"))).strong());
                if let Some(cn) = r["creator_name"].as_str() { if tt != "user" { ui.label(RichText::new(format!("by {cn}")).color(p.weak)); } }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(RichText::new(format!("reported by {} · {}", s(&r, "reporter"), ago(&s(&r, "created_at")))).small().color(p.weak)));
            });
            ui.label(RichText::new(format!("“{}”", s(&r, "reason"))).italics());
            ui.horizontal(|ui| {
                let rid = s(&r, "id");
                if matches!(tt.as_str(), "library" | "upload" | "message") {
                    if widgets::danger(ui, &p, "Delete content").clicked() {
                        let (t, tid, rid2, name) = (tt.clone(), s(&r, "target_id"), rid.clone(), r["target_name"].as_str().unwrap_or("this").to_string());
                        app.ask(format!("Delete \"{name}\"?"), format!("Are you sure you want to delete \"{name}\"? The report is resolved."), "Delete", true, Some("reason"), move |a, why| {
                            a.act("Content deleted", move |c| async move { let mut g = c.lock().await; g.admin_remove_content(&t, &tid, &why).await?; g.admin_resolve(&rid2, "resolved").await });
                        });
                    }
                }
                if app.is_admin() {
                    if let Some(cid) = r["creator_id"].as_str() {
                        if ui.button("Open person").clicked() { app.admin.tab = Tab::People; load_person(app, cid); }
                    }
                }
                if ui.button("Resolve").clicked() { let id = rid.clone(); app.act("Report resolved", move |c| async move { c.lock().await.admin_resolve(&id, "resolved").await }); }
                if ui.button("Dismiss").clicked() { let id = rid.clone(); app.act("Report dismissed", move |c| async move { c.lock().await.admin_resolve(&id, "dismissed").await }); }
            });
        });
        ui.add_space(5.0);
    }
}

fn applications(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    if app.admin.apps.is_empty() { widgets::empty_state(ui, &p, "No pending applications", ""); return; }
    for a in app.admin.apps.clone() {
        widgets::card(&p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(s(&a, "username")).strong());
                if let Some(m) = a["mc_name"].as_str() { ui.label(RichText::new(format!("({m})")).color(p.weak)); }
                if a["permanent"] == true { ui.label(RichText::new("Permanently suspended").color(p.danger).strong()); }
                else if a["previously_suspended"] == true { ui.label(RichText::new("Previously suspended").color(p.warn).strong()); }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(RichText::new(ago(&s(&a, "created_at"))).small().color(p.weak)));
            });
            ui.label(s(&a, "message"));
            ui.horizontal(|ui| {
                let (id, name) = (s(&a, "id"), s(&a, "username"));
                if widgets::primary(ui, &p, "Accept").clicked() {
                    let (i, n) = (id.clone(), name.clone());
                    app.ask(format!("Accept {name}?"), format!("Are you sure you want to make {name} a creator?"), "Accept", false, None,
                        move |a, _| a.act(&format!("{n} is now a creator"), move |c| async move { c.lock().await.admin_review_reason(&i, true, "").await }));
                }
                if ui.button("Reject").clicked() {
                    let (i, n) = (id.clone(), name.clone());
                    app.ask(format!("Reject {name}?"), format!("{name} is told the reason."), "Reject", true, Some("reason (required, sent to the applicant)"),
                        move |a, why| a.act(&format!("{n}'s application was rejected"), move |c| async move { c.lock().await.admin_review_reason(&i, false, &why).await }));
                }
                if ui.button("Open person").clicked() { app.admin.tab = Tab::People; load_person(app, &s(&a, "user_id")); }
            });
        });
        ui.add_space(5.0);
    }
}

const PERMS: [(&str, &str); 3] = [("admin", "Admin (users, moderation, creators)"), ("manage_reports", "Moderator (reports only)"), ("owner", "Owner")];

fn roles(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    for r in app.admin.roles.clone() {
        widgets::subtle(&p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let col = r["color"].as_str().and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok()).map(|v| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)).unwrap_or(p.text);
                ui.label(RichText::new(s(&r, "name")).strong().color(col));
                let perms: Vec<String> = r["permissions"].as_object().map(|o| o.iter().filter(|(_, v)| **v == true).map(|(k, _)| k.clone()).collect()).unwrap_or_default();
                ui.label(RichText::new(perms.join(", ")).small().color(p.weak));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if r["permissions"]["owner"] != true && ui.small_button("🗑").clicked() {
                        let (id, n) = (s(&r, "id"), s(&r, "name"));
                        app.ask(format!("Delete role {n}?"), "Members with this role lose it.", "Delete", true, None, move |a, _| a.act("Role deleted", move |c| async move { c.lock().await.admin_delete_role(&id).await }));
                    }
                });
            });
        });
        ui.add_space(3.0);
    }
    ui.add_space(8.0);
    widgets::card(&p).show(ui, |ui| {
        ui.label(RichText::new("New role").strong());
        let (name, color, admin, modr) = &mut app.admin.new_role;
        if *color == [0, 0, 0] { *color = [85, 170, 255]; }
        ui.horizontal(|ui| { ui.text_edit_singleline(name); ui.color_edit_button_srgb(color); });
        ui.checkbox(admin, PERMS[0].1);
        ui.checkbox(modr, PERMS[1].1);
        if ui.add_enabled(name.trim().len() >= 2, egui::Button::new("Create role")).clicked() {
            let (n, c, a, m) = (name.trim().to_string(), format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2]), *admin, *modr);
            app.admin.new_role = Default::default();
            app.act("Role created", move |cm| async move {
                let mut perms = vec![];
                if a { perms.push("admin"); }
                if m { perms.push("manage_reports"); }
                cm.lock().await.admin_create_role(&n, &c, &perms).await
            });
        }
    });
}

fn logs(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut app.admin.log_filter).hint_text("🔍 filter").desired_width(220.0));
        if ui.button("⟳").clicked() { app.admin.dirty = true; }
        if app.is_owner() {
            let n = app.admin.log_sel.len();
            if ui.add_enabled(n > 0, egui::Button::new(RichText::new(format!("Delete selected ({n})")).color(p.danger))).clicked() {
                let ids = app.admin.log_sel.clone();
                app.ask(format!("Delete {n} log entries?"), "Deleted log entries cannot be recovered. The deletion itself is logged.", "Delete", true, None,
                    move |a, _| a.cm("Delete logs", move |c| async move { c.lock().await.owner_delete_logs(&ids).await }, |a, n| { a.toast(ToastKind::Success, format!("Deleted {n} entries")); a.admin.dirty = true; }));
            }
        }
    });
    ui.label(RichText::new("Logs are append-only. Only the owner can delete entries.").small().color(p.weak));
    let f = app.admin.log_filter.to_lowercase();
    for l in app.admin.logs.clone() {
        let text = format!("{} {} {}", s(&l, "summary"), s(&l, "actor_name"), s(&l, "subject_name")).to_lowercase();
        if !f.is_empty() && !text.contains(&f) { continue; }
        ui.horizontal(|ui| {
            if app.is_owner() {
                let id = s(&l, "id");
                let mut on = app.admin.log_sel.contains(&id);
                if ui.checkbox(&mut on, "").changed() { if on { app.admin.log_sel.push(id); } else { app.admin.log_sel.retain(|x| x != &id); } }
            }
            log_line(app, ui, &l);
        });
    }
}

fn system(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    if !app.admin.sys_loaded && !app.sys.is_null() {
        app.admin.sys_announcement = app.sys["announcement"].as_str().unwrap_or("").to_string();
        let left = app.sys["announcement_until"].as_u64().map(|u| u.saturating_sub(crate::now_secs()).div_ceil(86400) as u32).unwrap_or(7);
        app.admin.sys_ann_days = left.clamp(1, 30);
        app.admin.sys_loaded = true;
    }
    widgets::card(&p).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(600.0));
        ui.label(RichText::new("Announcement").strong());
        ui.label(RichText::new("Shown on everyone's Home page until it expires (at most 1 month). Leave empty to hide.").small().color(p.weak));
        ui.add(egui::TextEdit::multiline(&mut app.admin.sys_announcement).desired_rows(3).desired_width(f32::INFINITY));
        if app.admin.sys_ann_days == 0 { app.admin.sys_ann_days = 7; }
        ui.horizontal(|ui| {
            ui.label("Show for");
            for (d, l) in [(1, "1 day"), (3, "3 days"), (7, "1 week"), (14, "2 weeks"), (30, "1 month")] {
                ui.selectable_value(&mut app.admin.sys_ann_days, d, l);
            }
            ui.add(egui::DragValue::new(&mut app.admin.sys_ann_days).range(1..=30).suffix(" days"));
        });
        if let Some(u) = app.sys["announcement_until"].as_u64() {
            let now = crate::now_secs();
            let txt = if u <= now { "The current announcement has expired.".to_string() } else { format!("Current one disappears in {}.", super::game::ago_secs(2 * now - u).replace(" ago", "")) };
            ui.label(RichText::new(txt).small().color(p.weak));
        }
        if ui.button("Save announcement").clicked() {
            let until = crate::now_secs() + app.admin.sys_ann_days.clamp(1, 30) as u64 * 86400;
            let text = app.admin.sys_announcement.trim().to_string();
            let k = "announcement".to_string();
            app.cm("Setting", move |c| async move {
                let mut g = c.lock().await;
                g.owner_set_setting("announcement_until", json!(until)).await?;
                g.owner_set_setting(&k, json!(text)).await?;
                g.system_settings().await
            }, |a, v| { a.sys = v; a.toast(ToastKind::Success, "Announcement saved"); });
        }
        ui.add_space(10.0);
        for (key, label) in [("registration_open", "New STClient accounts can be registered"), ("library_uploads_open", "Creators can publish to the Library")] {
            let mut on = app.sys[key].as_bool().unwrap_or(true);
            if ui.checkbox(&mut on, label).changed() {
                let k = key.to_string();
                app.ask(format!("Change '{label}'?"), format!("This takes effect for everyone immediately ({}).", if on { "on" } else { "off" }), "Confirm", false, None, move |a, _| set(a, &k, json!(on)));
            }
        }
    });
}

fn set(app: &mut App, key: &str, v: Value) {
    let k = key.to_string();
    app.cm("Setting", move |c| async move { let mut g = c.lock().await; g.owner_set_setting(&k, v).await?; g.system_settings().await }, |a, v| { a.sys = v; a.toast(ToastKind::Success, "Saved"); });
}

// ------------------------------------------------------------------ version banners (admins and owner)

fn pick_banner_image() -> Option<std::path::PathBuf> {
    rfd::FileDialog::new().set_title("Choose a banner image (PNG or JPEG, wide)").add_filter("Image", &["png", "jpg", "jpeg"]).pick_file()
}

fn version_banners(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    ui.label(RichText::new("Instances show the banner of their release line: 1.21.4 uses the 1.21 banner, 1.21.11 its own entry, 1.8.9 the 1.8 banner. Versions without an entry or image get a generated landscape.").small().color(p.weak));
    ui.add_space(8.0);
    let list = app.vbanners.clone();
    if list.is_empty() { widgets::empty_state(ui, &p, "No version banners", "Add one below. If you expected entries, check that migration 6 has been applied."); }
    for e in list {
        widgets::subtle(&p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(168.0, 64.0), egui::Sense::hover());
                match app.vbanner_image(&e) {
                    Some(t) => crate::art::paint_cover(ui.painter(), rect, &t, 8.0, Color32::WHITE),
                    None => {
                        let t = app.art.banner(&app.ctx, &e.version, None);
                        crate::art::paint_cover(ui.painter(), rect, &t, 8.0, Color32::from_gray(120));
                        let msg = if e.file_id.is_some() { "Downloading…" } else { "No image yet" };
                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, msg, egui::FontId::proportional(13.0), Color32::WHITE);
                    }
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new(format!("Minecraft {}", e.version)).strong());
                    let title = app.admin.vb_titles.entry(e.version.clone()).or_insert_with(|| e.title.clone());
                    ui.add(egui::TextEdit::singleline(title).desired_width(240.0).char_limit(60));
                    let title = title.trim().to_string();
                    ui.horizontal(|ui| {
                        let changed = !title.is_empty() && title != e.title;
                        if ui.add_enabled(changed, egui::Button::new("Save name")).clicked() {
                            let (v, t) = (e.version.clone(), title.clone());
                            app.act("Banner name saved", move |c| async move { c.lock().await.admin_set_version_banner(&v, &t, None).await });
                        }
                        if ui.button(if e.file_id.is_some() { "Change image…" } else { "Upload image…" }).clicked() {
                            if let Some(img) = pick_banner_image() {
                                let (v, t) = (e.version.clone(), if title.is_empty() { e.title.clone() } else { title.clone() });
                                app.act(&format!("Banner for {v} updated"), move |c| async move { c.lock().await.admin_set_version_banner(&v, &t, Some(&img)).await });
                            }
                        }
                        if ui.button("Remove").clicked() {
                            let v = e.version.clone();
                            app.ask(format!("Remove the {} banner?", e.title), format!("Minecraft {v} instances will use the next matching banner or a generated one."), "Remove", true, None,
                                move |a, _| a.act("Version banner removed", move |c| async move { c.lock().await.admin_delete_version_banner(&v).await }));
                        }
                    });
                });
            });
        });
        ui.add_space(4.0);
    }
    ui.add_space(8.0);
    widgets::card(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Add a version").strong());
        let (ver, name) = &mut app.admin.vb_new;
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(ver).hint_text("version, e.g. 26.4").desired_width(140.0));
            ui.add(egui::TextEdit::singleline(name).hint_text("update name").desired_width(240.0).char_limit(60));
        });
        let (v, n) = (ver.trim().to_string(), name.trim().to_string());
        let err = stclient::banners::valid_version(&v).err().map(|e| e.to_string());
        let exists = app.vbanners.iter().any(|e| e.version == v);
        if !v.is_empty() {
            if let Some(e) = &err { ui.label(RichText::new(e).small().color(p.danger)); }
            else if exists { ui.label(RichText::new("This version already has an entry; change it above.").small().color(p.weak)); }
        }
        let ok = err.is_none() && !exists && !n.is_empty();
        ui.horizontal(|ui| {
            if ui.add_enabled(ok, egui::Button::new("Choose image and add…")).clicked() {
                if let Some(img) = pick_banner_image() {
                    app.admin.vb_new = Default::default();
                    let (v2, n2) = (v.clone(), n.clone());
                    app.act(&format!("Banner for {v2} added"), move |c| async move { c.lock().await.admin_set_version_banner(&v2, &n2, Some(&img)).await });
                }
            }
            if ui.add_enabled(ok, egui::Button::new("Add without image")).clicked() {
                app.admin.vb_new = Default::default();
                app.act(&format!("{v} added"), move |c| async move { c.lock().await.admin_set_version_banner(&v, &n, None).await });
            }
        });
    });
}
