//! Social (STClient accounts only): friends, chats (direct and group), notifications, profiles and
//! settings (own profile + privacy).
use crate::{ago, arr, presence, s, widgets, App};
use eframe::egui::{self, Color32, RichText};
use serde_json::{json, Value};
use std::time::Instant;
use widgets::ToastKind;

#[derive(PartialEq, Clone, Copy, Default, Debug)]
pub enum Tab { #[default] Friends, Chats, Notifications, Settings, /** someone else's profile (not in the tab bar) */ Profile }

#[derive(Default)]
pub struct State {
    pub tab: Tab,
    pub dirty: bool,
    pub friends: Option<Vec<Value>>,
    pub add_name: String,
    pub convs: Vec<Value>,
    pub open_conv: Option<String>,
    pub msgs: Vec<Value>,
    pub draft: String,
    pub last_msgs: Option<Instant>,
    /// Message being edited (its id); the composer holds the new text.
    pub editing: Option<String>,
    /// Tab to return to from someone's profile.
    pub back: Tab,
    pub new_group: bool,
    pub group_name: String,
    pub group_pick: Vec<String>,
    pub notes: Vec<Value>,
    pub viewing: Option<Value>,
    pub viewing_loading: bool,
    // own profile edit
    pub about: String,
    pub status_text: String,
    pub edit_loaded: bool,
    pub blocks: Vec<Value>,
    /// Picture/file waiting to be sent with the next message.
    pub attach: Option<std::path::PathBuf>,
    /// Friends' game presence: user id -> {server, game}.
    pub games: std::collections::HashMap<String, Value>,
    pub sending_file: bool,
}

pub fn open_profile(app: &mut App, username: &str) {
    app.social.viewing = None;
    app.social.viewing_loading = true;
    if app.section != crate::Section::Social { app.social.back = Tab::Friends; }
    else if app.social.tab != Tab::Profile { app.social.back = app.social.tab; }
    app.social.tab = Tab::Profile;
    app.go(crate::Section::Social);
    let u = username.to_string();
    app.cm("Profile", move |c| async move { c.lock().await.public_profile(&u).await }, |a, v| { a.social.viewing_loading = false; a.social.viewing = Some(v); });
}

fn reload(app: &mut App) {
    app.social.dirty = false;
    match app.social.tab {
        Tab::Friends => {
            app.cm("Friends", |c| async move { c.lock().await.friends().await }, |a, v| a.social.friends = Some(arr(v)));
            app.cm("~", |c| async move { c.lock().await.blocks().await }, |a, v| a.social.blocks = arr(v));
            app.cm("~", |c| async move { c.lock().await.friends_games().await }, |a, v| {
                a.social.games = arr(v).into_iter().filter_map(|g| Some((g["user_id"].as_str()?.to_string(), g))).collect();
            });
        }
        Tab::Chats => {
            app.cm("Chats", |c| async move { c.lock().await.conversations().await }, |a, v| a.social.convs = arr(v));
            app.cm("~", |c| async move { c.lock().await.friends().await }, |a, v| a.social.friends = Some(arr(v)));
            load_msgs(app);
        }
        Tab::Notifications => app.cm("Notifications", |c| async move { c.lock().await.notifications_all().await }, |a, v| a.social.notes = arr(v)),
        Tab::Profile | Tab::Settings => {
            app.cm("", |c| async move { c.lock().await.me().await }, |a, v| { a.me = Some(v); a.social.edit_loaded = false; });
        }
    }
}

pub fn load_msgs(app: &mut App) {
    app.social.last_msgs = Some(Instant::now());
    let Some(cid) = app.social.open_conv.clone() else { return };
    let c2 = cid.clone();
    app.cm("Messages", move |c| async move {
        let mut g = c.lock().await;
        let v = g.messages_of(&c2).await?;
        let _ = g.mark_conversation_read(&c2).await;
        Ok(v)
    }, move |a, v| if a.social.open_conv.as_deref() == Some(&cid) {
        let mut m = arr(v); m.reverse();
        a.social.msgs = m;
    });
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    if app.me.is_none() { widgets::empty_state(ui, &p, "Social needs an STClient account", "Sign in or register in Settings › Accounts. Local accounts cannot use Social."); return; }
    let c = app.counts.clone();
    let badge = |n: u64| if n > 0 { format!(" ({n})") } else { String::new() };
    let tabs = [(Tab::Friends, format!("Friends{}", badge(c.pending_requests))), (Tab::Chats, format!("Chats{}", badge(c.unread_messages))),
        (Tab::Notifications, format!("Notifications{}", badge(c.unread_notifications))), (Tab::Settings, "Settings".into())];
    if let Some(t) = app.section_tabs(ui, "social", app.social.tab, &tabs) {
        app.social.tab = t;
        app.social.viewing = None;
        app.social.dirty = true;
    }
    if app.social.dirty { reload(app); }
    // keep the open conversation fresh while visible (not while editing a message)
    if app.social.tab == Tab::Chats && app.social.open_conv.is_some() && app.social.editing.is_none()
        && app.social.last_msgs.map_or(true, |t| t.elapsed().as_secs() >= if app.live { 60 } else { 5 }) { load_msgs(app); }
    match app.social.tab {
        Tab::Friends => friends(app, ui),
        Tab::Chats => chats(app, ui),
        Tab::Notifications => notifications(app, ui),
        Tab::Settings | Tab::Profile => profile(app, ui),
    }
}

fn friends(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut app.social.add_name).hint_text("username").char_limit(32).desired_width(200.0));
        if widgets::primary_if(ui, &p, "Send friend request", app.social.add_name.trim().len() >= 3).clicked() {
            let u = std::mem::take(&mut app.social.add_name);
            app.act("Friend request sent", move |c| async move { c.lock().await.friend_request(u.trim()).await });
        }
    });
    ui.add_space(8.0);
    let Some(list) = app.social.friends.clone() else { widgets::skeleton_cards(ui, &p, 4, 50.0); return };
    let me = app.my_id();
    let other = |f: &Value| if s(f, "requester") == me { f["addr"].clone() } else { f["req"].clone() };
    let incoming: Vec<&Value> = list.iter().filter(|f| f["status"] == "pending" && s(f, "addressee") == me).collect();
    let outgoing: Vec<&Value> = list.iter().filter(|f| f["status"] == "pending" && s(f, "requester") == me).collect();
    let mut accepted: Vec<&Value> = list.iter().filter(|f| f["status"] == "accepted").collect();
    accepted.sort_by_key(|f| !presence(&other(f)).1);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if !incoming.is_empty() {
            ui.label(RichText::new(format!("Friend requests ({})", incoming.len())).strong());
            for f in incoming {
                let o = other(f);
                let name = s(&o, "username");
                person_row(app, ui, &o, |app, ui| {
                    let accept = widgets::primary(ui, &app.p.clone(), "Accept");
                    widgets::test_hook(ui, "friend-accept", &accept);
                    if accept.clicked() { let n = name.clone(); app.act("Friend added", move |c| async move { c.lock().await.friend_accept(&n).await }); }
                    let decline = ui.button("Decline");
                    widgets::test_hook(ui, "friend-decline", &decline);
                    if decline.clicked() { let n = name.clone(); app.act("Request declined", move |c| async move { c.lock().await.friend_remove(&n).await }); }
                });
            }
            ui.add_space(10.0);
        }
        ui.label(RichText::new(format!("Friends ({})", accepted.len())).strong());
        if accepted.is_empty() { ui.label(RichText::new("No friends yet. Send a request by username.").color(p.weak)); }
        let w = ui.available_width();
        let cols = ((w / 280.0).floor() as usize).clamp(1, 4);
        let card_w = (w - (cols as f32 - 1.0) * 10.0) / cols as f32;
        let accepted: Vec<Value> = accepted.into_iter().map(|f| other(f)).collect();
        for row in accepted.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for o in row { friend_card(app, ui, o, card_w); }
            });
            ui.add_space(10.0);
        }
        if !outgoing.is_empty() {
            ui.add_space(10.0);
            ui.label(RichText::new("Sent requests").strong());
            for f in outgoing {
                let o = other(f);
                let name = s(&o, "username");
                person_row(app, ui, &o, |app, ui| { let cancel = ui.button("Cancel"); widgets::test_hook(ui, "friend-cancel", &cancel); if cancel.clicked() { let n = name.clone(); app.act("Request cancelled", move |c| async move { c.lock().await.friend_remove(&n).await }); } });
            }
        }
        if !app.social.blocks.is_empty() {
            ui.add_space(10.0);
            ui.label(RichText::new("Blocked").strong());
            for b in app.social.blocks.clone() {
                let n = s(&b["user"], "username");
                ui.horizontal(|ui| { ui.label(&n); if ui.small_button("Unblock").clicked() { app.act("Unblocked", move |c| async move { c.lock().await.unblock(&n).await }); } });
            }
        }
    });
}

