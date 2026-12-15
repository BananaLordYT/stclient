//! Headless UI tests: every section, tab and navigation layout is rendered for several frames
//! with realistic sample data, in both themes, to catch panics and layout logic errors.
use super::*;
use crate::pages::{admin, content, instances, library, settings as set_page, social};
use serde_json::json;
use stclient::{importer, mods};

fn data_dir(tag: &str) -> Paths {
    let root = std::env::temp_dir().join(format!("stclient-gui-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    Paths { root }
}

fn run_frames(app: &mut App, ctx: &egui::Context, n: usize) {
    for i in 0..n {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1180.0, 760.0))),
            time: Some(i as f64 * 0.05 + 10.0),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| app.frame(ctx));
    }
}

fn staff_me() -> Value {
    json!({"id": "00000000-0000-0000-0000-000000000001", "username": "BananaLordCool", "is_creator": true, "about": "hi", "custom_status": "building",
           "friends_only_messages": false, "friend_requests": "anyone", "account_kind": "password", "status": "online",
           "last_seen": chrono_now_iso(), "created_at": "2026-01-02T03:04:05+00:00",
           "role": {"name": "Owner", "color": "#ffaa00", "permissions": {"owner": true, "admin": true}}})
}

fn project(i: u32) -> mods::Project {
    mods::Project {
        source: if i % 2 == 0 { mods::Source::Modrinth } else { mods::Source::CurseForge },
        id: format!("p{i}"), title: format!("Project {i} with a fairly long title"), description: "A description that is long enough to need truncation. ".repeat(6),
        author: "someone".into(), downloads: 1_234_567 * i as u64, url: "https://modrinth.com".into(), icon_url: None,
        categories: vec!["optimization".into(), "utility".into()], game_versions: vec!["1.20.1".into(), "1.21".into()], loaders: vec!["fabric".into()],
    }
}

