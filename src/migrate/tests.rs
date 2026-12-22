use super::*;
use serde_json::json;
use std::io::Write;

// ------------------------------------------------------------------ helpers

fn tmp(tag: &str) -> Paths {
    let root = std::env::temp_dir().join(format!("stclient-migrate-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    Paths { root }
}

/// A mod jar with a fabric.mod.json, so it has its own SHA-1 and metadata.
fn jar(path: &Path, id: &str, name: &str, version: &str) -> Vec<u8> {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let f = std::fs::File::create(path).unwrap();
    let mut z = zip::ZipWriter::new(f);
    z.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(json!({"id": id, "name": name, "version": version}).to_string().as_bytes()).unwrap();
    z.finish().unwrap();
    std::fs::read(path).unwrap()
}

fn sha512(b: &[u8]) -> String { hex::encode(sha2::Sha512::digest(b)) }

/// A Modrinth version object.
fn ver(id: &str, project: &str, number: &str, kind: &str, date: &str, mc: &[&str], loaders: &[&str], file: &str, bytes: &[u8], deps: &[(&str, &str)]) -> Value {
    json!({
        "id": id, "project_id": project, "version_number": number, "version_type": kind, "date_published": date,
        "game_versions": mc, "loaders": loaders,
        "files": [{"primary": true, "filename": file, "url": format!("https://cdn.modrinth.com/data/{project}/versions/{id}/{file}"),
                   "size": bytes.len(), "hashes": {"sha1": sha1_hex(bytes), "sha512": sha512(bytes)}}],
        "dependencies": deps.iter().map(|(p, t)| json!({"project_id": p, "dependency_type": t})).collect::<Vec<_>>(),
    })
}

#[derive(Default)]
struct MockApi {
    by_hash: HashMap<String, Value>,
    search: HashMap<String, Vec<Value>>,
    versions: HashMap<String, Vec<Value>>,
    projects: HashMap<String, Value>,
    cf_search: HashMap<String, Vec<Value>>,
    cf_files: HashMap<String, Vec<Value>>,
    cf_projects: HashMap<String, Value>,
}

impl Api for MockApi {
    fn version_files<'a>(&'a self, sha1s: &'a [String]) -> BoxFuture<'a, Result<HashMap<String, Value>>> {
        Box::pin(async move { Ok(sha1s.iter().filter_map(|h| self.by_hash.get(h).map(|v| (h.clone(), v.clone()))).collect()) })
    }
    fn search<'a>(&'a self, query: &'a str) -> BoxFuture<'a, Result<Vec<Value>>> {
        Box::pin(async move { Ok(self.search.get(&query.to_lowercase()).cloned().unwrap_or_default()) })
    }
    fn project_versions<'a>(&'a self, id: &'a str, _mc: &'a str, _l: &'a [String]) -> BoxFuture<'a, Result<Vec<Value>>> {
        // returns everything: the client-side filter must do the work
        Box::pin(async move { Ok(self.versions.get(id).cloned().unwrap_or_default()) })
    }
    fn version<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Value>> {
        Box::pin(async move { self.versions.values().flatten().find(|v| v["id"] == id).cloned().context("no such version") })
    }
    fn projects<'a>(&'a self, ids: &'a [String]) -> BoxFuture<'a, Result<Vec<Value>>> {
        Box::pin(async move {
            assert!(ids.iter().all(|i| !is_cf(i)), "CurseForge ids must not be sent to Modrinth");
            Ok(ids.iter().filter_map(|i| self.projects.get(i).cloned()).collect())
        })
    }
    fn cf_files<'a>(&'a self, id: &'a str, _mc: &'a str, _l: Option<&'a str>) -> BoxFuture<'a, Result<Vec<Value>>> {
        Box::pin(async move { Ok(self.cf_files.get(id).cloned().unwrap_or_default()) })
    }
    fn cf_search<'a>(&'a self, query: &'a str, _mc: &'a str, _l: Option<&'a str>) -> BoxFuture<'a, Result<Vec<Value>>> {
        Box::pin(async move { Ok(self.cf_search.get(&query.to_lowercase()).cloned().unwrap_or_default()) })
    }
    fn cf_project<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Value>> {
        Box::pin(async move { self.cf_projects.get(id).cloned().context("no such CurseForge mod") })
    }
}

/// A CurseForge file object.
fn cf_file(id: u64, name: &str, date: &str, gv: &[&str], file: &str, bytes: &[u8], deps: &[u64]) -> Value {
    json!({
        "id": id, "displayName": name, "fileName": file, "fileDate": date, "releaseType": 1, "fileLength": bytes.len(),
        "gameVersions": gv, "downloadUrl": format!("https://edge.forgecdn.net/files/{}/{}/{file}", id / 1000, id % 1000),
        "hashes": [{"value": sha1_hex(bytes), "algo": 1}],
        "dependencies": deps.iter().map(|d| json!({"modId": d, "relationType": 3})).collect::<Vec<_>>(),
    })
}

fn project(id: &str, slug: &str, title: &str) -> Value { json!({"id": id, "slug": slug, "title": title, "downloads": 1000}) }

#[derive(Default)]
struct MockBackend {
    files: HashMap<String, Vec<u8>>,
    fail_install: bool,
    slow_install: bool,
    /// bytes served instead of the real file (a corrupted download the downloader did not notice)
    corrupt: HashSet<String>,
}

impl Backend for MockBackend {
    fn install_game<'a>(&'a self, _paths: &'a Paths, _mc: &'a str, loader: Option<&'a str>) -> BoxFuture<'a, Result<Option<Loader>>> {
        Box::pin(async move {
            if self.slow_install { tokio::time::sleep(Duration::from_secs(30)).await; }
            if self.fail_install { bail!("network unreachable"); }
            Ok(loader.map(|l| Loader { kind: l.into(), version: "1.0".into(), version_id: format!("{l}-test") }))
        })
    }
    fn download<'a>(&'a self, url: &'a str, dest: &'a Path, _sha1: Option<&'a str>) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let mut b = self.files.get(url).cloned().context("404")?;
            if self.corrupt.contains(url) { b.push(0); }
            std::fs::create_dir_all(dest.parent().unwrap())?;
            std::fs::write(dest, b)?;
            Ok(())
        })
    }
}

