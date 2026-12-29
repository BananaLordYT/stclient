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

/// Simulated clock for test frames: always moves forward. One per test: a clock shared by tests that run
/// at the same time would jump between press and release, and a click would count as a long press.
fn tick() -> f64 {
    thread_local!(static T: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });
    T.with(|t| { t.set(t.get() + 1); 10.0 + t.get() as f64 * 0.05 })
}

thread_local! {
    /// Window size used by `run_frames` (tests can change it).
    static SCREEN: std::cell::Cell<egui::Vec2> = std::cell::Cell::new(egui::vec2(1180.0, 760.0));
    /// When set, every frame's text is checked for overlaps and problems are collected here.
    static OVERLAPS: std::cell::RefCell<Option<std::collections::BTreeSet<String>>> = std::cell::RefCell::new(None);
    /// Where the frames come from, for the overlap report.
    static WHERE: std::cell::RefCell<String> = std::cell::RefCell::new(String::new());
}

fn run_frames(app: &mut App, ctx: &egui::Context, n: usize) {
    for i in 0..n {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN.with(|s| s.get()))),
            time: Some(tick()),
            ..Default::default()
        };
        let check = i + 1 == n && OVERLAPS.with(|o| o.borrow().is_some());
        let _ = ctx.run(input, |ctx| { app.frame(ctx); if check { collect_overlaps(ctx); } });
    }
}

/// Visible text pieces per layer: (visible rect, text).
fn text_rects(ctx: &egui::Context) -> Vec<Vec<(egui::Rect, String)>> {
    fn walk(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<(egui::Rect, String)>) {
        match shape {
            egui::Shape::Text(t) => {
                // each laid-out row separately: a wrapped paragraph's bounding box is not where its letters are
                for row in &t.galley.rows {
                    let r = row.rect.translate(t.pos.to_vec2()).intersect(clip);
                    let text: String = row.glyphs.iter().map(|g| g.chr).collect();
                    let text = text.trim().to_string();
                    if r.width() > 2.0 && r.height() > 2.0 && !text.is_empty() && !t.galley.is_empty() { out.push((r, text)); }
                }
            }
            egui::Shape::Vec(v) => for s in v { walk(s, clip, out); },
            _ => {}
        }
    }
    let layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
    ctx.graphics(|g| layers.iter().filter_map(|l| g.get(*l)).map(|list| {
        let mut out = vec![];
        for cs in list.all_entries() { walk(&cs.shape, cs.clip_rect, &mut out); }
        out
    }).collect())
}

/// Text whose row is cut by the right edge of its visible area: content pushed out of view.
fn cut_off_text(ctx: &egui::Context) -> Vec<String> {
    fn walk(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => for row in &t.galley.rows {
                let r = row.rect.translate(t.pos.to_vec2());
                let text: String = row.glyphs.iter().map(|g| g.chr).collect();
                let text = text.trim().to_string();
                // visible at its start but running out of the clip on the right
                if !text.is_empty() && r.min.x < clip.max.x - 4.0 && r.max.x > clip.max.x + 3.0 && r.max.y > clip.min.y && r.min.y < clip.max.y {
                    out.push(format!("'{}' cut off at x={:.0} (text ends at {:.0})", text.chars().take(40).collect::<String>(), clip.max.x, r.max.x));
                }
            },
            // cards and buttons pushed out past the right edge of their area
            egui::Shape::Rect(r) if r.rect.min.x < clip.max.x - 4.0 && r.rect.max.x > clip.max.x + 3.0 && r.rect.width() < 2000.0
                && r.rect.max.y > clip.min.y && r.rect.min.y < clip.max.y && r.fill.a() > 0 => {
                out.push(format!("a box is cut off at x={:.0} (box {:.0},{:.0}-{:.0},{:.0})", clip.max.x, r.rect.min.x, r.rect.min.y, r.rect.max.x, r.rect.max.y));
            }
            egui::Shape::Circle(c) if c.center.x - c.radius < clip.max.x - 4.0 && c.center.x + c.radius > clip.max.x + 3.0
                && c.center.y > clip.min.y && c.center.y < clip.max.y => {
                out.push(format!("a picture is cut off at x={:.0} (circle at {:.0},{:.0})", clip.max.x, c.center.x, c.center.y));
            }
            egui::Shape::Vec(v) => for s in v { walk(s, clip, out); },
            _ => {}
        }
    }
    let layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
    ctx.graphics(|g| {
        let mut out = vec![];
        for l in &layers { if let Some(list) = g.get(*l) { for cs in list.all_entries() { walk(&cs.shape, cs.clip_rect, &mut out); } } }
        out
    })
}