/// What you can do with another person: the same entries for the "⋯" button and right-click,
/// on friend rows and on direct chats.
fn person_menu(app: &mut App, ui: &mut egui::Ui, name: &str, is_friend: bool) {
    let name = name.to_string();
    if ui.button("👤 View profile").clicked() { open_profile(app, &name); ui.close_menu(); }
    if app.social.tab != Tab::Chats && ui.button("💬 Message").clicked() { start_dm(app, &name); ui.close_menu(); }
    if is_friend {
        if ui.button("Remove friend").clicked() {
            let n = name.clone();
            app.ask(format!("Remove {name}?"), format!("{name} will no longer be your friend."), "Remove", true, None, move |a, _| a.act("Friend removed", move |c| async move { c.lock().await.friend_remove(&n).await }));
            ui.close_menu();
        }
    } else if ui.button("➕ Add friend").clicked() {
        let n = name.clone();
        app.act("Friend request sent", move |c| async move { c.lock().await.friend_request(&n).await });
        ui.close_menu();
    }
    ui.separator();
    if ui.button("Block").clicked() {
        let n = name.clone();
        app.ask(format!("Block {name}?"), "They will not be able to message you or send friend requests.", "Block", true, None, move |a, _| a.act("Blocked", move |c| async move { c.lock().await.block(&n).await }));
        ui.close_menu();
    }
    if ui.button("⚑ Report").clicked() { app.report = Some(("user".into(), name.clone(), name.clone())); ui.close_menu(); }
}

fn is_friend(app: &App, name: &str) -> bool {
    let me = app.my_id();
    app.social.friends.iter().flatten().any(|f| f["status"] == "accepted"
        && (if s(f, "requester") == me { &f["addr"] } else { &f["req"] })["username"].as_str() == Some(name))
}

fn person_row(app: &mut App, ui: &mut egui::Ui, prof: &Value, actions: impl FnOnce(&mut App, &mut egui::Ui)) -> egui::Response {
    let p = app.p;
    let (label, online, playing) = presence(prof);
    let name = s(prof, "username");
    let r = widgets::click_frame(ui, widgets::card(&p).inner_margin(8.0), |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            if widgets::avatar(ui, None, &name, 34.0, Some(widgets::status_color(&p, online, playing))).clicked() { open_profile(app, &name); }
            ui.vertical(|ui| {
                ui.label(RichText::new(&name).strong());
                ui.label(RichText::new(label).small().color(if online { p.ok } else { p.weak }));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| actions(app, ui));
        });
    }).response;
    ui.add_space(4.0);
    r
}

fn start_dm(app: &mut App, name: &str) {
    let n = name.to_string();
    app.cm("Message", move |c| async move { c.lock().await.start_dm(&n).await }, |a, cid| {
        a.social.tab = Tab::Chats;
        a.social.viewing = None;
        a.social.open_conv = Some(cid);
        a.social.msgs.clear();
        a.social.dirty = true;
        a.go(crate::Section::Social);
    });
}

fn conv_title(app: &App, c: &Value) -> String {
    if c["is_group"] == true { return c["name"].as_str().unwrap_or("Group").to_string(); }
    let me = app.my_name();
    c["members"].as_array().into_iter().flatten().filter_map(|m| m["user"]["username"].as_str()).find(|u| *u != me).unwrap_or("Conversation").to_string()
}

fn conv_other(app: &App, c: &Value) -> Option<String> {
    let me = app.my_name();
    c["members"].as_array().into_iter().flatten().filter_map(|m| m["user"]["username"].as_str()).find(|u| *u != me).map(String::from)
}

/// Right-click on a chat: the person menu for direct chats; Delete (creator) or Leave for groups.
fn conv_menu(app: &mut App, ui: &mut egui::Ui, c: &Value) {
    let id = s(c, "id");
    if c["is_group"] == true {
        let title = conv_title(app, c);
        if s(c, "created_by") == app.my_id() {
            if ui.button("🗑 Delete group").clicked() {
                app.ask(format!("Delete {title}?"), "The group and all its messages are deleted for everyone.", "Delete", true, None, move |a, _| {
                    let id2 = id.clone();
                    a.cm("Delete group", move |c| async move { c.lock().await.delete_group(&id2).await }, move |a, ()| closed_conv(a, &id, "Group deleted"));
                });
                ui.close_menu();
            }
        } else if ui.button("🚪 Leave group").clicked() {
            app.ask(format!("Leave {title}?"), "You will stop getting its messages. Someone in the group can add you again.", "Leave", true, None, move |a, _| {
                let id2 = id.clone();
                a.cm("Leave group", move |c| async move { c.lock().await.leave_group(&id2).await }, move |a, ()| closed_conv(a, &id, "You left the group"));
            });
            ui.close_menu();
        }
    } else if let Some(other) = conv_other(app, c) {
        let f = is_friend(app, &other);
        person_menu(app, ui, &other, f);
    }
}