/// Every file under `dir` with its contents, to prove a folder did not change.
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = vec![];
    fn walk(base: &Path, d: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() { walk(base, &e.path(), out); }
            else { out.push((e.path().strip_prefix(base).unwrap().to_string_lossy().to_string(), std::fs::read(e.path()).unwrap())); }
        }
    }
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// A Fabric 1.20.1 instance with two mods (sodium known by hash, "Mystery" only by name), configs,
/// a world, packs, screenshots and options.
struct World {
    paths: Paths,
    api: MockApi,
    backend: MockBackend,
}

fn world(tag: &str) -> World {
    let paths = tmp(tag);
    let mut inst = Instance::create(&paths, "Survival", "1.20.1", 4096).unwrap();
    inst.loader = Some(Loader { kind: "fabric".into(), version: "0.15".into(), version_id: "fabric-1.20.1".into() });
    inst.installed.push(InstalledMod::new("modrinth", "PACK1", "resourcepack", "pack.zip"));
    inst.save(&paths).unwrap();
    let g = inst.game_dir(&paths);
    let sodium_old = jar(&g.join("mods/sodium-0.5.0.jar"), "sodium", "Sodium", "0.5.0");
    jar(&g.join("mods/mystery-1.0.jar"), "mystery", "Mystery Mod", "1.0");
    std::fs::create_dir_all(g.join("mods/sodium-config")).unwrap();
    std::fs::write(g.join("mods/sodium-config/keep.txt"), "x").unwrap();
    for (f, c) in [("config/sodium.json", "{}"), ("saves/World/level.dat", "world"), ("resourcepacks/pack.zip", "pack"), ("shaderpacks/shader.zip", "shader"),
                   ("screenshots/one.png", "png"), ("options.txt", "fov:90"), ("notes/todo.txt", "mine"), ("logs/latest.log", "log")] {
        std::fs::create_dir_all(g.join(f).parent().unwrap()).unwrap();
        std::fs::write(g.join(f), c).unwrap();
    }
    let sodium_new = b"sodium 0.6 for 1.21".to_vec();
    let fapi = b"fabric api for 1.21".to_vec();
    let mut api = MockApi::default();
    api.by_hash.insert(sha1_hex(&sodium_old), ver("S050", "AANobbMI", "0.5.0", "release", "2023-06-01", &["1.20.1"], &["fabric"], "sodium-0.5.0.jar", &sodium_old, &[]));
    api.versions.insert("AANobbMI".into(), vec![
        ver("S050", "AANobbMI", "0.5.0", "release", "2023-06-01", &["1.20.1"], &["fabric"], "sodium-0.5.0.jar", &sodium_old, &[]),
        ver("S060", "AANobbMI", "0.6.0", "release", "2024-08-01", &["1.21"], &["fabric"], "sodium-0.6.0.jar", &sodium_new, &[("P7dR8mSH", "required")]),
        ver("S061B", "AANobbMI", "0.6.1-beta", "beta", "2024-09-01", &["1.21"], &["fabric"], "sodium-0.6.1-beta.jar", b"beta", &[]),
    ]);
    api.versions.insert("P7dR8mSH".into(), vec![ver("F1", "P7dR8mSH", "0.100.0", "release", "2024-07-01", &["1.21"], &["fabric"], "fabric-api-0.100.0.jar", &fapi, &[])]);
    api.projects.insert("AANobbMI".into(), project("AANobbMI", "sodium", "Sodium"));
    api.projects.insert("P7dR8mSH".into(), project("P7dR8mSH", "fabric-api", "Fabric API"));
    api.search.insert("mystery mod".into(), vec![json!({"project_id": "MYST", "slug": "mystery-mod", "title": "Mystery Mod", "downloads": 5})]);
    api.versions.insert("MYST".into(), vec![ver("M2", "MYST", "2.0", "release", "2024-08-02", &["1.21"], &["fabric"], "mystery-2.0.jar", b"mystery2", &[])]);
    let mut backend = MockBackend::default();
    for vs in api.versions.values() {
        for v in vs {
            let url = v["files"][0]["url"].as_str().unwrap().to_string();
            let b = match v["id"].as_str().unwrap() { "S060" => sodium_new.clone(), "F1" => fapi.clone(), "M2" => b"mystery2".to_vec(), "S061B" => b"beta".to_vec(), _ => sodium_old.clone() };
            backend.files.insert(url, b);
        }
    }
    World { paths, api, backend }
}