fn collect_overlaps(ctx: &egui::Context) {
    let place = WHERE.with(|w| w.borrow().clone());
    let mut found: Vec<String> = cut_off_text(ctx).into_iter().map(|c| format!("{place}: {c}")).collect();
    let screen = ctx.screen_rect();
    for layer in text_rects(ctx) {
        for (r, t) in &layer {
            if r.max.x > screen.max.x + 1.0 || r.max.y > screen.max.y + 1.0 {
                found.push(format!("{place}: '{}' runs past the window edge [{:.0},{:.0}-{:.0},{:.0}]", t.chars().take(40).collect::<String>(), r.min.x, r.min.y, r.max.x, r.max.y));
            }
        }
        for (i, (a, ta)) in layer.iter().enumerate() {
            for (b, tb) in &layer[i + 1..] {
                let x = a.intersect(*b);
                if x.width() <= 1.0 || x.height() <= 1.0 { continue; }
                // the same text painted twice at the same spot (shadows, selection) is not an overlap
                if ta == tb && (a.min - b.min).length() < 1.5 { continue; }
                let small = a.area().min(b.area());
                if x.area() > small * 0.15 { found.push(format!("{place}: '{}' overlaps '{}' at {:.0},{:.0} [{:.0},{:.0}-{:.0},{:.0} vs {:.0},{:.0}-{:.0},{:.0}]", ta.chars().take(40).collect::<String>(), tb.chars().take(40).collect::<String>(), x.min.x, x.min.y,
                    a.min.x, a.min.y, a.max.x, a.max.y, b.min.x, b.min.y, b.max.x, b.max.y)); }
            }
        }
    }
    OVERLAPS.with(|o| if let Some(set) = o.borrow_mut().as_mut() { set.extend(found); });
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
        categories: vec!["optimization".into(), "utility".into()], game_versions: vec!["1.20.1".into(), "1.21".into()], loaders: vec!["fabric".into()], also: vec![],
    }
}

/// An upload with everything long: title, several lines of description, many versions, every loader.
fn long_upload() -> Value {
    json!({"id": "00000000-0000-0000-0000-0000000000a2", "title": "A very long upload title ".repeat(3), "kind": "resourcepack", "version": "1.2.3-beta+mc1.21", "status": "published",
        "description": format!("First line\n{}the very last words", "a long description that does not fit ".repeat(12)), "downloads": 3,
        "mc_versions": stclient::detect::releases_or_builtin(&[]), "loaders": stclient::detect::LOADERS})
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
        // several friends, so the cards fill more than one row
        json!({"requester": me_id, "addressee": "f1", "status": "accepted", "req": friend("BananaLordCool", "online"), "addr": friend("Dana", "online")}),
        json!({"requester": me_id, "addressee": "f2", "status": "accepted", "req": friend("BananaLordCool", "online"), "addr": friend("Eve_With_A_Long_Name", "offline")}),
        json!({"requester": me_id, "addressee": "f3", "status": "accepted", "req": friend("BananaLordCool", "online"), "addr": friend("Frank", "away")}),
        json!({"requester": "f4", "addressee": me_id, "status": "accepted", "req": friend("Grace", "online"), "addr": friend("BananaLordCool", "online")}),
        json!({"requester": "f5", "addressee": me_id, "status": "accepted", "req": friend("Heidi", "offline"), "addr": friend("BananaLordCool", "online")}),
        json!({"requester": me_id, "addressee": "f6", "status": "accepted", "req": friend("BananaLordCool", "online"), "addr": friend("Ivan", "online")}),
    ]);
    app.social.convs = vec![
        json!({"conversation": {"id": "c1", "is_group": false, "members": [{"user": {"username": "BananaLordCool"}}, {"user": {"username": "Alex"}}]}}),
        json!({"conversation": {"id": "c2", "is_group": true, "name": "Builders of the Very Big Castle", "members": (["BananaLordCool", "Alex", "Dana", "Eve_With_A_Long_Name", "Frank", "Grace", "Heidi", "Ivan", "Judy", "Mallory", "Niaj", "Olivia", "Peggy", "Rupert", "Sybil", "Trent", "Victor", "Walter", "Xena", "Yuri"]
            .iter().map(|n| json!({"user": {"id": format!("id-{n}"), "username": n}})).collect::<Vec<_>>())}}),
    ];
    app.social.open_conv = Some("c1".into());
    app.social.last_msgs = Some(std::time::Instant::now());
    app.social.msgs = vec![
        json!({"id": "m1", "body": "hello there", "created_at": "2026-12-01T10:00:00+00:00", "sender": {"id": "id-Alex", "username": "Alex"}}),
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
    app.content.uploads = Some(vec![json!({"id": "u1", "title": "Upload", "kind": "mod", "version": "1.0", "description": "d", "downloads": 3, "mc_versions": ["1.20.1"]}), long_upload()]);
    app.content.mine = Some(Ok(vec![long_upload(), json!({"id": "u3", "title": "Gone", "kind": "shader", "version": "v2", "description": "", "status": "removed", "downloads": 0, "mc_versions": [], "loaders": []})]));
    app.content.can_apply = Some(true);

    app.counts = Counts { unread_messages: 3, pending_requests: 1, unread_notifications: 120 };
    app.update.staged = Some(updater::Staged { version: "9.9.9".into(), file: "/nonexistent".into(), sha256: String::new() });
    app.online = Some(true);
    app.versions = vec!["1.21".into(), "1.20.1".into()];
    app.latest = ("1.21".into(), "26w01a".into());
}

fn at(s: impl Into<String>) { WHERE.with(|w| *w.borrow_mut() = s.into()); }