fn closed_conv(a: &mut App, id: &str, msg: &str) {
    if a.social.open_conv.as_deref() == Some(id) { a.social.open_conv = None; a.social.msgs.clear(); a.social.editing = None; }
    a.social.convs.retain(|r| r["conversation"]["id"].as_str() != Some(id));
    a.toast(ToastKind::Success, msg);
    a.social.dirty = true;
}

/// Chats: direct and group chats in one list, with "New group" in the same place.
fn chats(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    egui::SidePanel::left("convs").resizable(false).exact_width(250.0).frame(egui::Frame::none().inner_margin(egui::Margin { right: 10.0, ..Default::default() })).show_inside(ui, |ui| {
        if ui.add_sized([ui.available_width(), 30.0], egui::Button::new(if app.social.new_group { "✖ Cancel new group" } else { "＋ New group" })).clicked() {
            app.social.new_group = !app.social.new_group;
            app.social.group_pick.clear();
        }
        if app.social.new_group { new_group(app, ui); }
        ui.add_space(4.0);
        egui::ScrollArea::vertical().show(ui, |ui| {
            if app.social.convs.is_empty() { ui.label(RichText::new("No chats yet. Message a friend or start a group.").color(p.weak)); }
            for row in app.social.convs.clone() {
                let c = &row["conversation"];
                let id = s(c, "id");
                let title = conv_title(app, c);
                let sel = app.social.open_conv.as_deref() == Some(&id);
                let r = conv_row(app, ui, c, &title, sel);
                if r.clicked() && !sel {
                    app.social.open_conv = Some(id);
                    app.social.msgs.clear();
                    app.social.editing = None;
                    load_msgs(app);
                }
                r.context_menu(|ui| conv_menu(app, ui, c));
            }
        });
    });
    let Some(cid) = app.social.open_conv.clone() else { widgets::empty_state(ui, &p, "Pick a chat", "Right-click a chat for more options."); return };
    composer(app, ui, &cid);
    if let Some(row) = app.social.convs.iter().find(|r| r["conversation"]["id"].as_str() == Some(cid.as_str())).cloned() {
        chat_header(app, ui, &row["conversation"]);
    }
    egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
        let me = app.my_name();
        let msgs = app.social.msgs.clone();
        for (i, m) in msgs.iter().enumerate() {
            let mine = s(&m["sender"], "username") == me;
            let head = i == 0 || starts_group(&msgs[i - 1], m);
            if head && i > 0 { ui.add_space(10.0); }
            message_row(app, ui, m, mine, head);
        }
        ui.add_space(6.0);
    });
}

fn new_group(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    widgets::subtle(&p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::TextEdit::singleline(&mut app.social.group_name).hint_text("group name").char_limit(60));
        ui.label(RichText::new("Add friends").small().color(p.weak));
        let me = app.my_id();
        let friends: Vec<String> = app.social.friends.iter().flatten().filter(|f| f["status"] == "accepted")
            .filter_map(|f| (if s(f, "requester") == me { &f["addr"] } else { &f["req"] })["username"].as_str().map(String::from)).collect();
        if friends.is_empty() { ui.label(RichText::new("Groups are made of friends. Add some friends first.").small().color(p.weak)); }
        egui::ScrollArea::vertical().id_salt("grp-pick").max_height(140.0).show(ui, |ui| {
            for f in friends {
                let mut on = app.social.group_pick.contains(&f);
                if ui.checkbox(&mut on, &f).changed() {
                    if on { app.social.group_pick.push(f); } else { app.social.group_pick.retain(|x| x != &f); }
                }
            }
        });
        let ok = !app.social.group_name.trim().is_empty() && !app.social.group_pick.is_empty();
        if widgets::primary_if(ui, &p, "Create group", ok).clicked() {
            let name = std::mem::take(&mut app.social.group_name);
            let members = std::mem::take(&mut app.social.group_pick);
            app.social.new_group = false;
            app.cm("Group", move |c| async move { c.lock().await.create_group(name.trim(), &members).await }, |a, cid| { a.social.open_conv = Some(cid); a.social.msgs.clear(); a.social.dirty = true; });
        }
    });
}