fn target(name: &str) -> Target { Target { name: name.into(), mc: "1.21".into(), loader: Some("fabric".into()) } }

fn progress() -> SharedProgress { Arc::new(Mutex::new(Progress::default())) }

fn entry<'a>(plan: &'a Plan, name: &str) -> &'a Entry { plan.entries.iter().find(|e| e.title() == name || e.name == name).unwrap_or_else(|| panic!("no entry {name}")) }

// ------------------------------------------------------------------ tests

#[test]
fn copy_keeps_user_files_and_drops_old_jars() {
    let w = world("copy");
    let src = Instance::dir(&w.paths, "Survival");
    let dst = w.paths.instances().join(".copy-test");
    copy_instance_files(&src, &dst).unwrap();
    for f in ["game/config/sodium.json", "game/saves/World/level.dat", "game/resourcepacks/pack.zip", "game/shaderpacks/shader.zip",
              "game/screenshots/one.png", "game/options.txt", "game/notes/todo.txt", "game/mods/sodium-config/keep.txt"] {
        assert!(dst.join(f).exists(), "{f} should be copied");
    }
    for f in ["game/mods/sodium-0.5.0.jar", "game/mods/mystery-1.0.jar", "game/logs/latest.log", "instance.json"] {
        assert!(!dst.join(f).exists(), "{f} should not be copied");
    }
    let _ = std::fs::remove_dir_all(&w.paths.root);
}