fn every_view(app: &mut App, ctx: &egui::Context) {
    use Section::*;
    for sec in [Home, Instances, Content, Library, Social, Admin, Settings] {
        app.go(sec);
        at(format!("{sec:?}"));
        run_frames(app, ctx, 3);
    }
    for v in [instances::View::List, instances::View::Details("Test World".into()), instances::View::Create, instances::View::Import] {
        app.inst.view = v;
        app.go(Section::Instances);
        for t in [instances::DetailTab::Overview, instances::DetailTab::Mods, instances::DetailTab::ResourcePacks, instances::DetailTab::Shaders, instances::DetailTab::Worlds, instances::DetailTab::Backups, instances::DetailTab::Settings] {
            app.inst.tab = t;
            at(format!("Instances {:?} {t:?}", app.inst.view));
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
        at(format!("Content {t:?}"));
        app.go(Section::Content);
        run_frames(app, ctx, 2);
    }
    // my uploads, then the dialog for a new file and for editing one
    app.content.mine_open = true;
    app.content.mine_dirty = false;
    at("Content my uploads");
    run_frames(app, ctx, 2);
    at("Content upload dialog");
    app.content.form = Some(content::Form::default());
    run_frames(app, ctx, 3);
    let u = long_upload();
    app.content.form = Some(content::Form { file: Some("/x/some-mod-with-a-rather-long-file-name-that-goes-on-and-on-1.20.1.jar".into()), kind: "mod".into(), title: s(&u, "title").chars().take(50).collect(), desc: s(&u, "description"),
        version: "1".into(), targets: content::Targets::of(&u), notes: vec!["A note about this file that is long enough to need a second line in the dialog.".into(); 2], ..Default::default() });
    run_frames(app, ctx, 3);
    app.content.form.as_mut().unwrap().id = Some(s(&u, "id"));
    run_frames(app, ctx, 3);
    app.content.form = None;
    app.content.mine_open = false;
    for t in [library::Tab::Default, library::Tab::Community, library::Tab::Manage] {
        app.lib.tab = t;
        app.lib.loaded = true;
        at(format!("Library {t:?}"));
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
        at(format!("Social {t:?}"));
        app.go(Section::Social);
        run_frames(app, ctx, 2);
    }
    // a group chat with many members
    app.social.tab = social::Tab::Chats;
    app.social.open_conv = Some("c2".into());
    at("Social group chat");
    run_frames(app, ctx, 2);
    app.social.open_conv = Some("c1".into());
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
        at(format!("Admin {t:?}"));
        app.go(Section::Admin);
        run_frames(app, ctx, 2);
    }
    // People: the list of everyone (no person open), with and without a search
    let saved = app.admin.person.take();
    app.admin.everyone = Some((0..40).map(|i| json!({"id": format!("00000000-0000-0000-0000-{i:012}"), "username": format!("Player_With_A_Long_Name_{i:02}"),
        "is_creator": i % 3 == 0, "status": if i % 2 == 0 { "online" } else { "offline" }, "created_at": "2026-11-01T00:00:00+00:00"})).collect());
    app.admin.tab = admin::Tab::People;
    for q in ["", "name_1"] {
        app.admin.query = q.into();
        at(format!("Admin People list (search {q:?})"));
        run_frames(app, ctx, 2);
    }
    app.admin.query.clear();
    app.admin.person = saved;
    app.admin.edit = Some(admin::Edit { kind: "library".into(), id: "x".into(), name: "n".into(), desc: "d".into(), mc: "1.20.1".into(), loader: None, color: Some([1, 2, 3]), targets: Default::default() });
    run_frames(app, ctx, 2);
    let e = app.admin.edit.as_mut().unwrap();
    e.kind = "upload".into();
    e.targets = content::Targets::of(&long_upload());
    run_frames(app, ctx, 3);
    app.admin.edit = None;

    app.set.java_list = Some(vec![("/usr/bin/java".into(), 21, false)]);
    for t in [set_page::Tab::Appearance, set_page::Tab::Accounts, set_page::Tab::Java, set_page::Tab::SharedStorage, set_page::Tab::Discord, set_page::Tab::Updates, set_page::Tab::Advanced, set_page::Tab::Log] {
        app.set.tab = t;
        at(format!("Settings {t:?}"));
        app.go(Section::Settings);
        run_frames(app, ctx, 2);
    }
    at("dialogs and overlays");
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
    at("Home while playing");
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
    at("Settings Accounts while signing in");
    app.go(Section::Settings);
    run_frames(app, ctx, 6);
    set_page::cancel_microsoft_login(app);
    assert!(!app.set.ms_busy, "Cancel lets the user press Sign in again");
    for k in [ToastKind::Info, ToastKind::Success, ToastKind::Error] { app.toast(k, "A notification ".repeat(8)); }
    // live log (Ctrl+E) with every level and a filter
    app.log_at(Level::Warn, "background request failed: timeout");
    app.handle(Msg::ErrDetail("People: something failed".into(), "People: HTTP 400: column reference \"target\" is ambiguous".into()));
    assert!(app.log.iter().any(|l| l.level == Level::Error && l.text.contains("ambiguous")), "errors keep the full detail");
    at("live log");
    app.live_log.open = true;
    run_frames(app, ctx, 2);
    app.live_log.min_level = 2;
    app.live_log.search = "people".into();
    run_frames(app, ctx, 2);
    app.live_log = Default::default();
    // game log (Home → Logs) and the crash screen with a missing dependency
    at("game log and crash screen");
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
    at("Home overview after a game");
    app.home.tab = pages::home::Tab::Overview;
    run_frames(app, ctx, 2);
    at("crash screen");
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

/// Clicks a widget marked with `widgets::test_hook` like a user would (move, press, release) and
/// returns whether that widget, and not something drawn over it, received the click.
fn click_hooked(app: &mut App, ctx: &egui::Context, key: &str) -> bool { press_hooked(app, ctx, key, egui::PointerButton::Primary) }

fn press_hooked(app: &mut App, ctx: &egui::Context, key: &str, button: egui::PointerButton) -> bool {
    run_frames(app, ctx, 3);
    let Some((rect, id)) = ctx.data(|d| d.get_temp::<(egui::Rect, egui::Id)>(egui::Id::new(("test-hook", key)))) else { panic!("{key} was not drawn") };
    let at = rect.center();
    let screen = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1180.0, 760.0)));
    let frames = [
        vec![egui::Event::PointerMoved(at)],
        vec![egui::Event::PointerButton { pos: at, button, pressed: true, modifiers: Default::default() }],
        vec![egui::Event::PointerButton { pos: at, button, pressed: false, modifiers: Default::default() }],
    ];
    let mut got = false;
    for events in frames {
        let input = egui::RawInput { screen_rect: screen, time: Some(tick()), events, ..Default::default() };
        let _ = ctx.run(input, |ctx| app.frame(ctx));
        if ctx.viewport(|v| v.interact_widgets.clicked) == Some(id) || (button != egui::PointerButton::Primary && ctx.input(|i| i.pointer.secondary_released())) { got = true; }
    }
    if !got { eprintln!("{key}: rect {rect:?}, clicked {:?}", ctx.viewport(|v| v.interact_widgets.clicked)); }
    got
}