fn fill_samples(app: &mut App) {
    let me_id = "00000000-0000-0000-0000-000000000001";
    let friend = |name: &str, status: &str| json!({"id": format!("id-{name}"), "username": name, "status": status, "activity": "Create", "last_seen": chrono_now_iso(),
        "about": "I build castles and redstone stuff all day long", "custom_status": "afk", "created_at": "2026-02-01T00:00:00+00:00"});
    app.social.games.insert("id-Alex".into(), json!({"user_id": "id-Alex", "server": "mc.example.net", "game": "1.20.1 Fabric"}));
    app.social.friends = Some(vec![
        json!({"requester": me_id, "addressee": "x", "status": "accepted", "req": friend("BananaLordCool", "online"), "addr": friend("Alex", "playing")}),
        json!({"requester": "y", "addressee": me_id, "status": "pending", "req": friend("Bob", "offline"), "addr": friend("BananaLordCool", "online")}),
        json!({"requester": me_id, "addressee": "z", "status": "pending", "req": friend("BananaLordCool", "online"), "addr": friend("Carol", "away")}),
    ]);
    app.social.convs = vec![
        json!({"conversation": {"id": "c1", "is_group": false, "members": [{"user": {"username": "BananaLordCool"}}, {"user": {"username": "Alex"}}]}}),
        json!({"conversation": {"id": "c2", "is_group": true, "name": "Builders", "members": []}}),
    ];
    app.social.open_conv = Some("c1".into());
    app.social.last_msgs = Some(std::time::Instant::now());
    app.social.msgs = vec![
        json!({"id": "m1", "body": "hello there", "created_at": "2026-12-01T10:00:00+00:00", "sender": {"username": "Alex"}}),
        json!({"id": "m3", "body": "", "file_id": "f1", "file_kind": "file", "file_name": "world.zip", "file_size": 1_234_567, "created_at": "2026-12-01T10:00:30+00:00", "sender": {"username": "Alex"}}),
        json!({"id": "m4", "body": "look", "file_id": "f2", "file_kind": "image", "file_name": "shot.png", "file_size": 99_000, "created_at": "2026-12-01T10:00:40+00:00", "sender": {"username": "BananaLordCool"}}),
        json!({"id": "m2", "body": "hi! ".repeat(60), "created_at": "2026-12-01T10:01:00+00:00", "edited_at": "2026-12-01T10:02:00+00:00", "sender": {"username": "BananaLordCool"}}),
    ];
    app.social.notes = ["friend_request", "message", "creator_suspended", "application_decision", "creator_application", "something_new"].iter().enumerate()
        .map(|(i, k)| json!({"id": format!("n{i}"), "kind": k, "read": i % 2 == 0, "created_at": "2026-12-01T10:00:00+00:00", "from_name": "Alex",
                             "data": {"reason": "spam", "approved": false, "can_reapply": true}})).collect();
    app.social.blocks = vec![json!({"user": {"username": "Troll"}})];

    app.admin.dash = Some(json!({"users": 120, "online": 7, "creators": 9, "library": 14, "open_reports": 2, "pending_applications": 1, "bans": 3, "new_users_7d": 11}));
    app.admin.person_id = Some("00000000-0000-0000-0000-000000000002".into());
    app.admin.person = Some(json!({
        "profile": {"id": "00000000-0000-0000-0000-000000000002", "username": "Player123", "is_creator": true, "created_at": "2026-02-01T00:00:00+00:00",
                    "account_kind": "password", "mc_name": "Player123", "about": "I make packs", "status": "offline", "last_seen": "2026-12-01T00:00:00+00:00"},
        "role": {"id": "r1", "name": "Moderator", "color": "#55aaff"},
        "ban": {"reason": "griefing", "until": "2027-01-01T00:00:00+00:00"}, "device_banned": true, "devices": 2,
        "standing": {"suspensions": 1, "permanent": false},
        "library": [{"id": "00000000-0000-0000-0000-00000000000a", "name": "SkyBlock rizzlers", "description": "d", "mc_version": "1.20.1", "loader": "fabric", "status": "published", "downloads": 5, "banner_color": "#336699"}],
        "uploads": [{"id": "00000000-0000-0000-0000-00000000000b", "title": "Cool mod", "description": "d", "kind": "mod", "mc_versions": ["1.20.1"], "loaders": ["fabric"], "status": "published", "downloads": 2}],
        "reports_against": 1,
        "logs": [{"id": "l1", "action": "library_published", "summary": "Player123 uploaded \"SkyBlock rizzlers\"", "actor_name": "Player123", "created_at": "2026-12-01T10:00:00+00:00", "details": {}},
                 {"id": "l2", "action": "creator_suspended", "summary": "Player123 was suspended from Creator", "actor_name": "BananaLordCool", "created_at": "2026-12-02T10:00:00+00:00", "details": {"reason": "stolen content"}}]
    }));
    app.admin.reports = vec![
        json!({"id": "00000000-0000-0000-0000-0000000000r1", "target_type": "library", "target_id": "x", "target_name": "SkyBlock rizzlers", "creator_id": "c", "creator_name": "Player123", "reporter": "Alex", "reason": "copied", "created_at": "2026-12-01T10:00:00+00:00"}),
        json!({"id": "r2", "target_type": "user", "target_id": "y", "target_name": null, "creator_id": null, "creator_name": null, "reporter": "Bob", "reason": "rude", "created_at": "2026-12-01T10:00:00+00:00"}),
    ];
    app.admin.apps = vec![
        json!({"id": "a1", "user_id": "u", "username": "NewGuy", "mc_name": null, "message": "I make maps", "created_at": "2026-12-01T10:00:00+00:00", "previously_suspended": true, "permanent": false}),
        json!({"id": "a2", "user_id": "u2", "username": "Banned", "mc_name": "B", "message": "pls", "created_at": "2026-12-01T10:00:00+00:00", "previously_suspended": true, "permanent": true}),
    ];
    app.admin.roles = vec![json!({"id": "r0", "name": "Owner", "color": "#ffaa00", "permissions": {"owner": true}}), json!({"id": "r1", "name": "Moderator", "color": "#55aaff", "permissions": {"manage_reports": true}})];
    app.admin.logs = app.admin.person.as_ref().unwrap()["logs"].as_array().unwrap().clone();
    app.sys = json!({"announcement": "Server maintenance on Friday", "announcement_until": now_secs() + 86400 * 3, "registration_open": true, "library_uploads_open": false});

    app.lib.loaded = true;
    app.lib.list = (0..5).map(|i| json!({"id": format!("00000000-0000-0000-0000-00000000010{i}"), "name": format!("Pack {i}"), "description": "desc ".repeat(30),
        "mc_version": "1.20.1", "loader": if i % 2 == 0 { json!("fabric") } else { json!(null) }, "downloads": i * 100, "creator_name": "Player123",
        "role_color": "#55aaff", "official": i == 0, "is_default": i < 2, "banner_color": if i == 1 { json!("#aa3355") } else { json!(null) }, "part_count": 2, "total_size": 90_000_000,
        "mods": [{"title": "Sodium"}, {"name": "x.jar"}]})).collect();
    app.lib.detail = app.lib.list.first().cloned();

    // version banners: one with a cached image, one still downloading, one without image
    let fid = "0000aaaa-0000-0000-0000-000000000001";
    let img = stclient::banners::image_path(&app.paths, fid);
    std::fs::create_dir_all(img.parent().unwrap()).unwrap();
    let mut png = std::io::Cursor::new(vec![]);
    image::RgbaImage::from_pixel(32, 12, image::Rgba([200, 80, 40, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    std::fs::write(&img, png.into_inner()).unwrap();
    app.vbanners = vec![
        stclient::banners::Entry { version: "1.20".into(), title: "Trails & Tales".into(), file_id: Some(fid.into()) },
        stclient::banners::Entry { version: "1.21".into(), title: "Tricky Trials".into(), file_id: Some("0000bbbb-0000-0000-0000-000000000002".into()) },
        stclient::banners::Entry { version: "26.1".into(), title: "Chase the Skies".into(), file_id: None },
    ];
    app.admin.vb_new = ("26.4".into(), "Next drop".into());
    app.content.started = true;
    app.content.results = (1..6).map(project).collect();
    app.content.detail = Some(project(2));
    app.content.uploads = Some(vec![json!({"id": "u1", "title": "Upload", "kind": "mod", "version": "1.0", "description": "d", "downloads": 3, "mc_versions": ["1.20.1"]})]);
    app.content.can_apply = Some(true);

    app.counts = Counts { unread_messages: 3, pending_requests: 1, unread_notifications: 120 };
    app.update.staged = Some(updater::Staged { version: "9.9.9".into(), file: "/nonexistent".into(), sha256: String::new() });
    app.online = Some(true);
    app.versions = vec!["1.21".into(), "1.20.1".into()];
    app.latest = ("1.21".into(), "26w01a".into());
}

fn every_view(app: &mut App, ctx: &egui::Context) {
    use Section::*;
    for sec in [Home, Instances, Content, Library, Social, Admin, Settings] {
        app.go(sec);
        run_frames(app, ctx, 3);
    }
    for v in [instances::View::List, instances::View::Details("Test World".into()), instances::View::Create, instances::View::Import] {
        app.inst.view = v;
        app.go(Section::Instances);
        for t in [instances::DetailTab::Overview, instances::DetailTab::Mods, instances::DetailTab::ResourcePacks, instances::DetailTab::Shaders, instances::DetailTab::Worlds, instances::DetailTab::Backups, instances::DetailTab::Settings] {
            app.inst.tab = t;
            run_frames(app, ctx, 2);
        }
    }
    app.inst.scanned = Some(vec![importer::Detected { launcher: "Prism Launcher".into(), root: "/x".into(), known: true, instances: vec![
        importer::Candidate { name: "A".into(), game_dir: "/nonexistent".into(), mc_version: None, loader: Some("fabric".into()), loader_version: None,
                              format: "mmc".into(), counts: vec![("mods".into(), 3)], problem: Some("missing".into()) }] },
        importer::Detected { launcher: "Weird".into(), root: "/y".into(), known: false, instances: vec![] }]);
    app.inst.view = instances::View::Import;
    run_frames(app, ctx, 2);
    app.inst.view = instances::View::List;

    for t in [content::Tab::Mods, content::Tab::ResourcePacks, content::Tab::Shaders, content::Tab::Community] {
        app.content.tab = t;
        app.go(Section::Content);
        run_frames(app, ctx, 2);
    }
    for t in [library::Tab::Default, library::Tab::Community, library::Tab::Manage] {
        app.lib.tab = t;
        app.lib.loaded = true;
        app.go(Section::Library);
        run_frames(app, ctx, 2);
    }
    app.lib.creating = true;
    app.lib.publish_default = true;
    for k in [library::SrcKind::Instance, library::SrcKind::Folder, library::SrcKind::Archive] { app.lib.src_kind = k; app.go(Section::Library); run_frames(app, ctx, 2); }
    app.lib.use_color = true;
    run_frames(app, ctx, 2);
    app.lib.creating = false;
    run_frames(app, ctx, 2);

    for t in [social::Tab::Friends, social::Tab::Chats, social::Tab::Notifications, social::Tab::Settings] {
        app.social.tab = t;
        app.social.dirty = false;
        app.go(Section::Social);
        run_frames(app, ctx, 2);
    }
    app.social.viewing = Some(json!({"id": "00000000-0000-0000-0000-000000000003", "username": "Alex", "about": "hey", "custom_status": "mining", "status": "playing",
        "activity": "Create", "last_seen": chrono_now_iso(), "created_at": "2026-03-01T00:00:00+00:00", "role": {"name": "Moderator", "color": "#55aaff"},
        "is_creator": true, "creations": [{"name": "Pack", "mc_version": "1.20.1", "loader": "fabric", "downloads": 3}]}));
    app.social.tab = social::Tab::Profile;
    run_frames(app, ctx, 2);
    app.social.viewing = None;
    // chats: new-group form and editing a message
    app.social.tab = social::Tab::Chats;
    app.social.new_group = true;
    app.social.editing = Some("m2".into());
    app.social.draft = "edited text".into();
    run_frames(app, ctx, 2);
    app.social.new_group = false;
    app.social.editing = None;
    app.social.draft.clear();

    for t in [admin::Tab::Dashboard, admin::Tab::People, admin::Tab::Reports, admin::Tab::Applications, admin::Tab::Roles, admin::Tab::Banners, admin::Tab::Logs, admin::Tab::System] {
        app.admin.tab = t;
        app.admin.dirty = false;
        app.go(Section::Admin);
        run_frames(app, ctx, 2);
    }
    app.admin.edit = Some(admin::Edit { kind: "library".into(), id: "x".into(), name: "n".into(), desc: "d".into(), mc: "1.20.1".into(), loader: None, color: Some([1, 2, 3]) });
    run_frames(app, ctx, 2);
    app.admin.edit = None;

    app.set.java_list = Some(vec![("/usr/bin/java".into(), 21, false)]);
    for t in [set_page::Tab::Appearance, set_page::Tab::Accounts, set_page::Tab::Java, set_page::Tab::Discord, set_page::Tab::Updates, set_page::Tab::Advanced, set_page::Tab::Log] {
        app.set.tab = t;
        app.go(Section::Settings);
        run_frames(app, ctx, 2);
    }
    // dialogs and overlays
    app.ask("Ban Player123?", "Are you sure you want to ban Player123?", "Confirm", true, Some("reason"), |_, _| {});
    run_frames(app, ctx, 2);
    app.confirm = None;
    app.report = Some(("user".into(), "Alex".into(), "Alex".into()));
    run_frames(app, ctx, 2);
    app.report = None;
    app.inst.rename = Some(("Test World".into(), "Renamed".into()));
    app.inst.icon_for = Some("Test World".into());
    run_frames(app, ctx, 2);
    app.inst.rename = None;
    app.inst.icon_for = None;
    // game running: red Kill buttons (nav, Home), then the kill confirmation
    let inst = app.instances.first().map(|i| i.name.clone());
    app.playing = inst.clone();
    app.kill_game = Some(Default::default());
    app.settings.selected_instance = inst;
    app.go(Section::Home);
    run_frames(app, ctx, 2);
    instances::confirm_kill(app);
    run_frames(app, ctx, 2);
    app.confirm = None;
    app.playing = None;
    app.kill_game = None;
    // Microsoft sign-in waiting: Cancel and the sign-in link
    app.set.ms_busy = true;
    *stclient::auth::LOGIN_URL.lock().unwrap() = Some("https://login.live.com/".into());
    app.set.tab = set_page::Tab::Accounts;
    app.go(Section::Settings);
    run_frames(app, ctx, 2);
    set_page::cancel_microsoft_login(app);
    assert!(!app.set.ms_busy, "Cancel lets the user press Sign in again");
    for k in [ToastKind::Info, ToastKind::Success, ToastKind::Error] { app.toast(k, "A notification ".repeat(8)); }
    // live log (Ctrl+E) with every level and a filter
    app.log_at(Level::Warn, "background request failed: timeout");
    app.handle(Msg::ErrDetail("People: something failed".into(), "People: HTTP 400: column reference \"target\" is ambiguous".into()));
    assert!(app.log.iter().any(|l| l.level == Level::Error && l.text.contains("ambiguous")), "errors keep the full detail");
    app.live_log.open = true;
    run_frames(app, ctx, 2);
    app.live_log.min_level = 2;
    app.live_log.search = "people".into();
    run_frames(app, ctx, 2);
    app.live_log = Default::default();
    // game log (Home → Logs) and the crash screen with a missing dependency
    let out: stclient::launch::SharedOutput = Default::default();
    for l in ["[12:00:00] [Render thread/INFO]: Connecting to mc.example.net, 25565", "[12:00:01] [main/WARN]: careful", "[12:00:02] [main/ERROR]: boom", "\tat x.y"] {
        out.lock().unwrap().push(l.into());
    }
    assert_eq!(out.lock().unwrap().server.as_deref(), Some("mc.example.net"));
    app.game.output = Some(out);
    app.game.output_inst = "Test World".into();
    app.home.tab = pages::home::Tab::Logs;
    app.go(Section::Home);
    run_frames(app, ctx, 2);
    app.home.tab = pages::home::Tab::Overview;
    run_frames(app, ctx, 2);
    let info = stclient::crash::analyze(&[" - Mod 'Iris' (iris) 1.6 requires any version of mod 'Sodium' (sodium), which is missing!".to_string()], None, Some(1));
    assert_eq!(info.missing.len(), 1);
    app.game.crash = Some(pages::game::Crash { inst: "Test World".into(), deps: info.missing.iter().cloned().map(|dep| pages::game::DepRow { dep, project: Some(Some(project(2))), needed_by_icon: None, installing: false, installed: false }).collect(), info, report: None, report_text: Some("Description: test".into()) });
    run_frames(app, ctx, 2);
    app.game.crash = None;
    // likes: sign-in popup when not signed in
    app.likes.login_popup = true;
    let me = app.me.take();
    run_frames(app, ctx, 2);
    app.me = me;
    app.likes.login_popup = false;
    let _task = stclient::progress::start("Downloading Minecraft", 100);
    run_frames(app, ctx, 3);
}

#[test]
fn renders_every_view_in_every_layout() {
    let paths = data_dir("views");
    let mut st = Settings::default();
    st.setup_done = true;
    st.terms_accepted = crate::pages::terms::TERMS_VERSION.into();
    st.save(&paths).unwrap();
    stclient::instance::Instance::create(&paths, "Test World", "1.20.1", 2048).unwrap();
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, paths.clone());
    app.set_me(Some(staff_me()));
    fill_samples(&mut app);
    for (nav, theme_mode) in [(NavPos::Left, theme::ThemeMode::Dark), (NavPos::Top, theme::ThemeMode::Light), (NavPos::Right, theme::ThemeMode::System), (NavPos::Bottom, theme::ThemeMode::Dark)] {
        app.settings.nav = nav;
        app.settings.theme = theme_mode;
        theme::apply(&ctx, &app.settings);
        every_view(&mut app, &ctx);
        // background requests from the frames above may answer at any time; drain whatever arrived
        while let Ok(m) = app.rx.try_recv() { if !matches!(m, Msg::Apply(_)) { app.handle(m); } }
        fill_samples(&mut app);
    }
    let _ = std::fs::remove_dir_all(&paths.root);
}

#[test]
fn only_bananalordcool_is_owner() {
    let paths = data_dir("owner");
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, paths.clone());
    app.set_me(Some(staff_me()));
    assert!(app.is_owner() && app.is_admin());
    let mut other = staff_me();
    other["username"] = json!("SomeoneElse");
    app.set_me(Some(other));
    assert!(!app.is_owner(), "an owner role on any other account is not Owner");
    assert!(app.is_admin(), "admin permissions are unaffected");
    app.set_me(None);
    assert!(!app.is_owner() && !app.is_staff(), "no STClient sign-in: no staff tools (no local-account preview)");
    let _ = std::fs::remove_dir_all(&paths.root);
}

#[test]
fn wizard_steps_render() {
    let paths = data_dir("wizard");
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, paths.clone());
    assert!(crate::pages::terms::needed(&app), "a fresh install first asks to accept the Terms and Privacy Policy");
    run_frames(&mut app, &ctx, 3);
    assert!(crate::pages::terms::needed(&app), "nothing is accepted without ticking both boxes");
    app.settings.terms_accepted = crate::pages::terms::TERMS_VERSION.into();
    app.save_settings();
    assert!(!crate::pages::terms::needed(&App::build(&ctx, paths.clone())), "acceptance is remembered");
    assert!(app.wizard.is_some(), "after the terms, a fresh install starts with the setup wizard");
    for step in [wizard::Step::Account, wizard::Step::Minecraft, wizard::Step::Instance, wizard::Step::Done] {
        app.wizard.as_mut().unwrap().step = step;
        run_frames(&mut app, &ctx, 3);
    }
    app.set.register = true;
    app.wizard.as_mut().unwrap().step = wizard::Step::Account;
    run_frames(&mut app, &ctx, 2);
    let _ = std::fs::remove_dir_all(&paths.root);
}