#[test]
fn reads_mod_metadata() {
    let t = "modLoader=\"javafml\"\n[[mods]]\nmodId=\"create\"\nversion=\"${file.jarVersion}\" # comment\ndisplayName=\"Create\"\n[[dependencies.create]]\nmodId=\"forge\"\n";
    let i = parse_mods_toml(t);
    assert_eq!((i.id.as_str(), i.name.as_str()), ("create", "Create"));
    let p = tmp("jarinfo");
    jar(&p.root.join("a.jar"), "sodium", "Sodium", "0.5.0");
    assert_eq!(read_jar_info(&p.root.join("a.jar")), JarInfo { id: "sodium".into(), name: "Sodium".into(), version: "0.5.0".into() });
    assert_eq!(name_from_file("sodium-fabric-0.5.8+mc1.20.1.jar"), "sodium-fabric");
    let _ = std::fs::remove_dir_all(&p.root);
}

#[test]
fn filters_versions_by_minecraft_and_loader() {
    let b = b"x";
    let raw = vec![
        ver("a", "p", "1", "release", "2024-01-01", &["1.21"], &["fabric"], "a.jar", b, &[]),
        ver("b", "p", "2", "beta", "2024-03-01", &["1.21"], &["fabric"], "b.jar", b, &[]),
        ver("c", "p", "3", "release", "2024-04-01", &["1.20.1"], &["fabric"], "c.jar", b, &[]), // wrong Minecraft
        ver("d", "p", "4", "release", "2024-05-01", &["1.21"], &["forge"], "d.jar", b, &[]),    // wrong loader
        ver("e", "p", "5", "release", "2024-06-01", &["1.21"], &["fabric"], "../evil.jar", b, &[]), // unsafe file name
    ];
    let vs = filter_versions(&raw, "1.21", &modrinth_loaders(Some("fabric")));
    assert_eq!(vs.iter().map(|v| v.version_id.as_str()).collect::<Vec<_>>(), ["b", "a"], "newest first, only matching");
    assert_eq!(best_version(&vs), Some(1), "a release wins over a newer beta");
    // Quilt also accepts Fabric builds
    assert_eq!(filter_versions(&raw, "1.21", &modrinth_loaders(Some("quilt"))).len(), 2);
    assert!(filter_versions(&raw, "1.21", &modrinth_loaders(Some("neoforge"))).is_empty());
}

#[tokio::test]
async fn identifies_by_hash_and_asks_about_name_matches() {
    let w = world("ident");
    let plan = analyze(&w.api, &w.paths, "Survival", target("Survival 1.21"), &progress(), &AtomicBool::new(false)).await.unwrap();
    let sodium = entry(&plan, "Sodium");
    assert_eq!(sodium.ident, Ident::Hash);
    assert_eq!(sodium.status, Status::UpdateRequired);
    assert_eq!(sodium.chosen_version().unwrap().version_number, "0.6.0", "newest release, not the beta");
    assert!(sodium.include);
    let mystery = entry(&plan, "Mystery Mod");
    assert_eq!(mystery.ident, Ident::Guess, "a name match is never trusted");
    assert_eq!(mystery.status, Status::Manual);
    assert!(!mystery.include, "uncertain mods are not included silently");
    assert!(mystery.versions.is_empty(), "nothing is looked up for an unconfirmed project");
    let _ = std::fs::remove_dir_all(&w.paths.root);
}

#[tokio::test]
async fn resolves_dependencies() {
    let w = world("deps");
    let cancel = AtomicBool::new(false);
    let mut plan = analyze(&w.api, &w.paths, "Survival", target("Deps"), &progress(), &cancel).await.unwrap();
    let dep = entry(&plan, "Fabric API");
    assert_eq!(dep.status, Status::Dependency);
    assert!(dep.include);
    assert_eq!(dep.required_by, vec!["Sodium".to_string()]);
    // the dependency goes away when the mod needing it is excluded
    let i = plan.entries.iter().position(|e| e.title() == "Sodium").unwrap();
    plan.entries[i].include = false;
    plan.entries[i].user_set = true;
    resolve_dependencies(&w.api, &mut plan, &cancel).await.unwrap();
    classify(&mut plan);
    assert!(plan.entries.iter().all(|e| e.title() != "Fabric API"));
    // confirming the name match makes it installable
    let mut plan = analyze(&w.api, &w.paths, "Survival", target("Deps"), &progress(), &cancel).await.unwrap();
    let m = plan.entries.iter().position(|e| e.name == "Mystery Mod").unwrap();
    let c = plan.entries[m].candidates[0].clone();
    confirm_project(&w.api, &mut plan, m, c, &cancel).await.unwrap();
    let e = &plan.entries[m];
    assert_eq!(e.ident, Ident::Confirmed);
    assert!(e.include && e.installable());
    assert_eq!(e.status, Status::UpdateRequired);
    let _ = std::fs::remove_dir_all(&w.paths.root);
}