#[test]
fn jump_back_in_join_works_on_home() {
    let paths = data_dir("join");
    let mut st = Settings::default();
    st.setup_done = true;
    st.terms_accepted = crate::pages::terms::TERMS_VERSION.into();
    st.selected_instance = Some("Test World".into());
    st.save(&paths).unwrap();
    let inst = stclient::instance::Instance::create(&paths, "Test World", "1.20.1", 2048).unwrap();
    stclient::recent::record_run(&paths, &inst, &[("mc.example.net".into(), crate::now_secs())], std::time::SystemTime::now()).unwrap();
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, paths.clone());
    app.go(Section::Home);
    assert!(click_hooked(&mut app, &ctx, "join"), "Join on the Home page is covered by something else");
    assert!(app.playing.is_some(), "Join on the Home page did not start the game");
    let _ = std::fs::remove_dir_all(&paths.root);
}

#[test]
fn friend_request_buttons_can_be_clicked() {
    for key in ["friend-accept", "friend-decline", "friend-cancel"] {
        let paths = data_dir(key);
        let mut st = Settings::default();
        st.setup_done = true;
        st.terms_accepted = crate::pages::terms::TERMS_VERSION.into();
        st.save(&paths).unwrap();
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, paths.clone());
        app.set_me(Some(staff_me()));
        fill_samples(&mut app);
        app.go(Section::Social);
        app.social.tab = social::Tab::Friends;
        app.social.dirty = false; // sample data only: no reload from the server mid-test
        if key == "friend-cancel" {
            // only the sent request, so it is on screen without scrolling
            app.social.friends = app.social.friends.take().map(|v| v.into_iter().filter(|f| f["status"] == "pending" && f["addr"]["username"] == "Carol").collect());
        }
        assert!(click_hooked(&mut app, &ctx, key), "{key} is covered by something else");
        let _ = std::fs::remove_dir_all(&paths.root);
    }
}