#[test]
fn existing_install_skips_wizard() {
    let paths = data_dir("upgrade");
    std::fs::write(paths.root.join("gui.json"), br#"{"accent":[10,20,30],"dark":true}"#).unwrap();
    stclient::instance::Instance::create(&paths, "Old", "1.20.1", 2048).unwrap();
    let ctx = egui::Context::default();
    let app = App::build(&ctx, paths.clone());
    assert!(app.wizard.is_none());
    assert_eq!(app.settings.primary, [10, 20, 30], "old accent colour is kept as the primary colour");
    let _ = std::fs::remove_dir_all(&paths.root);
}

#[test]
fn time_helpers() {
    assert_eq!(iso_to_epoch("1970-01-01T00:00:00+00:00"), Some(0));
    assert_eq!(iso_to_epoch("2000-03-01T00:00:00Z"), Some(951_868_800));
    let now = chrono_now_iso();
    let back = iso_to_epoch(&now).unwrap();
    assert!(now_secs().abs_diff(back) <= 1);
    let (label, online, _) = presence(&json!({"status": "online", "last_seen": now}));
    assert!(online && label == "Online");
    let (_, online, _) = presence(&json!({"status": "online", "last_seen": "2001-01-01T00:00:00+00:00"}));
    assert!(!online, "a stale heartbeat counts as offline");
}

#[test]
fn icons_and_banners_are_well_formed() {
    for def in art::ICONS { let img = art::icon_image(def); assert_eq!(img.size, [8, 8]); }
    for (v, l) in [("1.20.1", None), ("1.21", Some("fabric")), ("1.8.9", Some("forge")), ("26.1", Some("neoforge")), ("1.19", Some("quilt"))] {
        let a = art::banner_image(v, l);
        let b = art::banner_image(v, l);
        assert_eq!(a.size, [96, 36]);
        assert!(a.pixels == b.pixels, "banners are deterministic for the same version/loader");
    }
    assert_ne!(art::banner_image("1.20.1", None).pixels, art::banner_image("1.21", None).pixels);
}