#[tokio::test]
async fn duplicate_mods_are_a_conflict() {
    let w = world("dup");
    let g = Instance::load(&w.paths, "Survival").unwrap().game_dir(&w.paths);
    std::fs::copy(g.join("mods/sodium-0.5.0.jar"), g.join("mods/sodium-copy.jar")).unwrap();
    let plan = analyze(&w.api, &w.paths, "Survival", target("Dup"), &progress(), &AtomicBool::new(false)).await.unwrap();
    let dups: Vec<&Entry> = plan.entries.iter().filter(|e| e.project_id() == Some("AANobbMI")).collect();
    assert_eq!(dups.len(), 2);
    assert!(dups.iter().all(|e| e.status == Status::Conflict));
    assert_eq!(dups.iter().filter(|e| e.include).count(), 1, "only one copy is kept");
    let _ = std::fs::remove_dir_all(&w.paths.root);
}

#[test]
fn verifies_downloads() {
    let p = tmp("verify");
    let f = p.root.join("m.jar");
    std::fs::write(&f, b"hello").unwrap();
    let (s1, s5) = (sha1_hex(b"hello"), sha512(b"hello"));
    assert!(verify_file(&f, Some(&s1), Some(&s5), 5).is_ok());
    assert!(verify_file(&f, Some(&sha1_hex(b"other")), None, 0).is_err(), "wrong SHA-1");
    assert!(verify_file(&f, None, Some(&sha512(b"other")), 0).is_err(), "wrong SHA-512");
    assert!(verify_file(&f, Some(&s1), None, 6).is_err(), "wrong size");
    assert!(verify_file(&f, None, None, 0).is_err(), "no hash: refused");
    let _ = std::fs::remove_dir_all(&p.root);
}

#[tokio::test]
async fn creates_a_separate_instance_and_leaves_the_original_alone() {
    let w = world("full");
    let src = Instance::dir(&w.paths, "Survival");
    let before = snapshot(&src);
    let cancel = AtomicBool::new(false);
    let plan = analyze(&w.api, &w.paths, "Survival", target("Survival 1.21"), &progress(), &cancel).await.unwrap();
    let report = execute(&w.backend, &w.paths, &plan, &progress(), &cancel).await.unwrap();
    assert_eq!(snapshot(&src), before, "the original instance must not change");

    let new = Instance::load(&w.paths, "Survival 1.21").unwrap();
    assert_eq!(new.mc_version, "1.21");
    assert_eq!(new.loader.as_ref().map(|l| l.kind.as_str()), Some("fabric"));
    assert_eq!(new.max_ram_mb, 4096, "settings carried over");
    let g = new.game_dir(&w.paths);
    assert!(g.join("mods/sodium-0.6.0.jar").exists());
    assert!(g.join("mods/fabric-api-0.100.0.jar").exists(), "dependency installed");
    assert!(!g.join("mods/sodium-0.5.0.jar").exists(), "old jar not copied");
    assert!(!g.join("mods/mystery-2.0.jar").exists(), "unconfirmed mod not installed");
    assert!(g.join("saves/World/level.dat").exists() && g.join("options.txt").exists());
    assert!(new.installed.iter().any(|m| m.kind == "resourcepack"), "pack records kept");
    assert!(new.installed.iter().any(|m| m.id == "AANobbMI" && m.version == "0.6.0"));
    assert_eq!((report.migrated, report.dependencies, report.failed), (1, 1, 0));
    assert_eq!(report.skipped, 1, "the unconfirmed name match is reported as skipped");
    assert!(report.report_path.exists());
    assert!(!staging_dir(&w.paths, "Survival 1.21").exists());

    // never overwrite: the same name again is refused
    assert!(execute(&w.backend, &w.paths, &plan, &progress(), &cancel).await.is_err());
    let _ = std::fs::remove_dir_all(&w.paths.root);
}