#[test]
fn copy_to_new_version_wizard_renders_every_step() {
    use crate::pages::migrate::{self, Step};
    use stclient::migrate::{Candidate, Entry, Ident, Plan, Report, Status, Target, TargetVersion};
    let paths = data_dir("migrate");
    let mut st = Settings::default();
    st.setup_done = true;
    st.terms_accepted = crate::pages::terms::TERMS_VERSION.into();
    st.save(&paths).unwrap();
    stclient::instance::Instance::create(&paths, "Test World", "1.20.1", 2048).unwrap();
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, paths.clone());
    app.versions = vec!["1.21".into(), "1.20.1".into()];
    app.go(Section::Instances);
    migrate::open(&mut app, "Test World");
    assert!(app.inst.view == instances::View::Migrate("Test World".into()));
    assert_eq!(app.mig.name, format!("Test World {}", app.mig.mc), "suggested name follows the version");
    run_frames(&mut app, &ctx, 2);

    let v = |n: &str, kind: &str| TargetVersion { version_id: n.into(), version_number: n.into(), version_type: kind.into(), filename: format!("m-{n}.jar"),
        url: "https://cdn.modrinth.com/x".into(), sha1: Some("a".into()), sha512: None, size: 123_456, requires: vec![], incompatible: vec![] };
    let cand = |t: &str| Candidate { project_id: t.into(), slug: t.into(), title: t.into(), downloads: 10 };
    let mk = |name: &str, status: Status, ident: Ident, versions: Vec<TargetVersion>, include: bool| {
        let mut e: Entry = serde_json::from_value(serde_json::json!({
            "file": format!("{name}.jar"), "disabled": false, "name": name, "orig_version": "1.0", "sha1": "x", "ident": "Unknown",
            "project": null, "candidates": [], "orig_version_id": null, "versions": [], "chosen": null, "status": "Unavailable",
            "include": false, "user_set": false, "note": "a note", "required_by": []})).unwrap();
        e.ident = ident; e.status = status; e.include = include;
        e.project = Some(cand(name)); e.candidates = if ident == Ident::Guess { vec![cand(name), cand("Other")] } else { vec![] };
        e.chosen = if versions.is_empty() { None } else { Some(0) }; e.versions = versions;
        e
    };
    let plan = Plan { source: "Test World".into(), source_mc: "1.20.1".into(), source_loader: Some("fabric".into()),
        target: Target { name: "Test World 1.21".into(), mc: "1.21".into(), loader: Some("fabric".into()) }, warnings: vec!["a warning".into()],
        entries: vec![
            mk("Sodium", Status::UpdateRequired, Ident::Hash, vec![v("0.6", "release"), v("0.6.1", "beta")], true),
            mk("Lithium", Status::Compatible, Ident::Hash, vec![v("0.11", "release")], true),
            mk("Mystery", Status::Manual, Ident::Guess, vec![], false),
            mk("Fabric API", Status::Dependency, Ident::Dependency, vec![v("0.100", "release")], true),
            mk("Old Thing", Status::Unavailable, Ident::Hash, vec![], false),
            mk("Twice", Status::Conflict, Ident::Hash, vec![v("1", "release")], false),
        ] };
    for (theme_mode, filter) in [(theme::ThemeMode::Dark, None), (theme::ThemeMode::Light, Some(Status::Manual))] {
        app.settings.theme = theme_mode;
        theme::apply(&ctx, &app.settings);
        app.mig.plan = Some(plan.clone());
        app.mig.filter = filter;
        for step in [Step::Target, Step::Analyzing, Step::Review, Step::Installing, Step::Failed("network down".into())] {
            app.mig.step = step;
            run_frames(&mut app, &ctx, 2);
        }
        app.mig.report = Some(Report { source: "Test World".into(), name: "Test World 1.21".into(), mc: "1.21".into(), loader: Some("fabric".into()),
            migrated: 2, dependencies: 1, unavailable: 1, skipped: 1, failed: 0, ..Default::default() });
        app.mig.step = Step::Done;
        app.mig.show_report = true;
        run_frames(&mut app, &ctx, 2);
    }
    let _ = std::fs::remove_dir_all(&paths.root);
}

#[test]
fn shared_storage_tab_asks_before_sharing() {
    use stclient::shared::{self, Config};
    let paths = data_dir("storage");
    let mut st = Settings::default();
    st.setup_done = true;
    st.terms_accepted = crate::pages::terms::TERMS_VERSION.into();
    st.save(&paths).unwrap();
    for n in ["Old", "New"] { stclient::instance::Instance::create(&paths, n, if n == "Old" { "1.20.1" } else { "1.21" }, 2048).unwrap(); }
    std::fs::create_dir_all(paths.root.join("instances/Old/game/saves/W")).unwrap();
    std::fs::write(paths.root.join("instances/Old/game/saves/W/level.dat"), "w").unwrap();
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, paths.clone());
    app.go(Section::Settings);
    app.set.tab = set_page::Tab::SharedStorage;
    // the tab loads its status in the background
    for _ in 0..50 {
        run_frames(&mut app, &ctx, 1);
        while let Ok(m) = app.rx.try_recv() { app.handle(m); }
        if app.set.storage.stats.is_some() { break; }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(app.set.storage.stats.is_some(), "status loaded");
    app.set.storage.expanded = Some("saves".into());
    run_frames(&mut app, &ctx, 2);
    // switching Worlds on asks first, and warns that the versions differ
    let mut new = app.set.storage.cfg.clone().unwrap();
    new.entries.iter_mut().find(|e| e.id == "saves").unwrap().enabled = true;
    crate::pages::storage::change_for_test(&mut app, new);
    let c = app.confirm.as_ref().expect("a confirmation is shown");
    assert!(c.body.contains("damage"), "version warning shown: {}", c.body);
    assert!(!paths.root.join("shared-storage.json").exists(), "nothing happens before confirming");
    // confirm: shared
    let run = app.confirm.take().unwrap().run.unwrap();
    run(&mut app, String::new());
    for _ in 0..100 {
        while let Ok(m) = app.rx.try_recv() { app.handle(m); }
        if !app.set.storage.working { break; }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let cfg = Config::load(&paths);
    assert!(cfg.get("saves").unwrap().enabled);
    assert!(shared::is_link(&paths.root.join("instances/New/game/saves")));
    assert!(paths.root.join("instances/New/game/saves/W/level.dat").exists(), "New sees Old's world");
    run_frames(&mut app, &ctx, 2);
    let _ = std::fs::remove_dir_all(&paths.root);
}

#[test]
fn chat_messages_show_sender_and_have_right_click_menus() {
    let paths = data_dir("chatmenu");
    let mut st = Settings::default();
    st.setup_done = true;
    st.terms_accepted = crate::pages::terms::TERMS_VERSION.into();
    st.save(&paths).unwrap();
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, paths.clone());
    app.set_me(Some(staff_me()));
    fill_samples(&mut app);
    for group in [false, true] {
        app.social.open_conv = Some(if group { "c2" } else { "c1" }.into());
        if group {
            app.social.msgs = vec![
                json!({"id": "g1", "body": "hey all", "created_at": "2026-12-01T10:00:00+00:00", "sender": {"id": "id-Alex", "username": "Alex"}}),
                json!({"id": "g2", "body": "same group", "created_at": "2026-12-01T10:01:00+00:00", "sender": {"id": "id-Alex", "username": "Alex"}}),
                json!({"id": "g3", "body": "hi", "created_at": "2026-12-01T10:02:00+00:00", "sender": {"id": "id-Carol", "username": "Carol"}}),
            ];
        }
        let first = if group { "g1" } else { "m1" };
        app.go(Section::Social);
        app.social.tab = social::Tab::Chats;
        app.social.dirty = false;
        app.social.last_msgs = Some(std::time::Instant::now());
        run_frames(&mut app, &ctx, 3);
        // the first message of a group shows the sender's picture; the next one from them does not
        let drawn = |ctx: &egui::Context, k: &str| ctx.data(|d| d.get_temp::<(egui::Rect, egui::Id)>(egui::Id::new(("test-hook", k)))).is_some();
        assert!(drawn(&ctx, &format!("avatar-{first}")), "sender picture shown (group: {group})");
        if group { assert!(!drawn(&ctx, "avatar-g2"), "grouped message has no second header"); assert!(drawn(&ctx, "avatar-g3")); }
        // right-click the message, then View profile
        assert!(press_hooked(&mut app, &ctx, &format!("msg-{first}"), egui::PointerButton::Secondary));
        assert!(click_hooked(&mut app, &ctx, "msg-menu-profile"), "View profile in the message menu (group: {group})");
        run_frames(&mut app, &ctx, 1);
        assert!(app.social.tab == social::Tab::Profile, "profile opened (group: {group})");
        // right-click the picture: the person menu
        app.social.tab = social::Tab::Chats;
        app.social.dirty = false;
        ctx.data_mut(|d| d.remove::<(egui::Rect, egui::Id)>(egui::Id::new(("test-hook", "sender-menu-copy"))));
        assert!(press_hooked(&mut app, &ctx, &format!("avatar-{first}"), egui::PointerButton::Secondary));
        run_frames(&mut app, &ctx, 1);
        assert!(drawn(&ctx, "sender-menu-copy"), "person menu opened from the picture (group: {group})");
        assert!(click_hooked(&mut app, &ctx, "sender-menu-copy"), "Copy username works (group: {group})");
    }
    let _ = std::fs::remove_dir_all(&paths.root);
}