fn composer(app: &mut App, ui: &mut egui::Ui, cid: &str) {
    let p = app.p;
    egui::TopBottomPanel::bottom("composer").frame(egui::Frame::none().inner_margin(egui::Margin { top: 8.0, ..Default::default() })).show_inside(ui, |ui| {
        let editing = app.social.editing.clone();
        if editing.is_some() {
            ui.horizontal(|ui| {
                ui.label(RichText::new("✏ Editing your message").small().strong().color(p.primary));
                if ui.small_button("Cancel").clicked() { app.social.editing = None; app.social.draft.clear(); }
            });
        }
        // dropped files become the attachment
        let dropped: Vec<std::path::PathBuf> = ui.ctx().input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if let Some(f) = dropped.into_iter().next() { if editing.is_none() { set_attach(app, f); } }
        if ui.ctx().input(|i| !i.raw.hovered_files.is_empty()) {
            ui.label(RichText::new("Drop to attach (max 50 MB)").strong().color(p.primary));
        }
        if let Some(f) = app.social.attach.clone() {
            ui.horizontal(|ui| {
                let size = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
                ui.label(RichText::new(format!("📎 {} · {}", f.file_name().and_then(|n| n.to_str()).unwrap_or("file"), super::fmt_size(size))).small());
                if app.social.sending_file { ui.spinner(); ui.label(RichText::new("Uploading…").small()); }
                else if ui.small_button("✖").on_hover_text("Remove").clicked() { app.social.attach = None; }
            });
        }
        let has_attach = app.social.attach.is_some();
        ui.horizontal(|ui| {
            if editing.is_none() {
                ui.menu_button(RichText::new("＋").size(18.0), |ui| {
                    if ui.button("🖼 Image…").clicked() {
                        if let Some(f) = rfd::FileDialog::new().add_filter("Image", &["png", "jpg", "jpeg", "webp"]).pick_file() { set_attach(app, f); }
                        ui.close_menu();
                    }
                    if ui.button("📄 File…").clicked() {
                        if let Some(f) = rfd::FileDialog::new().pick_file() { set_attach(app, f); }
                        ui.close_menu();
                    }
                    ui.label(RichText::new("or drag & drop · max 50 MB").small().color(p.weak));
                }).response.on_hover_text("Add an image or file");
            }
            let r = ui.add(egui::TextEdit::singleline(&mut app.social.draft).hint_text("Write a message…").char_limit(2000).desired_width(ui.available_width() - 80.0));
            if editing.is_some() && r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) { app.social.editing = None; app.social.draft.clear(); return; }
            let label = if editing.is_some() { "Save" } else { "Send" };
            let ready = (!app.social.draft.trim().is_empty() || has_attach) && !app.social.sending_file;
            let send = (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) | widgets::primary_if(ui, &p, label, ready).clicked();
            if send && ready && has_attach && editing.is_none() {
                let text = std::mem::take(&mut app.social.draft);
                let f = app.social.attach.clone().unwrap();
                app.social.sending_file = true;
                let (c, c2) = (app.community.clone(), cid.to_string());
                app.spawn(async move {
                    let res = c.lock().await.send_message_file(&c2, text.trim(), &f).await;
                    crate::Msg::Apply(Box::new(move |a: &mut App| {
                        a.social.sending_file = false;
                        match res {
                            Ok(()) => { a.social.attach = None; load_msgs(a); }
                            Err(e) => { a.social.draft = text; a.toast(ToastKind::Error, format!("Could not send the file: {}", crate::friendly(&e))); }
                        }
                    }))
                });
            } else if send && !app.social.draft.trim().is_empty() {
                let text = std::mem::take(&mut app.social.draft);
                match app.social.editing.take() {
                    Some(mid) => app.cm("Edit", move |c| async move { c.lock().await.edit_message(&mid, text.trim()).await }, |a, ()| load_msgs(a)),
                    None => {
                        let c2 = cid.to_string();
                        app.cm("Send", move |c| async move { c.lock().await.send_message(&c2, text.trim()).await }, |a, ()| load_msgs(a));
                    }
                }
                r.request_focus();
            }
        });
    });
}

/// Messages from the same person within 7 minutes share one header, like Discord.
fn starts_group(prev: &Value, m: &Value) -> bool {
    if s(&prev["sender"], "username") != s(&m["sender"], "username") { return true; }
    let t = |v: &Value| v["created_at"].as_str().and_then(crate::iso_to_epoch);
    match (t(prev), t(m)) { (Some(a), Some(b)) => b.saturating_sub(a) > 7 * 60, _ => true }
}

/// "Today at 14:05" / "Yesterday at 09:12" / "2026-12-01 14:05", in local time.
fn stamp(t: &str) -> String {
    let Some(e) = crate::iso_to_epoch(t) else { return String::new() };
    let off = local_offset();
    let local = e as i64 + off;
    let now = crate::now_secs() as i64 + off;
    let (day, today) = (local.div_euclid(86400), now.div_euclid(86400));
    let hm = format!("{:02}:{:02}", local.rem_euclid(86400) / 3600, local.rem_euclid(3600) / 60);
    match today - day {
        0 => format!("Today at {hm}"),
        1 => format!("Yesterday at {hm}"),
        _ => { let (y, mo, d) = civil(day); format!("{y}-{mo:02}-{d:02} {hm}") }
    }
}

/// Short time for the hover gutter of grouped messages.
fn clock(t: &str) -> String {
    let Some(e) = crate::iso_to_epoch(t) else { return String::new() };
    let l = e as i64 + local_offset();
    format!("{:02}:{:02}", l.rem_euclid(86400) / 3600, l.rem_euclid(3600) / 60)
}

/// Seconds east of UTC, read once from the system (`date +%z`; Windows: tzutil bias via PowerShell is overkill, so UTC there).
fn local_offset() -> i64 {
    static OFF: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| {
        #[cfg(unix)]
        if let Ok(o) = std::process::Command::new("date").arg("+%z").output() {
            let z = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if z.len() == 5 {
                let sign = if z.starts_with('-') { -1 } else { 1 };
                if let (Ok(h), Ok(m)) = (z[1..3].parse::<i64>(), z[3..5].parse::<i64>()) { return sign * (h * 3600 + m * 60); }
            }
        }
        0
    })
}

/// Days since 1970-01-01 -> (year, month, day).
fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

/// The colour a name is drawn in: the same for a person everywhere.
fn name_color(p: &crate::theme::Palette, name: &str, mine: bool) -> Color32 {
    if mine { return p.primary; }
    let h = name.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let hue = (h % 360) as f32 / 360.0;
    egui::ecolor::Hsva::new(hue, 0.55, if p.dark { 0.95 } else { 0.6 }, 1.0).into()
}

/// A person's avatar (their uploaded picture when they have one).
fn person_avatar(app: &mut App, ui: &mut egui::Ui, prof: &Value, size: f32) -> egui::Response {
    let name = s(prof, "username");
    let id = s(prof, "id");
    let tex = if id.is_empty() { None } else { app.profile_image(&id, "avatar", prof["avatar_id"].as_str()) };
    widgets::avatar(ui, tex.as_ref(), &name, size, None)
}

/// Right-click on someone's name or picture.
fn sender_menu(app: &mut App, ui: &mut egui::Ui, name: &str, mine: bool) {
    if mine {
        if ui.button("👤 View my profile").clicked() { open_profile(app, name); ui.close_menu(); }
        if ui.button("✏ Edit my profile").clicked() { app.social.tab = Tab::Settings; app.social.viewing = None; app.social.dirty = true; ui.close_menu(); }
    } else {
        if ui.button("💬 Message").clicked() { start_dm(app, name); ui.close_menu(); }
        let f = is_friend(app, name);
        person_menu(app, ui, name, f);
    }
    ui.separator();
    let cu = ui.button("📋 Copy username");
    widgets::test_hook(ui, "sender-menu-copy", &cu);
    if cu.clicked() { ui.ctx().copy_text(name.to_string()); ui.close_menu(); }
}