#[tokio::test]
async fn corrupted_download_is_rejected() {
    let mut w = world("corrupt");
    let url = w.backend.files.keys().find(|u| u.contains("sodium-0.6.0")).unwrap().clone();
    w.backend.corrupt.insert(url);
    let cancel = AtomicBool::new(false);
    let plan = analyze(&w.api, &w.paths, "Survival", target("Corrupt"), &progress(), &cancel).await.unwrap();
    let report = execute(&w.backend, &w.paths, &plan, &progress(), &cancel).await.unwrap();
    assert_eq!(report.failed, 1);
    let g = Instance::load(&w.paths, "Corrupt").unwrap().game_dir(&w.paths);
    assert!(!g.join("mods/sodium-0.6.0.jar").exists(), "a file that fails verification is removed");
    assert!(report.mods.iter().any(|m| m.outcome == "failed" && m.detail.contains("mismatch")));
    let _ = std::fs::remove_dir_all(&w.paths.root);
}

#[tokio::test]
async fn cancelling_leaves_nothing_behind() {
    let mut w = world("cancel");
    w.backend.slow_install = true;
    let src = Instance::dir(&w.paths, "Survival");
    let before = snapshot(&src);
    let cancel = Arc::new(AtomicBool::new(false));
    let plan = analyze(&w.api, &w.paths, "Survival", target("Cancelled"), &progress(), &cancel).await.unwrap();
    let c2 = cancel.clone();
    tokio::spawn(async move { tokio::time::sleep(Duration::from_millis(300)).await; c2.store(true, Ordering::SeqCst); });
    let started = std::time::Instant::now();
    let err = execute(&w.backend, &w.paths, &plan, &progress(), &cancel).await.unwrap_err();
    assert!(is_cancelled(&err));
    assert!(started.elapsed() < Duration::from_secs(5), "cancel stops the running step");
    assert!(!Instance::dir(&w.paths, "Cancelled").exists());
    assert!(!staging_dir(&w.paths, "Cancelled").exists(), "the unfinished copy is cleaned up");
    assert_eq!(snapshot(&src), before);
    let _ = std::fs::remove_dir_all(&w.paths.root);
}

#[tokio::test]
async fn failures_clean_up_and_can_be_retried() {
    let mut w = world("fail");
    w.backend.fail_install = true;
    let cancel = AtomicBool::new(false);
    let plan = analyze(&w.api, &w.paths, "Survival", target("Retry"), &progress(), &cancel).await.unwrap();
    assert!(execute(&w.backend, &w.paths, &plan, &progress(), &cancel).await.is_err());
    assert!(!Instance::dir(&w.paths, "Retry").exists());
    assert!(!staging_dir(&w.paths, "Retry").exists());
    // a leftover staging folder from a crash does not block a retry
    std::fs::create_dir_all(staging_dir(&w.paths, "Retry").join("junk")).unwrap();
    w.backend.fail_install = false;
    execute(&w.backend, &w.paths, &plan, &progress(), &cancel).await.unwrap();
    assert!(Instance::dir(&w.paths, "Retry").join("instance.json").exists());
    assert!(!Instance::dir(&w.paths, "Retry").join("junk").exists());
    let _ = std::fs::remove_dir_all(&w.paths.root);
}

#[test]
fn the_same_target_cannot_run_twice() {
    let p = tmp("lock");
    Instance::create(&p, "A", "1.20.1", 2048).unwrap();
    let _held = Lock::take("Twice").unwrap();
    assert!(Lock::take("twice").is_err(), "a second migration to the same name is refused");
    let t = Target { name: "Twice".into(), mc: "1.21".into(), loader: None };
    assert!(validate_target(&p, "A", &t).unwrap().contains("already running"));
    assert!(validate_target(&p, "A", &Target { name: "A".into(), ..t.clone() }).is_some(), "not the original's name");
    assert!(validate_target(&p, "A", &Target { name: "B".into(), ..t }).is_none());
    let _ = std::fs::remove_dir_all(&p.root);
}