/// Draws every page at the smallest, default and a large window size, in each navigation layout,
/// and fails if any two pieces of text are drawn on top of each other.
#[test]
fn no_text_is_drawn_over_other_text() { check_text("overlap", theme::FontChoice::Default); }

#[test]
fn no_text_is_drawn_over_other_text_in_the_minecraft_font() { check_text("overlap-mc", theme::FontChoice::Minecraft); }

fn check_text(tag: &str, font: theme::FontChoice) {
    let paths = data_dir(tag);
    let mut st = Settings::default();
    st.setup_done = true;
    st.terms_accepted = crate::pages::terms::TERMS_VERSION.into();
    st.save(&paths).unwrap();
    stclient::instance::Instance::create(&paths, "Test World", "1.20.1", 2048).unwrap();
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, paths.clone());
    app.set_me(Some(staff_me()));
    fill_samples(&mut app);
    app.settings.font = font;
    assert!(theme::apply_font(&ctx, &paths, &app.settings).is_none());
    OVERLAPS.with(|o| *o.borrow_mut() = Some(Default::default()));
    for size in [egui::vec2(860.0, 560.0), egui::vec2(1180.0, 760.0), egui::vec2(1700.0, 1000.0)] {
        SCREEN.with(|s| s.set(size));
        for nav in [NavPos::Left, NavPos::Top, NavPos::Right, NavPos::Bottom] {
            app.settings.nav = nav;
            theme::apply(&ctx, &app.settings);
            WHERE.with(|w| *w.borrow_mut() = String::new());
            every_view(&mut app, &ctx);
            while let Ok(m) = app.rx.try_recv() { if !matches!(m, Msg::Apply(_)) { app.handle(m); } }
            fill_samples(&mut app);
            let tag = format!("{:.0}x{:.0} {nav:?}", size.x, size.y);
            OVERLAPS.with(|o| {
                let mut o = o.borrow_mut();
                let set = o.as_mut().unwrap();
                let tagged: Vec<String> = set.iter().filter(|l| !l.starts_with('[')).map(|l| format!("[{tag}] {l}")).collect();
                set.retain(|l| l.starts_with('['));
                set.extend(tagged);
            });
        }
    }
    let found = OVERLAPS.with(|o| o.borrow_mut().take().unwrap());
    SCREEN.with(|s| s.set(egui::vec2(1180.0, 760.0)));
    let _ = std::fs::remove_dir_all(&paths.root);
    if !found.is_empty() {
        let list: Vec<String> = found.into_iter().collect();
        std::fs::write(std::env::temp_dir().join(format!("stclient-{tag}.txt")), list.join("\n")).ok();
        panic!("{} overlapping text spot(s):\n{}", list.len(), list.iter().take(80).cloned().collect::<Vec<_>>().join("\n"));
    }
}