/// One chat in the list on the left: avatar (the other person, or a group badge) and name.
fn conv_row(app: &mut App, ui: &mut egui::Ui, c: &Value, title: &str, sel: bool) -> egui::Response {
    let p = app.p;
    let fill = if sel { p.primary.gamma_multiply(0.25) } else { Color32::TRANSPARENT };
    let r = widgets::click_frame(ui, egui::Frame::none().fill(fill).rounding(6.0).inner_margin(egui::Margin::symmetric(6.0, 4.0)), |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            if c["is_group"] == true {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 16.0, p.secondary);
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "👥", egui::FontId::proportional(15.0), Color32::WHITE);
            } else {
                let me = app.my_name();
                let other = c["members"].as_array().into_iter().flatten().map(|m| m["user"].clone()).find(|u| u["username"].as_str() != Some(me.as_str()))
                    .unwrap_or_else(|| json!({"username": title}));
                person_avatar(app, ui, &other, 32.0);
            }
            ui.vertical(|ui| {
                ui.add_space(2.0);
                ui.label(RichText::new(title).strong().color(if sel { p.text } else { p.text.gamma_multiply(0.85) }));
                if c["is_group"] == true {
                    let n = c["members"].as_array().map_or(0, |m| m.len());
                    ui.label(RichText::new(format!("{n} members")).small().color(p.weak));
                }
            });
        });
    }).response.on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.add_space(2.0);
    r
}

/// The bar above the messages: who the chat is with, and the group's members.
fn chat_header(app: &mut App, ui: &mut egui::Ui, c: &Value) {
    let p = app.p;
    let title = conv_title(app, c);
    let me = app.my_name();
    egui::TopBottomPanel::top("chat-head").frame(egui::Frame::none().inner_margin(egui::Margin { bottom: 6.0, ..Default::default() })).show_inside(ui, |ui| {
        ui.horizontal(|ui| {
            if c["is_group"] == true {
                let members = c["members"].as_array().cloned().unwrap_or_default();
                // the title gets at most half the bar; the pictures that fit follow, then "+N"
                ui.scope(|ui| {
                    ui.set_max_width((ui.available_width() * 0.5).max(80.0));
                    widgets::trunc(ui, RichText::new(format!("👥 {title}")).size(16.0).strong());
                });
                ui.add_space(8.0);
                let step = 22.0 + ui.spacing().item_spacing.x;
                let room = ((ui.available_width() - 44.0) / step).floor().max(0.0) as usize;
                let shown = if members.len() <= room + 1 && members.len() as f32 * step <= ui.available_width() { members.len() } else { room };
                for m in members.iter().take(shown) {
                    let u = &m["user"];
                    let name = s(u, "username");
                    let r = person_avatar(app, ui, u, 22.0).on_hover_text(&name);
                    if r.clicked() { open_profile(app, &name); }
                    let mine = name == me;
                    r.context_menu(|ui| sender_menu(app, ui, &name, mine));
                }
                if shown < members.len() {
                    let rest: Vec<String> = members[shown..].iter().map(|m| s(&m["user"], "username")).collect();
                    let chip = widgets::subtle(&p).inner_margin(egui::Margin::symmetric(6.0, 2.0)).show(ui, |ui| {
                        ui.label(RichText::new(format!("+{}", rest.len())).small().strong());
                    }).response.interact(egui::Sense::click());
                    let chip = chip.on_hover_text(format!("{} more: click to see everyone", rest.len()));
                    let pop = ui.id().with("more-members");
                    if chip.clicked() { ui.memory_mut(|m| m.toggle_popup(pop)); }
                    egui::popup::popup_below_widget(ui, pop, &chip, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
                        ui.set_min_width(160.0);
                        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                            for n in &rest { if ui.button(n).clicked() { open_profile(app, n); ui.memory_mut(|m| m.close_popup()); } }
                        });
                    });
                }
            } else {
                let other = c["members"].as_array().into_iter().flatten().map(|m| m["user"].clone()).find(|u| u["username"].as_str() != Some(me.as_str()))
                    .unwrap_or_else(|| json!({"username": title}));
                let r = person_avatar(app, ui, &other, 26.0);
                let n = ui.add(egui::Label::new(RichText::new(&title).size(16.0).strong()).sense(egui::Sense::click()));
                if r.clicked() || n.clicked() { open_profile(app, &title); }
                r.context_menu(|ui| sender_menu(app, ui, &title, false));
                n.context_menu(|ui| sender_menu(app, ui, &title, false));
            }
        });
        ui.add(egui::Separator::default().spacing(4.0));
    });
    let _ = p;
}

/// One message, Discord style: the first of a group shows the sender's picture, name and time;
/// the rest line up under it. Right-click the message for Copy / Edit / Delete / Report and the
/// person's options; right-click the picture or name for the person's options.
fn message_row(app: &mut App, ui: &mut egui::Ui, m: &Value, mine: bool, head: bool) {
    let p = app.p;
    let sender = m["sender"].clone();
    let from = s(&sender, "username");
    let id = s(m, "id");
    let body = s(m, "body");
    let created = s(m, "created_at");
    let editing = app.social.editing.as_deref() == Some(id.as_str());
    const GUTTER: f32 = 52.0;
    let hover_id = ui.make_persistent_id(("msg-hover", &id));
    let hovered = ui.ctx().data(|d| d.get_temp::<bool>(hover_id)).unwrap_or(false);
    let fill = if editing { p.primary.gamma_multiply(0.15) } else if hovered { p.card } else { Color32::TRANSPARENT };
    let r = widgets::click_frame(ui, egui::Frame::none().fill(fill).rounding(4.0).inner_margin(egui::Margin { left: 4.0, right: 8.0, top: if head { 4.0 } else { 1.0 }, bottom: 1.0 }), |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if head {
                ui.add_space(4.0);
                let av = person_avatar(app, ui, &sender, 40.0).on_hover_cursor(egui::CursorIcon::PointingHand);
                if av.clicked() { open_profile(app, &from); }
                widgets::test_hook(ui, &format!("avatar-{id}"), &av);
                av.context_menu(|ui| sender_menu(app, ui, &from, mine));
                ui.add_space(GUTTER - 44.0);
            } else {
                ui.allocate_ui_with_layout(egui::vec2(GUTTER, 16.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                    ui.set_min_width(GUTTER);
                    if hovered { ui.label(RichText::new(clock(&created)).size(9.5).color(p.weak)); }
                });
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                if head {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let n = ui.add(egui::Label::new(RichText::new(&from).strong().color(name_color(&p, &from, mine))).sense(egui::Sense::click()))
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if n.clicked() { open_profile(app, &from); }
                        n.context_menu(|ui| sender_menu(app, ui, &from, mine));
                        ui.label(RichText::new(stamp(&created)).size(10.5).color(p.weak)).on_hover_text(ago(&created));
                    });
                }
                if m["file_id"].is_string() { attachment(app, ui, m, false); }
                if !body.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.add(egui::Label::new(RichText::new(&body).color(p.text)).wrap());
                        if m["edited_at"].is_string() { ui.label(RichText::new("(edited)").size(10.0).color(p.weak)); }
                    });
                }
            });
        });
    }).response;
    let hot = r.hovered() || r.context_menu_opened();
    ui.ctx().data_mut(|d| d.insert_temp(hover_id, hot));
    widgets::test_hook(ui, &format!("msg-{id}"), &r);
    let menu = |app: &mut App, ui: &mut egui::Ui| {
        ui.set_min_width(170.0);
        if !body.is_empty() && ui.button("📋 Copy text").clicked() { ui.ctx().copy_text(body.clone()); ui.close_menu(); }
        if mine {
            if !body.is_empty() && ui.button("✏ Edit message").clicked() { app.social.editing = Some(id.clone()); app.social.draft = body.clone(); ui.close_menu(); }
            if ui.button(RichText::new("🗑 Delete message").color(p.danger)).clicked() {
                let mid = id.clone();
                app.ask("Delete message?", "It is deleted for everyone in this chat.", "Delete", true, None, move |a, _| {
                    let m2 = mid.clone();
                    a.cm("Delete", move |c| async move { c.lock().await.delete_message(&m2).await }, move |a, ()| { a.social.msgs.retain(|x| x["id"].as_str() != Some(mid.as_str())); load_msgs(a); });
                });
                ui.close_menu();
            }
        } else {
            if ui.button("🗑 Delete for me").clicked() {
                let mid = id.clone();
                app.ask("Delete for you?", "The message is hidden for you only. Others in the chat still see it.", "Delete for me", true, None, move |a, _| {
                    let m2 = mid.clone();
                    a.cm("Delete for me", move |c| async move { c.lock().await.hide_message(&m2).await }, move |a, ()| a.social.msgs.retain(|x| x["id"].as_str() != Some(mid.as_str())));
                });
                ui.close_menu();
            }
            if ui.button("⚑ Report message").clicked() { app.report = Some(("message".into(), id.clone(), format!("message from {from}"))); ui.close_menu(); }
        }
        ui.separator();
        ui.label(RichText::new(&from).small().strong().color(p.weak));
        if mine { if ui.button("👤 View my profile").clicked() { open_profile(app, &from); ui.close_menu(); } }
        else {
            let vp = ui.button("👤 View profile");
            widgets::test_hook(ui, "msg-menu-profile", &vp);
            if vp.clicked() { open_profile(app, &from); ui.close_menu(); }
            if ui.button("💬 Message").clicked() { start_dm(app, &from); ui.close_menu(); }
            if !is_friend(app, &from) && ui.button("➕ Add friend").clicked() {
                let n = from.clone();
                app.act("Friend request sent", move |c| async move { c.lock().await.friend_request(&n).await });
                ui.close_menu();
            }
        }
    };
    r.context_menu(|ui| menu(app, ui));
}