#[tokio::test]
async fn vanilla_target_copies_no_mods() {
    let w = world("vanilla");
    let t = Target { name: "Plain".into(), mc: "1.21".into(), loader: None };
    let plan = analyze(&w.api, &w.paths, "Survival", t, &progress(), &AtomicBool::new(false)).await.unwrap();
    assert!(plan.entries.iter().all(|e| e.status == Status::Unavailable && !e.include));
    let report = execute(&w.backend, &w.paths, &plan, &progress(), &AtomicBool::new(false)).await.unwrap();
    assert_eq!(report.migrated, 0);
    assert!(Instance::load(&w.paths, "Plain").unwrap().loader.is_none());
    let _ = std::fs::remove_dir_all(&w.paths.root);
}

/// Live check against the real Modrinth API (network): `cargo test --lib live_modrinth -- --ignored`
#[tokio::test]
#[ignore]
async fn live_modrinth() {
    let p = tmp("live");
    let mut inst = Instance::create(&p, "Live", "1.20.1", 2048).unwrap();
    inst.loader = Some(Loader { kind: "fabric".into(), version: "x".into(), version_id: "x".into() });
    inst.save(&p).unwrap();
    let http = crate::http_client().unwrap();
    // a real Sodium 1.20.1 file, fetched from the URL Modrinth gives for it
    let vs: Value = http.get(format!("{MODRINTH}/project/sodium/version")).query(&[("game_versions", r#"["1.20.1"]"#), ("loaders", r#"["fabric"]"#)]).send().await.unwrap().json().await.unwrap();
    let url = vs[0]["files"][0]["url"].as_str().unwrap();
    let bytes = http.get(url).send().await.unwrap().bytes().await.unwrap();
    std::fs::create_dir_all(inst.game_dir(&p).join("mods")).unwrap();
    std::fs::write(inst.game_dir(&p).join("mods/sodium.jar"), &bytes).unwrap();
    let api = Modrinth::new(http);
    let plan = analyze(&api, &p, "Live", Target { name: "Live 1.21".into(), mc: "1.21".into(), loader: Some("fabric".into()) }, &progress(), &AtomicBool::new(false)).await.unwrap();
    for e in &plan.entries { eprintln!("{:<20} {:?} {:?} -> {:?} include={} note={}", e.title(), e.ident, e.status, e.chosen_version().map(|v| &v.version_number), e.include, e.note); }
    let s = plan.entries.iter().find(|e| e.title() == "Sodium").expect("sodium identified");
    assert_eq!(s.ident, Ident::Hash);
    assert!(s.chosen_version().is_some());
    let _ = std::fs::remove_dir_all(&p.root);
}

#[test]
fn filters_curseforge_files() {
    let raw = vec![
        cf_file(1, "old", "2024-01-01", &["1.21", "Fabric"], "a-1.jar", b"a", &[]),
        cf_file(2, "new", "2024-06-01", &["1.21", "Fabric"], "a-2.jar", b"b", &[306612]),
        cf_file(3, "forge", "2024-07-01", &["1.21", "Forge"], "a-3.jar", b"c", &[]),
        cf_file(4, "other mc", "2024-07-01", &["1.20.1", "Fabric"], "a-4.jar", b"d", &[]),
        json!({"id": 5, "fileName": "x.jar", "fileDate": "2024-08-01", "gameVersions": ["1.21", "Fabric"], "downloadUrl": "https://evil.example/x.jar", "hashes": [{"value": "ab", "algo": 1}]}),
        json!({"id": 6, "fileName": "y.jar", "fileDate": "2024-08-01", "gameVersions": ["1.21", "Fabric"], "downloadUrl": "https://edge.forgecdn.net/files/0/6/y.jar", "hashes": []}),
        json!({"id": 7, "fileName": "z.jar", "fileDate": "2024-08-01", "gameVersions": ["1.21", "Fabric"], "downloadUrl": null, "hashes": [{"value": "ab", "algo": 1}]}),
    ];
    let v = filter_cf_files(&raw, "1.21", Some("fabric"));
    assert_eq!(v.iter().map(|x| x.version_number.as_str()).collect::<Vec<_>>(), vec!["new", "old"], "right version and loader, CurseForge CDN, SHA-1, newest first");
    assert_eq!(v[0].requires, vec!["cf:306612".to_string()]);
    assert_eq!(v[0].version_id, "cf:2");
    assert_eq!(filter_cf_files(&raw, "1.21", Some("quilt")).len(), 2, "Quilt runs Fabric mods");
}

#[tokio::test]
async fn curseforge_mods_are_looked_up_too() {
    let mut w = world("curseforge");
    let mut inst = Instance::load(&w.paths, "Survival").unwrap();
    let g = inst.game_dir(&w.paths);
    // installed by STClient from CurseForge (recorded), and one Modrinth does not know at all
    let jei_old = jar(&g.join("mods/jei-15.0.jar"), "jei", "Just Enough Items", "15.0");
    jar(&g.join("mods/rare-thing-1.0.jar"), "rare", "Rare Thing", "1.0");
    let mut rec = InstalledMod::new("curseforge", "238222", "mod", "jei-15.0.jar");
    rec.title = "Just Enough Items".into();
    inst.installed.push(rec);
    inst.save(&w.paths).unwrap();
    let jei_new = b"jei for 1.21".to_vec();
    let lib = b"library for 1.21".to_vec();
    w.api.cf_files.insert("238222".into(), vec![
        cf_file(15000, "JEI 15.0", "2023-06-01", &["1.20.1", "Fabric"], "jei-15.0.jar", &jei_old, &[]),
        cf_file(19000, "JEI 19.0", "2024-08-01", &["1.21", "Fabric"], "jei-19.0.jar", &jei_new, &[306612]),
    ]);
    w.api.cf_files.insert("306612".into(), vec![cf_file(5000, "Lib 5", "2024-07-01", &["1.21", "Fabric"], "lib-5.jar", &lib, &[])]);
    w.api.cf_projects.insert("306612".into(), json!({"id": 306612, "slug": "some-lib", "name": "Some Library", "downloadCount": 10}));
    w.api.cf_search.insert("rare thing".into(), vec![json!({"id": 999, "slug": "rare-thing", "name": "Rare Thing", "downloadCount": 3})]);
    for vs in w.api.cf_files.values() {
        for f in vs { w.backend.files.insert(f["downloadUrl"].as_str().unwrap().into(), if f["id"] == 19000 { jei_new.clone() } else if f["id"] == 5000 { lib.clone() } else { jei_old.clone() }); }
    }

    let cancel = AtomicBool::new(false);
    let plan = analyze(&w.api, &w.paths, "Survival", target("CF 1.21"), &progress(), &cancel).await.unwrap();
    let jei = entry(&plan, "Just Enough Items");
    assert_eq!((jei.ident, jei.status, jei.include), (Ident::Record, Status::UpdateRequired, true));
    assert_eq!(jei.chosen_version().unwrap().filename, "jei-19.0.jar");
    let dep = entry(&plan, "Some Library");
    assert_eq!((dep.ident, dep.status, dep.include), (Ident::Dependency, Status::Dependency, true), "CurseForge dependency added by id");
    let rare = entry(&plan, "Rare Thing");
    assert_eq!((rare.status, rare.include), (Status::Manual, false), "a CurseForge name match must be confirmed");
    assert_eq!(rare.candidates[0].project_id, "cf:999");

    execute(&w.backend, &w.paths, &plan, &progress(), &cancel).await.unwrap();
    let new = Instance::load(&w.paths, "CF 1.21").unwrap();
    let g = new.game_dir(&w.paths);
    assert!(g.join("mods/jei-19.0.jar").exists() && g.join("mods/lib-5.jar").exists());
    assert!(new.installed.iter().any(|m| m.source == "curseforge" && m.id == "238222" && m.version == "JEI 19.0"), "recorded as CurseForge, without the prefix");
    let _ = std::fs::remove_dir_all(&w.paths.root);
}