#[test]
fn instance_click_opens_details_and_dots_open_the_menu() {
    let paths = data_dir("cardclick");
    let mut st = Settings::default();
    st.setup_done = true;
    st.terms_accepted = crate::pages::terms::TERMS_VERSION.into();
    st.save(&paths).unwrap();
    stclient::instance::Instance::create(&paths, "Test World", "1.20.1", 2048).unwrap();
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, paths.clone());
    app.set_me(Some(staff_me()));
    app.go(Section::Instances);
    let menu = |ctx: &egui::Context| ctx.memory(|m| m.any_popup_open());
    assert!(click_hooked(&mut app, &ctx, "card-dots"));
    assert!(menu(&ctx) && app.inst.view == instances::View::List, "the dots open the menu");
    click_hooked(&mut app, &ctx, "card");
    assert!(!menu(&ctx) && app.inst.view == instances::View::List, "a click beside the open menu only closes it");
    assert!(click_hooked(&mut app, &ctx, "card"));
    assert!(!menu(&ctx) && app.inst.view == instances::View::Details("Test World".into()), "a click opens the details");
    let _ = std::fs::remove_dir_all(&paths.root);
}

#[test]
fn update_window_asks_and_later_opens_the_launcher() {
    use crate::update_prompt::{pick, Offer, Prompt};
    let staged = |v: &str| updater::Staged { version: v.into(), file: "/nonexistent".into(), sha256: String::new() };
    let found = |v: &str| updater::Available { version: v.into(), notes: String::new(), asset: updater::Asset { os: "windows".into(), arch: "x86_64".into(), name: "x".into(), url: "https://127.0.0.1:1/x".into(), sha256: String::new(), size: 10 } };
    assert!(pick(None, None).is_none(), "up to date: no window");
    assert!(matches!(pick(Some(staged("9.0.0")), Some(found("9.0.0"))), Some(Offer::Ready(_))), "already downloaded: not again");
    assert!(matches!(pick(Some(staged("9.0.0")), Some(found("9.1.0"))), Some(Offer::Download(a)) if a.version == "9.1.0"), "the newest one");
    assert!(matches!(pick(Some(staged("9.0.0")), None), Some(Offer::Ready(_))), "offline, but downloaded before");

    let paths = data_dir("update-window");
    let rt = tokio::runtime::Runtime::new().unwrap();
    for font in [theme::FontChoice::Default, theme::FontChoice::Minecraft] {
        let mut st = Settings::default();
        st.font = font;
        st.save(&paths).unwrap();
        let ctx = egui::Context::default();
        let restart = Arc::new(std::sync::Mutex::new(None));
        let mut w = Prompt::new(&ctx, paths.clone(), stclient::http_client().unwrap(), rt.handle().clone(), pick(None, Some(found("9.1.0"))).unwrap(), restart.clone());
        let run = |w: &mut Prompt, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 190.0))), time: Some(tick()), events, ..Default::default() };
            let mut seen = (vec![], vec![]);
            let _ = ctx.run(input, |ctx| {
                w.frame(ctx);
                seen = (text_rects(ctx).into_iter().flatten().map(|(_, t)| t).collect::<Vec<String>>(), cut_off_text(ctx));
            });
            seen
        };
        let click = |w: &mut Prompt, key: &str| {
            for _ in 0..2 { run(w, vec![]); }
            let (rect, _) = ctx.data(|d| d.get_temp::<(egui::Rect, egui::Id)>(egui::Id::new(("test-hook", key)))).unwrap();
            let pos = rect.center();
            run(w, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] { run(w, vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]); }
        };
        run(&mut w, vec![]);
        let (shown, cut) = run(&mut w, vec![]);
        assert!(cut.is_empty(), "{cut:?}");
        for want in ["Update", "Later"] { assert!(shown.iter().any(|t| t == want), "{want} in {shown:?}"); }
        assert!(!w.closing);
        click(&mut w, "update-later");
        assert!(w.closing && restart.lock().unwrap().is_none(), "Later goes on to the launcher");
    }
    let _ = std::fs::remove_dir_all(&paths.root);
}

#[test]
fn social_mod_is_off_while_signed_out() {


    let paths = data_dir("socialmod-off");
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, paths.clone());
    app.me_gen += 1; // ignore the startup profile check (no session here)
    assert!(app.settings.social_mod, "switched on by default");
    app.me = None;
    assert!(!app.social_mod_on(), "not signed in to STClient: the mod stays out of games");
    app.set_me(Some(staff_me()));
    assert!(app.social_mod_on(), "signed in: the saved choice applies");
    app.settings.social_mod = false;
    assert!(!app.social_mod_on());
}

/// An app on the Community uploads tab, signed in, with sample data and no reload from the server.
fn uploads_app(tag: &str) -> (App, egui::Context, Paths) {
    let paths = data_dir(tag);
    let mut st = Settings::default();
    st.setup_done = true;
    st.terms_accepted = crate::pages::terms::TERMS_VERSION.into();
    st.save(&paths).unwrap();
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, paths.clone());
    app.me_gen += 1;
    app.set_me(Some(staff_me()));
    fill_samples(&mut app);
    app.content.tab = content::Tab::Community;
    app.content.dirty = false;
    app.go(Section::Content);
    (app, ctx, paths)
}