fn note_text(n: &Value) -> String {
    let from = n["from_name"].as_str().unwrap_or("Someone");
    let d = &n["data"];
    match n["kind"].as_str().unwrap_or("") {
        "friend_request" => format!("{from} sent you a friend request"),
        "friend_accepted" => format!("{from} accepted your friend request"),
        "message" => format!("New message from {from}"),
        "comment" => format!("{from} commented on your upload"),
        "creator_suspended" => format!("Your creator status was suspended. Reason: {}{}", d["reason"].as_str().unwrap_or(""),
            if d["can_reapply"] == true { ". You may apply again." } else { "" }),
        "creator_can_reapply" => "You may apply to become a creator again".into(),
        "creator_application" => format!("{from} applied to become a creator"),
        "application_decision" => if d["approved"] == true { "Your creator application was accepted!".into() }
            else { format!("Your creator application was rejected. Reason: {}", d["reason"].as_str().unwrap_or("")) },
        k => format!("{} {}", k.replace('_', " "), d),
    }
}

fn notifications(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    ui.horizontal(|ui| {
        if ui.button("Mark all as read").clicked() {
            app.cm("", |c| async move { c.lock().await.mark_all_read().await }, |a, ()| { a.social.dirty = true; a.poll_counts(); });
        }
    });
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if app.social.notes.is_empty() { widgets::empty_state(ui, &p, "No notifications", ""); }
        for n in app.social.notes.clone() {
            let unread = n["read"] == false;
            let r = widgets::click_frame(ui, widgets::card(&p).inner_margin(10.0).fill(if unread { p.primary.gamma_multiply(0.08) } else { p.card }), |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    if unread { ui.label(RichText::new("•").color(p.primary)); }
                    ui.label(RichText::new(note_text(&n)).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(RichText::new(ago(&s(&n, "created_at"))).small().color(p.weak)));
                });
            }).response;
            if r.clicked() {
                let id = s(&n, "id");
                if unread { app.cm("", move |c| async move { c.lock().await.mark_notification_read(&id).await }, |a, ()| { a.social.dirty = true; a.poll_counts(); }); }
                match n["kind"].as_str() {
                    Some("friend_request") => { app.social.tab = Tab::Friends; app.social.dirty = true; }
                    Some("message") => { app.social.tab = Tab::Chats; app.social.open_conv = n["data"]["conversation"].as_str().map(String::from); app.social.dirty = true; }
                    Some("creator_application") if app.is_admin() => { app.admin.tab = super::admin::Tab::Applications; app.admin.dirty = true; app.go(crate::Section::Admin); }
                    _ => {}
                }
            }
            ui.add_space(4.0);
        }
    });
}

