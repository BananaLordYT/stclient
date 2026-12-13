//! Likes for Community Library instances and community uploads, plus the "sign in to STClient"
//! popup shown when someone who is not signed in tries to like something.
use crate::{s, widgets::ToastKind, App};
use eframe::egui::{self, RichText};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct State {
    /// Ids I liked, per target type ("library" / "upload").
    pub mine: HashMap<String, HashSet<String>>,
    /// Like counts changed in this session (id -> count), overriding the loaded list.
    pub counts: HashMap<String, u64>,
    pub loaded_for: Option<String>,
    pub busy: HashSet<String>,
    pub login_popup: bool,
}

/// Loads what I liked once per signed-in account.
pub fn ensure_loaded(app: &mut App) {
    let Some(me) = app.me.as_ref().map(|m| s(m, "id")) else { return };
    if app.likes.loaded_for.as_deref() == Some(me.as_str()) { return; }
    app.likes.loaded_for = Some(me);
    for ty in ["library", "upload"] {
        app.cm("~", move |c| async move { c.lock().await.my_likes(ty).await }, move |a, ids| {
            a.likes.mine.insert(ty.to_string(), ids.into_iter().collect());
        });
    }
}

/// ♥ button. Hidden for Default instances; disabled on your own things; asks to sign in when signed out.
pub fn button(app: &mut App, ui: &mut egui::Ui, ty: &'static str, id: &str, count: u64, creator_id: &str, is_default: bool) {
    if is_default { return; }
    let p = app.p;
    ensure_loaded(app);
    let count = app.likes.counts.get(id).copied().unwrap_or(count);
    let liked = app.likes.mine.get(ty).map_or(false, |m| m.contains(id));
    let me = app.me.as_ref().map(|m| s(m, "id"));
    let own = me.as_deref() == Some(creator_id) && !creator_id.is_empty();
    let text = RichText::new(format!("{} {}", if liked { "♥" } else { "♡" }, count)).color(if liked { p.danger } else { p.text });
    let busy = app.likes.busy.contains(id);
    let r = ui.add_enabled(!own && !busy, egui::Button::new(text));
    let r = if own { r.on_disabled_hover_text("You can't like your own") } else { r.on_hover_text(if liked { "Unlike" } else { "Like" }) };
    if !r.clicked() { return; }
    if me.is_none() { app.likes.login_popup = true; return; }
    app.likes.busy.insert(id.to_string());
    let (c, id) = (app.community.clone(), id.to_string());
    app.spawn(async move {
        let r = c.lock().await.like_toggle(ty, &id).await;
        crate::Msg::Apply(Box::new(move |a: &mut App| {
            a.likes.busy.remove(&id);
            match r {
                Ok((liked, total)) => {
                    a.likes.counts.insert(id.clone(), total);
                    let set = a.likes.mine.entry(ty.to_string()).or_default();
                    if liked { set.insert(id); } else { set.remove(&id); }
                }
                Err(e) => a.toast(ToastKind::Error, format!("Like: {}", crate::friendly(&e))),
            }
        }))
    });
}

/// "Sign in to STClient" popup with an ✖ to close it (the same form as Settings → Accounts).
pub fn login_popup(app: &mut App, ctx: &egui::Context) {
    if !app.likes.login_popup { return; }
    if app.me.is_some() {
        app.likes.login_popup = false;
        app.toast(ToastKind::Success, "Signed in. Now you can like things!");
        return;
    }
    let p = app.p;
    let mut close = false;
    egui::Window::new("stclient-login").title_bar(false).collapsible(false).resizable(false).fixed_size([380.0, 0.0])
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Sign in to STClient").size(18.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("✖").on_hover_text("Close").clicked() { close = true; }
            });
        });
        ui.label(RichText::new("Likes need a free STClient account.").small().color(p.weak));
        ui.add_space(6.0);
        super::settings::stclient_form(app, ui);
    });
    if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) { app.likes.login_popup = false; }
}