/// Applies background results until `done` (at most five seconds).
fn wait_for(app: &mut App, done: impl Fn(&App) -> bool) {
    for _ in 0..250 {
        while let Ok(m) = app.rx.try_recv() { app.handle(m); }
        if done(app) { return; }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("the background work did not finish: {:?}", app.log.iter().rev().take(5).map(|l| l.text.clone()).collect::<Vec<_>>());
}

#[test]
fn picking_a_file_fills_in_the_upload_form() {
    use std::io::Write;
    let (mut app, _ctx, paths) = uploads_app("pickfile");
    let jar = |name: &str, meta: &str| {
        let f = paths.root.join(name);
        let mut z = zip::ZipWriter::new(std::fs::File::create(&f).unwrap());
        z.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(meta.as_bytes()).unwrap();
        z.finish().unwrap();
        f
    };
    let one = jar("one.jar", r#"{"id":"one","name":"Mod One","version":"1.1","description":"First","depends":{"minecraft":["1.20.1","1.21"]}}"#);
    let two = jar("two.jar", r#"{"id":"two","name":"Mod Two","version":"2.2","description":"Second","depends":{"minecraft":"1.21"}}"#);
    app.content.form = Some(content::Form::default());
    assert!(app.content.form.as_ref().unwrap().problem().is_some(), "no file yet");
    content::pick_file(&mut app, one);
    wait_for(&mut app, |a| !a.content.form.as_ref().unwrap().reading);
    let f = app.content.form.as_mut().unwrap();
    assert_eq!((f.kind.as_str(), f.title.as_str(), f.desc.as_str(), f.version.as_str()), ("mod", "Mod One", "First", "1.1"));
    assert_eq!((f.targets.mc.clone(), f.targets.loaders.clone()), (vec!["1.21".to_string(), "1.20.1".into()], vec!["fabric".to_string()]));
    assert_eq!(f.problem(), None, "ready to publish");
    // another file: new details, but what the creator typed stays
    f.title = "My own title".into();
    content::pick_file(&mut app, two);
    wait_for(&mut app, |a| !a.content.form.as_ref().unwrap().reading);
    let f = app.content.form.as_mut().unwrap();
    assert_eq!((f.title.as_str(), f.desc.as_str(), f.version.as_str()), ("My own title", "Second", "2.2"));
    assert_eq!(f.targets.mc, ["1.21"]);
    // the server only takes .jar files as mods
    f.kind = "shader".into();
    assert!(f.problem().unwrap().contains(".zip"));
    let _ = std::fs::remove_dir_all(&paths.root);
}

#[test]
fn my_uploads_can_be_edited_and_deleted() {
    let (mut app, ctx, paths) = uploads_app("myuploads");
    assert!(click_hooked(&mut app, &ctx, "my-uploads"));
    assert!(app.content.mine_open);
    app.content.mine_loading = true; // sample data only: no reload from the server mid-test
    app.content.mine.as_mut().unwrap().as_mut().unwrap().truncate(1);
    // Delete asks first
    assert!(click_hooked(&mut app, &ctx, "upload-delete"));
    assert!(app.confirm.take().expect("a confirmation is shown").danger);
    assert_eq!(app.content.mine.as_ref().unwrap().as_ref().unwrap().len(), 1, "nothing happens before confirming");
    // Edit opens with everything filled in
    assert!(click_hooked(&mut app, &ctx, "upload-edit"));
    let f = app.content.form.as_mut().expect("the edit dialog is open");
    assert_eq!((f.targets.loaders.len(), f.version.as_str()), (4, "1.2.3-beta+mc1.21"));
    f.title = "Shorter".into();
    // this account has no session here, so saving fails: the form comes back with the changes
    // (a client of its own, so that it does not wait for the requests made at start-up)
    app.community = Arc::new(Mutex::new(Community::new(&paths, app.http.clone())));
    assert!(click_hooked(&mut app, &ctx, "form-submit"));
    assert!(app.content.form.is_none());
    wait_for(&mut app, |a| a.content.form.is_some());
    assert_eq!(app.content.form.as_ref().unwrap().title, "Shorter");
    // signing out closes it all
    app.set_me(None);
    assert!(app.content.form.is_none() && app.content.mine.is_none() && !app.content.mine_open);
    let _ = std::fs::remove_dir_all(&paths.root);
}

#[test]
fn upload_descriptions_are_one_line_with_the_full_text_on_hover() {
    let (mut app, ctx, paths) = uploads_app("onelinedesc");
    app.content.uploads = Some(vec![long_upload()]);
    // one frame, and all the text it shows
    let frame = |app: &mut App, events: Vec<egui::Event>| {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1180.0, 760.0))), time: Some(tick()), events, ..Default::default() };
        let mut texts = vec![];
        let _ = ctx.run(input, |ctx| { app.frame(ctx); texts = text_rects(ctx).concat().into_iter().map(|(_, t)| t).collect::<Vec<String>>(); });
        texts
    };
    run_frames(&mut app, &ctx, 3);
    let shown = frame(&mut app, vec![]);
    let line = shown.iter().find(|t| t.starts_with("First line a long")).unwrap_or_else(|| panic!("the line break becomes a space: {shown:?}"));
    assert!(line.ends_with('…'), "{line}");
    assert!(!shown.iter().any(|t| t.contains("last words")));
    let (rect, _) = ctx.data(|d| d.get_temp::<(egui::Rect, egui::Id)>(egui::Id::new(("test-hook", "upload-description")))).unwrap();
    let mut hovered = frame(&mut app, vec![egui::Event::PointerMoved(rect.center())]);
    for _ in 0..40 { hovered = frame(&mut app, vec![]); }
    assert!(hovered.iter().any(|t| t.contains("last words")), "hovering shows the whole text");
    let _ = std::fs::remove_dir_all(&paths.root);
}