fn profile(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    if app.social.viewing_loading { ui.spinner(); return; }
    let own = app.social.viewing.is_none();
    if own && app.social.tab == Tab::Profile { app.social.tab = Tab::Settings; }
    let prof = match &app.social.viewing { Some(v) => v.clone(), None => app.me.clone().unwrap_or(Value::Null) };
    let id = s(&prof, "id");
    let name = s(&prof, "username");
    if !own && ui.button("‹ Back").clicked() { app.social.viewing = None; app.social.tab = app.social.back; app.social.dirty = true; return; }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        // banner + avatar
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 150.0), egui::Sense::hover());
        match app.profile_image(&id, "banner", prof["banner_id"].as_str()) {
            Some(t) => crate::art::paint_cover(ui.painter(), rect, &t, 12.0, Color32::WHITE),
            None => { let t = app.art.banner(&app.ctx, &name, Some("fabric")); crate::art::paint_cover(ui.painter(), rect, &t, 12.0, Color32::WHITE); }
        }
        let av = app.profile_image(&id, "avatar", prof["avatar_id"].as_str());
        let (label, online, playing) = presence(&prof);
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(rect.left_bottom() + egui::vec2(20.0, -44.0), egui::vec2(600.0, 90.0))));
        c.horizontal(|ui| {
            widgets::avatar(ui, av.as_ref(), &name, 84.0, Some(widgets::status_color(&p, online, playing)));
        });
        ui.add_space(48.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(&name).size(22.0).strong());
            if let Some(r) = prof["role"].as_object() {
                let col = r.get("color").and_then(|c| c.as_str()).and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok())
                    .map(|v| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)).unwrap_or(p.secondary);
                ui.label(RichText::new(r.get("name").and_then(|n| n.as_str()).unwrap_or("")).strong().color(col));
            }
            if prof["is_creator"] == true { ui.label(RichText::new("Creator").small().color(p.primary)); }
        });
        ui.label(RichText::new(label).color(if online { p.ok } else { p.weak }));
        if let Some(st) = prof["custom_status"].as_str().filter(|s| !s.is_empty()) { ui.label(RichText::new(format!("“{st}”")).italics()); }
        ui.add_space(8.0);
        if own {
            own_editor(app, ui);
            ui.add_space(8.0);
            privacy(app, ui);
        } else {
            if let Some(a) = prof["about"].as_str().filter(|s| !s.is_empty()) {
                widgets::card(&p).show(ui, |ui| { ui.set_width(ui.available_width()); ui.label(RichText::new("About me").strong()); ui.label(a); });
            }
            ui.horizontal(|ui| {
                if widgets::primary(ui, &p, "💬 Message").clicked() { start_dm(app, &name); }
                if !is_friend(app, &name) && ui.button("➕ Add friend").clicked() { let n = name.clone(); app.act("Friend request sent", move |c| async move { c.lock().await.friend_request(&n).await }); }
                let f = is_friend(app, &name);
                widgets::dots_menu(ui, |ui| person_menu(app, ui, &name, f));
            });
            let creations = prof["creations"].as_array().cloned().unwrap_or_default();
            if !creations.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("Library creations").strong());
                for cr in creations {
                    ui.label(format!("📚 {} — Minecraft {} {} · ⬇ {}", s(&cr, "name"), s(&cr, "mc_version"), cr["loader"].as_str().map(super::cap).unwrap_or_default(), cr["downloads"].as_u64().unwrap_or(0)));
                }
            }
            ui.label(RichText::new(format!("Member since {}", s(&prof, "created_at").get(0..10).unwrap_or(""))).small().color(p.weak));
        }
    });
}

fn own_editor(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    if !app.social.edit_loaded {
        let me = app.me.clone().unwrap_or(Value::Null);
        app.social.about = s(&me, "about");
        app.social.status_text = s(&me, "custom_status");
        app.social.edit_loaded = true;
    }
    widgets::card(&p).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(620.0));
        ui.label(RichText::new("Edit profile").strong());
        ui.horizontal(|ui| {
            if ui.button("Change picture…").clicked() { upload_image(app, false); }
            if ui.button("Change banner…").clicked() { upload_image(app, true); }
        });
        ui.label("Custom status");
        ui.add(egui::TextEdit::singleline(&mut app.social.status_text).char_limit(80).hint_text("e.g. building a castle"));
        ui.label("About me");
        ui.add(egui::TextEdit::multiline(&mut app.social.about).char_limit(1000).desired_rows(4));
        if widgets::primary(ui, &p, "Save profile").clicked() {
            let patch = json!({"about": app.social.about.trim(), "custom_status": app.social.status_text.trim()});
            app.cm("Profile", move |c| async move { let mut g = c.lock().await; g.update_me(patch).await?; g.me().await }, |a, me| { a.me = Some(me); a.toast(ToastKind::Success, "Profile saved"); });
        }
    });
}

fn upload_image(app: &mut App, banner: bool) {
    let Some(f) = rfd::FileDialog::new().add_filter("Image", &["png", "jpg", "jpeg", "webp", "gif"]).pick_file() else { return };
    app.cm(if banner { "Banner" } else { "Picture" }, move |c| async move {
        let mut g = c.lock().await;
        if banner { g.set_profile_banner(&f).await?; } else { g.set_avatar(&f).await?; }
        g.me().await
    }, |a, me| { a.me = Some(me); a.toast(ToastKind::Success, "Updated"); });
}

fn privacy(app: &mut App, ui: &mut egui::Ui) {
    let p = app.p;
    let me = app.me.clone().unwrap_or(Value::Null);
    widgets::card(&p).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(520.0));
        ui.label(RichText::new("Who can message me").strong());
        let mut friends_only = me["friends_only_messages"] == true;
        let before = friends_only;
        ui.radio_value(&mut friends_only, false, "Anyone");
        ui.radio_value(&mut friends_only, true, "Friends only");
        if friends_only != before { patch(app, json!({"friends_only_messages": friends_only})); }
        ui.add_space(10.0);
        ui.label(RichText::new("Join").strong());
        let mut share = me["share_server"] != false;
        if ui.checkbox(&mut share, "Let friends see which server I'm playing on, so they can join me").changed() {
            patch(app, json!({"share_server": share}));
        }
        ui.add_space(10.0);
        ui.label(RichText::new("Who can send me friend requests").strong());
        let mut fr = me["friend_requests"].as_str().unwrap_or("anyone").to_string();
        let b2 = fr.clone();
        ui.radio_value(&mut fr, "anyone".to_string(), "Anyone");
        ui.radio_value(&mut fr, "none".to_string(), "No one");
        ui.label(RichText::new("“No one” only stops incoming requests. You can still send requests yourself.").small().color(p.weak));
        if fr != b2 { patch(app, json!({"friend_requests": fr})); }
    });
    ui.add_space(8.0);
    widgets::card(&p).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(520.0));
        super::settings::social_mod_toggle(app, ui);
    });
}

fn patch(app: &mut App, v: Value) {
    app.cm("Privacy", move |c| async move { let mut g = c.lock().await; g.update_me(v).await?; g.me().await }, |a, me| { a.me = Some(me); a.toast(ToastKind::Success, "Saved"); });
}


const MAX_ATTACH: u64 = 50 * 1024 * 1024;

fn set_attach(app: &mut App, f: std::path::PathBuf) {
    match std::fs::metadata(&f) {
        Ok(m) if m.is_file() && m.len() <= MAX_ATTACH && m.len() > 0 => app.social.attach = Some(f),
        Ok(m) if m.len() > MAX_ATTACH => app.toast(ToastKind::Error, format!("That file is {}; the limit is 50 MB", super::fmt_size(m.len()))),
        _ => app.toast(ToastKind::Error, "That can't be sent (pick a file, not a folder)"),
    }
}

