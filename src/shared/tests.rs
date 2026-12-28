use super::*;

fn tmp(tag: &str) -> Paths {
    let root = std::env::temp_dir().join(format!("stclient-shared-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    Paths { root }
}

fn write(p: &Path, s: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, s).unwrap();
}

fn game(paths: &Paths, inst: &str) -> PathBuf { Instance::dir(paths, inst).join("game") }

fn inst(paths: &Paths, name: &str, mc: &str) {
    Instance::create(paths, name, mc, 2048).unwrap();
}

fn on(cfg: &mut Config, id: &str) { cfg.entries.iter_mut().find(|e| e.id == id).unwrap().enabled = true; }

#[test]
fn defaults_and_overrides() {
    let c = Config::defaults();
    assert_eq!(c.entries.len(), 10);
    assert!(c.effective("A", "assets") && c.effective("A", "libraries") && c.effective("A", "versions"), "STClient keeps these once already");
    assert!(!c.effective("A", "saves"), "everything else is opt-in");
    let mut c = c;
    c.set_override("A", "saves", Some(true));
    assert!(c.effective("A", "saves") && !c.effective("B", "saves"));
    on(&mut c, "mods");
    c.set_override("B", "mods", Some(false));
    assert!(c.effective("A", "mods") && !c.effective("B", "mods"));
    c.set_override("B", "mods", None);
    assert!(c.effective("B", "mods"));
    assert!(c.get("options-txt").is_some_and(|e| e.kind == Kind::File));
}

#[test]
fn paths_are_checked() {
    assert_eq!(normalize_rel("./config\\sub/").unwrap(), "config/sub");
    assert!(normalize_rel("../outside").is_err());
    assert!(normalize_rel("/etc").is_err());
    assert!(normalize_rel("").is_err());
    assert!(is_sensitive("launcher_accounts.json") && is_sensitive("config/auth/token.dat"));
    assert!(!is_sensitive("journeymap"));
}

#[test]
fn custom_entries() {
    let p = tmp("custom");
    inst(&p, "A", "1.20.1");
    write(&game(&p, "A").join("journeymap/data/map.dat"), "map");
    let mut cfg = Config::defaults();
    let e = add_custom(&p, &mut cfg, &game(&p, "A").join("journeymap"), Kind::Folder).unwrap();
    assert_eq!(e.rel, "journeymap");
    assert!(!e.enabled, "new entries start switched off");
    assert!(add_custom(&p, &mut cfg, &game(&p, "A").join("journeymap/data"), Kind::Folder).is_err(), "overlapping entries are refused");
    write(&game(&p, "A").join("accounts.json"), "{}");
    assert!(add_custom(&p, &mut cfg, &game(&p, "A").join("accounts.json"), Kind::File).is_err(), "account data is never shared");
    // a folder outside any instance seeds the shared copy and stays where it is
    let outside = p.root.join("elsewhere/waypoints");
    write(&outside.join("w.txt"), "w");
    let e2 = add_custom(&p, &mut cfg, &outside, Kind::Folder).unwrap();
    assert_eq!(e2.rel, "waypoints");
    assert!(dest(&p, &e2).join("w.txt").exists() && outside.join("w.txt").exists());
    let _ = std::fs::remove_dir_all(&p.root);
}

#[test]
fn sharing_moves_data_once_and_keeps_differences() {
    let p = tmp("share");
    inst(&p, "A", "1.20.1");
    inst(&p, "B", "1.20.1");
    write(&game(&p, "A").join("saves/One/level.dat"), "one");
    write(&game(&p, "A").join("saves/Same/level.dat"), "same");
    write(&game(&p, "B").join("saves/Two/level.dat"), "two");
    write(&game(&p, "B").join("saves/Same/level.dat"), "same");      // identical: dropped as a duplicate
    write(&game(&p, "B").join("saves/One/level.dat"), "different");  // differs: kept aside, not overwritten
    let mut cfg = Config::defaults();
    on(&mut cfg, "saves");
    let e = cfg.get("saves").unwrap().clone();
    let w = compat_warnings(&p, &e, &Instance::list(&p).unwrap());
    assert!(w.iter().any(|x| x.contains("differ")), "the differing file is announced: {w:?}");
    assert!(apply_all(&p, &cfg).iter().any(|x| x.contains("kept aside")));
    for i in ["A", "B"] { assert!(matches!(link_state(&p, i, &e), LinkState::Linked(_)), "{i} uses the shared worlds"); }
    let d = dest(&p, &e);
    assert_eq!(std::fs::read_to_string(d.join("One/level.dat")).unwrap(), "one");
    assert!(d.join("Two/level.dat").exists() && d.join("Same/level.dat").exists());
    assert_eq!(std::fs::read_to_string(game(&p, "B").join("saves/Two/level.dat")).unwrap(), "two", "visible through the link");
    assert_eq!(std::fs::read_to_string(conflicts_dir(&p, "B", &e).join("One/level.dat")).unwrap(), "different", "nothing lost");
    // one copy on disk
    let (stats, st) = status(&p, &cfg);
    let s = st.iter().find(|s| s.id == "saves").unwrap();
    assert_eq!(s.users.len(), 2);
    assert_eq!(s.conflicts, 1);
    assert_eq!(stats.saved, s.size, "two users of one copy save one copy");
    assert_eq!(stats.instances, 2);

    // switching off gives every instance its own copy and restores what was kept aside
    cfg.entries.iter_mut().find(|e| e.id == "saves").unwrap().enabled = false;
    assert!(apply_all(&p, &cfg).is_empty());
    assert!(!is_link(&game(&p, "A").join("saves")) && !is_link(&game(&p, "B").join("saves")));
    assert_eq!(std::fs::read_to_string(game(&p, "B").join("saves/One/level.dat")).unwrap(), "different", "B's own world is back");
    assert_eq!(std::fs::read_to_string(game(&p, "A").join("saves/One/level.dat")).unwrap(), "one");
    assert!(game(&p, "B").join("saves/Two/level.dat").exists() && game(&p, "A").join("saves/Two/level.dat").exists());
    assert!(!game(&p, "B").join(".stclient-shared-conflicts").exists());
    let _ = std::fs::remove_dir_all(&p.root);
}

#[test]
fn shares_single_files() {
    let p = tmp("file");
    inst(&p, "A", "1.20.1");
    inst(&p, "B", "1.20.1");
    write(&game(&p, "A").join("options.txt"), "fov:90");
    let mut cfg = Config::defaults();
    on(&mut cfg, "options-txt");
    assert!(apply_all(&p, &cfg).is_empty());
    let e = cfg.get("options-txt").unwrap().clone();
    assert_eq!(std::fs::read_to_string(game(&p, "B").join("options.txt")).unwrap(), "fov:90", "B sees A's options");
    std::fs::write(game(&p, "B").join("options.txt"), "fov:70").unwrap();
    if link_state(&p, "B", &e) == LinkState::Linked(Method::CopySync) {
        // Windows without symlink rights: the change travels when B's game closes and A's starts
        cfg.save(&p).unwrap();
        after_exit(&p, "B");
        before_launch(&p, "A");
    }
    assert_eq!(std::fs::read_to_string(game(&p, "A").join("options.txt")).unwrap(), "fov:70", "one file for both");
    assert!(matches!(link_state(&p, "A", &e), LinkState::Linked(_)));
    let _ = std::fs::remove_dir_all(&p.root);
}

#[test]
fn a_failed_share_is_rolled_back() {
    let p = tmp("rollback");
    inst(&p, "A", "1.20.1");
    inst(&p, "B", "1.20.1");
    write(&game(&p, "A").join("config/z.json"), "a");
    write(&game(&p, "B").join("config/a.json"), "b-only");   // moved first...
    write(&game(&p, "B").join("config/z.json"), "b");        // ...then this differs and must go aside,
    write(&game(&p, "B").join(".stclient-shared-conflicts"), "x"); // but that path is a file: the move fails
    let mut cfg = Config::defaults();
    on(&mut cfg, "config");
    let e = cfg.get("config").unwrap().clone();
    share(&p, "A", &e).unwrap();
    let err = share(&p, "B", &e).unwrap_err();
    assert!(format!("{err:#}").contains("undone"));
    assert!(!is_link(&game(&p, "B").join("config")), "no link left behind");
    assert_eq!(std::fs::read_to_string(game(&p, "B").join("config/a.json")).unwrap(), "b-only", "moved file came back");
    assert_eq!(std::fs::read_to_string(game(&p, "B").join("config/z.json")).unwrap(), "b");
    assert!(!dest(&p, &e).join("a.json").exists(), "the shared copy is as before");
    assert_eq!(std::fs::read_to_string(game(&p, "A").join("config/z.json")).unwrap(), "a", "A unaffected");
    let _ = std::fs::remove_dir_all(&p.root);
}

#[test]
fn deleting_an_instance_keeps_shared_data() {
    let p = tmp("delete");
    inst(&p, "A", "1.20.1");
    inst(&p, "B", "1.20.1");
    write(&game(&p, "A").join("screenshots/shot.png"), "png");
    let mut cfg = Config::defaults();
    on(&mut cfg, "screenshots");
    cfg.save(&p).unwrap();
    apply_all(&p, &cfg);
    let e = cfg.get("screenshots").unwrap().clone();
    Instance::delete(&p, "A").unwrap();
    assert!(dest(&p, &e).join("shot.png").exists(), "shared data survives");
    assert!(game(&p, "B").join("screenshots/shot.png").exists(), "B still sees it");
    let _ = std::fs::remove_dir_all(&p.root);
}

#[test]
fn new_instances_follow_the_configuration() {
    let p = tmp("new");
    let mut cfg = Config::defaults();
    on(&mut cfg, "resourcepacks");
    cfg.save(&p).unwrap();
    inst(&p, "Fresh", "1.21");
    assert!(is_link(&game(&p, "Fresh").join("resourcepacks")));
    Instance::duplicate(&p, "Fresh", "Copy").unwrap();
    assert!(is_link(&game(&p, "Copy").join("resourcepacks")), "a duplicate links too, rather than copying shared data");
    let _ = std::fs::remove_dir_all(&p.root);
}

#[test]
fn broken_links_are_found_and_repaired() {
    let p = tmp("broken");
    inst(&p, "A", "1.20.1");
    let mut cfg = Config::defaults();
    on(&mut cfg, "shaderpacks");
    apply_all(&p, &cfg);
    let e = cfg.get("shaderpacks").unwrap().clone();
    std::fs::remove_dir_all(dest(&p, &e)).unwrap();
    assert_eq!(link_state(&p, "A", &e), LinkState::Broken);
    let (_, st) = status(&p, &cfg);
    assert!(st.iter().find(|s| s.id == "shaderpacks").unwrap().broken.contains(&"A".to_string()));
    assert!(apply_instance(&p, &cfg, "A").is_empty());
    assert!(matches!(link_state(&p, "A", &e), LinkState::Linked(_)), "repaired");
    let _ = std::fs::remove_dir_all(&p.root);
}

#[test]
fn removing_a_custom_entry_gives_copies_back() {
    let p = tmp("remove");
    inst(&p, "A", "1.20.1");
    inst(&p, "B", "1.20.1");
    write(&game(&p, "A").join("schematics/house.nbt"), "house");
    let mut cfg = Config::defaults();
    let e = add_custom(&p, &mut cfg, &game(&p, "A").join("schematics"), Kind::Folder).unwrap();
    cfg.entries.iter_mut().find(|x| x.id == e.id).unwrap().enabled = true;
    apply_all(&p, &cfg);
    assert!(game(&p, "B").join("schematics/house.nbt").exists());
    assert!(remove_entry(&p, &mut cfg, &e.id).unwrap().is_none());
    for i in ["A", "B"] {
        assert!(!is_link(&game(&p, i).join("schematics")));
        assert_eq!(std::fs::read_to_string(game(&p, i).join("schematics/house.nbt")).unwrap(), "house");
    }
    assert!(!shared_root(&p).join(&e.id).exists());
    assert!(remove_entry(&p, &mut cfg, "saves").is_err(), "built-ins are switched off, not removed");
    let _ = std::fs::remove_dir_all(&p.root);
}

#[test]
fn warns_about_incompatible_sharing() {
    let p = tmp("compat");
    inst(&p, "Old", "1.20.1");
    inst(&p, "New", "1.21");
    let cfg = Config::defaults();
    let all = Instance::list(&p).unwrap();
    let mods = compat_warnings(&p, cfg.get("mods").unwrap(), &all);
    assert!(mods[0].contains("differ") && mods[0].contains("1.20.1") && mods[0].contains("1.21"));
    assert!(compat_warnings(&p, cfg.get("saves").unwrap(), &all)[0].contains("damage"));
    assert!(compat_warnings(&p, cfg.get("assets").unwrap(), &all).is_empty(), "native entries are always fine");
    let _ = std::fs::remove_dir_all(&p.root);
}