/// Picture (shown inline, click to save) or file card (click to save) of a chat message.
fn attachment(app: &mut App, ui: &mut egui::Ui, m: &Value, mine: bool) {
    let p = app.p;
    let id = s(m, "id");
    let name = s(m, "file_name");
    let size = m["file_size"].as_u64().unwrap_or(0);
    if m["file_kind"] == "image" {
        let c = app.community.clone();
        let id2 = id.clone();
        let tex = app.image(&format!("chatimg:{id}"), move || async move { c.lock().await.message_file(&id2).await });
        match tex {
            Some(t) => {
                let sz = t.size_vec2();
                let scale = (320.0 / sz.x).min(240.0 / sz.y).min(1.0);
                let r = ui.add(egui::Image::new(&t).fit_to_exact_size(sz * scale).rounding(6.0).sense(egui::Sense::click()));
                if r.on_hover_text(format!("{name} · click to save")).clicked() { save_attachment(app, &id, &name); }
            }
            None => { ui.add(egui::Spinner::new()); }
        }
    } else {
        let col = if mine { Color32::WHITE } else { p.text };
        let r = widgets::click_frame(ui, egui::Frame::none().fill(Color32::from_black_alpha(40)).rounding(6.0).inner_margin(8.0), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("📄").size(20.0));
                ui.vertical(|ui| {
                    ui.label(RichText::new(&name).strong().color(col));
                    ui.label(RichText::new(super::fmt_size(size)).small().color(col.gamma_multiply(0.8)));
                });
                ui.label(RichText::new("⬇").size(16.0).color(col));
            });
        }).response;
        if r.on_hover_text("Save this file").clicked() { save_attachment(app, &id, &name); }
    }
}

fn save_attachment(app: &mut App, id: &str, name: &str) {
    let Some(dir) = rfd::FileDialog::new().set_title(format!("Save {name} to…")).pick_folder() else { return };
    let id = id.to_string();
    app.cm("Download", move |c| async move { c.lock().await.save_message_file(&id, &dir).await }, |a, path| {
        a.toast(ToastKind::Success, format!("Saved {}", path.display()));
    });
}


/// A friend's box: online dot; About me and the usual profile bits; when they play on a server, Join.
fn friend_card(app: &mut App, ui: &mut egui::Ui, o: &Value, w: f32) {
    let p = app.p;
    let name = s(o, "username");
    let id = s(o, "id");
    let (label, online, playing) = presence(o);
    let game = app.social.games.get(&id).cloned().filter(|_| online);
    let server = game.as_ref().and_then(|g| g["server"].as_str().map(String::from)).filter(|_| playing);
    let r = widgets::click_frame(ui, widgets::card(&p).inner_margin(12.0), |ui| {
        ui.set_width(w - 24.0);
        ui.set_min_height(150.0);
        // the card sits in a row of cards: stack its own contents top to bottom
        ui.vertical(|ui| {
        ui.horizontal(|ui| {
            let av = app.profile_image(&id, "avatar", o["avatar_id"].as_str());
            if widgets::avatar(ui, av.as_ref(), &name, 46.0, Some(widgets::status_color(&p, online, playing))).clicked() { open_profile(app, &name); }
            widgets::row_with_actions(ui, egui::Align::Min, |ui| {
                widgets::dots_menu(ui, |ui| person_menu(app, ui, &name, true));
            }, |ui| {
                ui.vertical(|ui| {
                    widgets::trunc(ui, RichText::new(&name).strong().size(15.0));
                    widgets::trunc(ui, RichText::new(&label).small().color(if playing { p.primary } else if online { p.ok } else { p.weak }));
                });
            });
        });
        if let Some(st) = o["custom_status"].as_str().filter(|x| !x.trim().is_empty()) {
            ui.add(egui::Label::new(RichText::new(format!("“{st}”")).italics().small()).wrap());
        }
        ui.add_space(4.0);
        if let Some(srv) = &server {
            let g = game.as_ref().and_then(|g| g["game"].as_str()).unwrap_or("");
            widgets::subtle(&p).inner_margin(8.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    widgets::row_with_actions(ui, egui::Align::Center, |ui| {
                        if widgets::primary(ui, &p, "Join").on_hover_text(if app.playing.is_some() { "Switch your running game to their server" } else { "Start Minecraft straight into their server" }).clicked() {
                            join_friend(app, srv.clone(), g.to_string());
                        }
                    }, |ui| {
                        ui.vertical(|ui| {
                            widgets::trunc(ui, RichText::new(format!("🎮 {srv}")).strong()).on_hover_text(srv.as_str());
                            if !g.is_empty() { widgets::trunc(ui, RichText::new(format!("Minecraft {g}")).small().color(p.weak)); }
                        });
                    });
                });
            });
        } else if playing {
            ui.label(RichText::new("In a world or menu (not on a server)").small().color(p.weak));
        } else {
            let about = s(o, "about");
            if !about.trim().is_empty() {
                let short: String = about.chars().take(160).collect();
                ui.add(egui::Label::new(RichText::new(short).small().color(p.weak)).wrap());
            } else {
                ui.label(RichText::new("No About me yet.").small().color(p.weak));
            }
            if let Some(t) = o["created_at"].as_str().and_then(|t| t.get(0..10)) {
                ui.label(RichText::new(format!("Member since {t}")).small().color(p.weak));
            }
        }
        ui.add_space(4.0);
        if ui.button("💬 Message").clicked() { start_dm(app, &name); }
        });
    }).response;
    r.context_menu(|ui| person_menu(app, ui, &name, true));
}

/// Join a friend's server: picks a local instance of the same Minecraft version (and loader if
/// possible), restarts the running game into it after asking, and shows Home.
fn join_friend(app: &mut App, server: String, game: String) {
    let mc = game.split_whitespace().next().unwrap_or("").to_string();
    let loader = game.split_whitespace().nth(1).map(|l| l.to_lowercase());
    let sel = app.settings.selected_instance.clone();
    let mut cands: Vec<&stclient::instance::Instance> = app.instances.iter().filter(|i| mc.is_empty() || i.mc_version == mc).collect();
    cands.sort_by_key(|i| (
        i.loader.as_ref().map(|l| l.kind.to_lowercase()) != loader,
        Some(&i.name) != sel.as_ref(),
        std::cmp::Reverse(i.last_played),
    ));
    let pick = cands.first().map(|i| i.name.clone()).or_else(|| app.playing.clone()).or(sel);
    let Some(inst) = pick else { app.toast(ToastKind::Error, "Create an instance first"); return };
    if !mc.is_empty() && app.instances.iter().find(|i| i.name == inst).map_or(false, |i| i.mc_version != mc) {
        app.toast(ToastKind::Info, format!("You have no Minecraft {mc} instance; trying with {inst}"));
    }
    app.home.tab = super::home::Tab::Overview;
    app.go(crate::Section::Home);
    super::game::join(app, inst, stclient::launch::QuickPlay::Server(server));
}
