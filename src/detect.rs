//! Works out what a file picked for a community upload is: mod, resource pack, shader or modpack,
//! which loaders and Minecraft versions it is for, and its name, version and description.
//! Everything is a suggestion that the creator can still change before publishing.
use anyhow::{Context, Result};
use serde_json::Value;
use std::{cmp::Ordering, io::Read, path::Path};

pub const LOADERS: [&str; 4] = ["fabric", "quilt", "forge", "neoforge"];
/// Limits of the `uploads` table (supabase/schema.sql).
pub const MAX_TITLE: usize = 80;
pub const MAX_DESCRIPTION: usize = 5000;

/// Minecraft releases with their resource pack format, newest first. Pack formats can only be
/// translated with this table; everything else prefers the live version list.
const PACK_FORMATS: &[(&str, (u32, u32))] = &[
    ("26.4.1", (104, 0)), ("26.4", (104, 0)), ("26.3", (97, 1)), ("26.2", (88, 0)), ("26.1.2", (84, 0)), ("26.1.1", (84, 0)), ("26.1", (84, 0)),
    ("1.21.11", (75, 0)), ("1.21.10", (69, 0)), ("1.21.9", (69, 0)), ("1.21.8", (64, 0)), ("1.21.7", (64, 0)), ("1.21.6", (63, 0)), ("1.21.5", (55, 0)),
    ("1.21.4", (46, 0)), ("1.21.3", (42, 0)), ("1.21.2", (42, 0)), ("1.21.1", (34, 0)), ("1.21", (34, 0)),
    ("1.20.6", (32, 0)), ("1.20.5", (32, 0)), ("1.20.4", (22, 0)), ("1.20.3", (22, 0)), ("1.20.2", (18, 0)), ("1.20.1", (15, 0)), ("1.20", (15, 0)),
    ("1.19.4", (13, 0)), ("1.19.3", (12, 0)), ("1.19.2", (9, 0)), ("1.19.1", (9, 0)), ("1.19", (9, 0)),
    ("1.18.2", (8, 0)), ("1.18.1", (8, 0)), ("1.18", (8, 0)), ("1.17.1", (7, 0)), ("1.17", (7, 0)),
    ("1.16.5", (6, 0)), ("1.16.4", (6, 0)), ("1.16.3", (6, 0)), ("1.16.2", (6, 0)), ("1.16.1", (5, 0)), ("1.16", (5, 0)),
    ("1.15.2", (5, 0)), ("1.15.1", (5, 0)), ("1.15", (5, 0)),
    ("1.14.4", (4, 0)), ("1.14.3", (4, 0)), ("1.14.2", (4, 0)), ("1.14.1", (4, 0)), ("1.14", (4, 0)), ("1.13.2", (4, 0)), ("1.13.1", (4, 0)), ("1.13", (4, 0)),
    ("1.12.2", (3, 0)), ("1.12.1", (3, 0)), ("1.12", (3, 0)), ("1.11.2", (3, 0)), ("1.11.1", (3, 0)), ("1.11", (3, 0)),
    ("1.10.2", (2, 0)), ("1.10.1", (2, 0)), ("1.10", (2, 0)), ("1.9.4", (2, 0)), ("1.9.3", (2, 0)), ("1.9.2", (2, 0)), ("1.9.1", (2, 0)), ("1.9", (2, 0)),
    ("1.8.9", (1, 0)), ("1.8.8", (1, 0)), ("1.8.7", (1, 0)), ("1.8.6", (1, 0)), ("1.8.5", (1, 0)), ("1.8.4", (1, 0)), ("1.8.3", (1, 0)), ("1.8.2", (1, 0)),
    ("1.8.1", (1, 0)), ("1.8", (1, 0)), ("1.7.10", (1, 0)), ("1.7.9", (1, 0)), ("1.7.8", (1, 0)), ("1.7.7", (1, 0)), ("1.7.6", (1, 0)), ("1.7.5", (1, 0)),
    ("1.7.4", (1, 0)), ("1.7.3", (1, 0)), ("1.7.2", (1, 0)), ("1.6.4", (1, 0)), ("1.6.2", (1, 0)), ("1.6.1", (1, 0)),
];

#[derive(Default, Debug, Clone, PartialEq)]
pub struct Detected {
    /// "mod", "resourcepack", "shader" or "modpack"; empty when it could not be recognised.
    pub kind: String,
    pub title: String,
    pub description: String,
    pub version: String,
    /// Newest first.
    pub mc_versions: Vec<String>,
    pub loaders: Vec<String>,
    /// Things the creator should know or check.
    pub notes: Vec<String>,
}

/// The live release list (newest first), or the built-in one while that is not loaded.
pub fn releases_or_builtin(live: &[String]) -> Vec<String> {
    if live.is_empty() { PACK_FORMATS.iter().map(|(v, _)| v.to_string()).collect() } else { live.to_vec() }
}

/// File types the server accepts for each kind (supabase/functions/_shared/lib.ts).
pub fn extensions(kind: &str) -> &'static [&'static str] {
    match kind { "mod" => &["jar"], "modpack" => &["zip", "mrpack"], _ => &["zip"] }
}

// ------------------------------------------------------------------ version ranges

/// A version bound: its numbers, and whether it is a pre-release ("1.21-", "1.21-rc.1").
struct Bound { nums: Vec<u64>, pre: bool }

fn bound(v: &str) -> Option<Bound> {
    let v = v.trim().split('+').next()?;
    let (main, pre) = match v.split_once('-') { Some((m, _)) => (m, true), None => (v, false) };
    Some(Bound { nums: nums(main)?, pre })
}

fn nums(v: &str) -> Option<Vec<u64>> { v.split('.').map(|p| p.parse().ok()).collect() }

fn cmp_nums(a: &[u64], b: &[u64]) -> Ordering {
    (0..a.len().max(b.len())).map(|i| a.get(i).unwrap_or(&0).cmp(b.get(i).unwrap_or(&0))).find(|o| o.is_ne()).unwrap_or(Ordering::Equal)
}

/// Compares a release with a bound; a release is newer than its own pre-releases.
fn cmp_release(rel: &[u64], b: &Bound) -> Ordering {
    cmp_nums(rel, &b.nums).then(if b.pre { Ordering::Greater } else { Ordering::Equal })
}

fn starts_with(rel: &[u64], prefix: &[u64]) -> bool { prefix.iter().enumerate().all(|(i, n)| rel.get(i).unwrap_or(&0) == n) }

/// One Fabric/Quilt version predicate: space-separated terms that must all match.
fn predicate(pred: &str, rel: &[u64]) -> bool { pred.split_whitespace().all(|t| term(t, rel)) }

fn term(t: &str, rel: &[u64]) -> bool {
    let (op, v) = [">=", "<=", ">", "<", "=", "~", "^"].iter().find_map(|o| t.strip_prefix(o).map(|r| (*o, r))).unwrap_or(("", t));
    if matches!(v, "" | "*" | "x" | "X") { return true; }
    // 1.20.x / 1.20.*
    let parts: Vec<&str> = v.split('.').collect();
    if let Some(i) = parts.iter().position(|p| matches!(*p, "x" | "X" | "*")) {
        let Some(prefix) = nums(&parts[..i].join(".")) else { return false };
        return match op {
            ">=" => cmp_nums(rel, &prefix).is_ge(),
            "<" => cmp_nums(rel, &prefix).is_lt(),
            ">" => cmp_nums(rel, &prefix).is_gt() && !starts_with(rel, &prefix),
            "<=" => cmp_nums(rel, &prefix).is_lt() || starts_with(rel, &prefix),
            _ => starts_with(rel, &prefix),
        };
    }
    let Some(b) = bound(v) else { return false };
    let c = cmp_release(rel, &b);
    match op {
        ">=" => c.is_ge(),
        "<=" => c.is_le(),
        ">" => c.is_gt(),
        "<" => c.is_lt(),
        "~" => c.is_ge() && starts_with(rel, &b.nums[..b.nums.len().min(2)]),
        "^" => c.is_ge() && starts_with(rel, &b.nums[..1]),
        _ => c.is_eq(),
    }
}

/// A dependency's version field: a predicate, a list (any may match), or Quilt's {"any": […]} / {"all": […]}.
fn json_match(v: &Value, rel: &[u64]) -> bool {
    match v {
        Value::String(s) => predicate(s, rel),
        Value::Array(a) => a.iter().any(|x| json_match(x, rel)),
        Value::Object(o) => match (o.get("any"), o.get("all")) {
            (Some(any), _) => json_match(any, rel),
            (_, Some(all)) => all.as_array().map_or(false, |a| a.iter().all(|x| json_match(x, rel))),
            _ => true,
        },
        _ => true,
    }
}

/// Forge/NeoForge (Maven) ranges: "[1.20,1.21)", "[1.20.1]", "[1.19,1.19.2],[1.20,)" or a plain version.
fn maven_match(range: &str, rel: &[u64]) -> bool {
    let mut rest = range.trim();
    if rest.is_empty() || rest == "*" { return true; }
    if !rest.starts_with(['[', '(']) { return bound(rest).map_or(false, |b| cmp_release(rel, &b).is_eq()); }
    while let Some(start) = rest.find(['[', '(']) {
        let Some(len) = rest[start + 1..].find([']', ')']) else { return false };
        let (open, inner, close) = (&rest[start..start + 1], &rest[start + 1..start + 1 + len], &rest[start + 1 + len..start + 2 + len]);
        let hit = match inner.split_once(',') {
            None => bound(inner).map_or(false, |b| cmp_release(rel, &b).is_eq()),
            Some((lo, hi)) => {
                let lo_ok = lo.trim().is_empty() || bound(lo).map_or(false, |b| { let c = cmp_release(rel, &b); c.is_gt() || (c.is_eq() && open == "[") });
                let hi_ok = hi.trim().is_empty() || bound(hi).map_or(false, |b| { let c = cmp_release(rel, &b); c.is_lt() || (c.is_eq() && close == "]") });
                lo_ok && hi_ok
            }
        };
        if hit { return true; }
        rest = &rest[start + 2 + len..];
    }
    false
}

/// Releases a file is for, and whether the range has no upper end ("1.20 or newer").
#[derive(Default)]
struct Targets { versions: Vec<String>, open: bool }

fn targets(releases: &[String], matches: impl Fn(&[u64]) -> bool) -> Targets {
    Targets {
        versions: releases.iter().filter(|r| nums(r).map_or(false, |n| matches(&n))).cloned().collect(),
        open: matches(&[u32::MAX as u64]),
    }
}

/// Newest first, without duplicates; snapshots and other names go last.
pub fn sort_versions(v: &mut Vec<String>) {
    v.sort_by(|a, b| match (nums(a), nums(b)) {
        (Some(x), Some(y)) => cmp_nums(&y, &x),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => b.cmp(a),
    });
    v.dedup();
}

/// Versions typed by the creator: "1.21", "1.20, 1.20.1", "1.20-1.20.4", "1.20.x", ">=1.21" or a snapshot.
pub fn parse_versions(text: &str, releases: &[String]) -> Result<Vec<String>, String> {
    let mut out = vec![];
    for part in text.split([',', ';']).map(str::trim).filter(|p| !p.is_empty()) {
        if releases.iter().any(|r| r == part) { out.push(part.to_string()); continue; }
        let range = part.split_once('-').and_then(|(a, b)| Some((nums(a.trim())?, nums(b.trim())?)));
        let found = if let Some((a, b)) = range {
            let (a, b) = if cmp_nums(&a, &b).is_gt() { (b, a) } else { (a, b) };
            targets(releases, |r| cmp_nums(r, &a).is_ge() && cmp_nums(r, &b).is_le()).versions
        } else if part.starts_with(['>', '<', '=', '~', '^']) || part.ends_with(".x") || part.ends_with(".*") {
            targets(releases, |r| predicate(part, r)).versions
        } else if part.len() <= 32 && nums(part).is_none() && part.starts_with(|c: char| c.is_ascii_digit())
            && part.contains(['w', '-']) && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) {
            vec![part.to_string()] // snapshot, pre-release or release candidate
        } else { vec![] };
        if found.is_empty() { return Err(format!("There is no Minecraft version \"{}\"", part.chars().take(32).collect::<String>())); }
        out.extend(found);
    }
    sort_versions(&mut out);
    Ok(out)
}

// ------------------------------------------------------------------ file names

fn words(name: &str) -> impl Iterator<Item = (usize, &str)> {
    name.split(|c: char| !(c.is_alphanumeric() || c == '.')).filter(|w| !w.is_empty())
        .map(move |w| (w.as_ptr() as usize - name.as_ptr() as usize, w.trim_matches('.')))
}

/// The Minecraft versions one word of a file name stands for ("1.20.1", "mc1.20.1", "1.20.x"), and
/// whether it was marked as Minecraft.
fn word_versions(w: &str, releases: &[String]) -> (Vec<String>, bool) {
    let low = w.to_ascii_lowercase();
    let marked = low.strip_prefix("minecraft").or_else(|| low.strip_prefix("mc"));
    let v = marked.unwrap_or(&low);
    let is_family = v.strip_suffix(".x").and_then(nums).is_some();
    (releases.iter().filter(|r| *r == v || (is_family && nums(r).map_or(false, |n| term(v, &n)))).cloned().collect(), marked.is_some())
}

/// Minecraft versions named in a file name. `own` is the file's own version, which can look like one.
fn versions_in_name(name: &str, own: &str, releases: &[String]) -> Vec<String> {
    let mut out = vec![];
    for (_, w) in words(name) {
        let (v, marked) = word_versions(w, releases);
        // "1.14.4+kotlin.2.5.0" in a file name is the mod's version, not Minecraft 1.14.4
        if marked || Some(w) != own.split('+').next() { out.extend(v); }
    }
    sort_versions(&mut out);
    out
}

/// "BSL_v8.2.09" -> ("BSL", Some("8.2.09")); "Faithful 32x - 1.20.1" -> ("Faithful 32x", None).
fn split_name(name: &str, releases: &[String]) -> (String, Option<String>) {
    let (mut end, mut version) = (name.len(), None);
    for (at, w) in words(name) {
        let mc = !word_versions(w, releases).0.is_empty();
        let v = w.trim_start_matches(['v', 'V', 'r', 'R']);
        let own = !mc && v.starts_with(|c: char| c.is_ascii_digit()) && (v.contains('.') || (v.len() < w.len() && v.chars().all(|c| c.is_ascii_digit())));
        if mc || own { end = end.min(at); }
        if own && version.is_none() { version = Some(v.to_string()); }
    }
    let tidy = |s: &str| s.replace(['_', '-'], " ").split_whitespace().collect::<Vec<_>>().join(" ").trim_matches([' ', '(', '[', '+', '.']).to_string();
    let title = tidy(&name[..end]);
    (if title.chars().count() < 3 { tidy(name) } else { title }, version)
}

// ------------------------------------------------------------------ text clean-up

/// Removes Minecraft's § colour codes and surrounding space, and cuts to `max` characters.
fn clean(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() { if c == '§' { it.next(); } else if c != '\r' { out.push(c); } }
    out.trim().chars().take(max).collect::<String>().trim_end().to_string()
}

/// Plain text of a Minecraft text component (string, list or object).
fn component_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(component_text).collect(),
        Value::Object(o) => {
            let own = o.get("text").or_else(|| o.get("fallback")).and_then(|t| t.as_str()).unwrap_or("");
            format!("{own}{}", o.get("extra").map(component_text).unwrap_or_default())
        }
        _ => String::new(),
    }
}

/// A value from a metadata file; unfilled build placeholders ("${version}") count as missing.
fn field(v: &Value) -> String { v.as_str().filter(|s| !s.contains("${")).unwrap_or("").trim().to_string() }

fn json(text: &str) -> Option<Value> {
    let t = text.trim_start_matches('\u{feff}');
    // some mods have raw line breaks inside strings, which the loaders accept
    serde_json::from_str(t).ok().or_else(|| serde_json::from_str(&t.replace(|c: char| c.is_control(), " ")).ok())
}

/// The tables of a mods.toml in order: (header, key/value pairs). Only strings and plain values are needed.
fn toml_tables(t: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut out = vec![(String::new(), vec![])];
    let mut rest = t.trim_start_matches('\u{feff}');
    while !rest.is_empty() {
        let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
        let l = line.trim();
        if l.starts_with('[') {
            let head = l.split('#').next().unwrap_or(l).trim().replace(['"', '\'', ' '], "");
            out.push((head, vec![]));
            rest = after;
            continue;
        }
        let Some((k, v)) = line.split_once('=').filter(|_| !l.starts_with('#')) else { rest = after; continue };
        let v = v.trim_start();
        let long = ["'''", "\"\"\""].into_iter().find(|q| v.starts_with(q));
        let value = if let Some(q) = long {
            let from = v.as_ptr() as usize - rest.as_ptr() as usize + 3;
            let body = &rest[from..];
            let end = body.find(q).unwrap_or(body.len());
            rest = body[end..].split_once('\n').map(|x| x.1).unwrap_or("");
            body[..end].trim().to_string()
        } else {
            rest = after;
            if let Some(b) = v.strip_prefix('\'') { b.split('\'').next().unwrap_or("").to_string() }
            else if let Some(b) = v.strip_prefix('"') { basic_string(b) }
            else { v.split('#').next().unwrap_or("").trim().to_string() }
        };
        out.last_mut().unwrap().1.push((k.trim().trim_matches('"').to_string(), value));
    }
    out
}

/// A TOML "…" string after its opening quote.
fn basic_string(b: &str) -> String {
    let (mut out, mut it) = (String::new(), b.chars());
    while let Some(c) = it.next() {
        match c {
            '"' => break,
            '\\' => match it.next() { Some('n') => out.push('\n'), Some('t') => out.push(' '), Some(c) => out.push(c), None => break },
            c => out.push(c),
        }
    }
    out
}

// ------------------------------------------------------------------ detection

/// Reads `file` and says what it is. `live` is the list of Minecraft releases, if it is loaded.
pub fn detect(file: &Path, live: &[String]) -> Result<Detected> {
    let releases = releases_or_builtin(live);
    let f = std::fs::File::open(file).with_context(|| format!("cannot open {}", file.display()))?;
    let mut zip = zip::ZipArchive::new(f).context("this is not a readable .jar, .zip or .mrpack file")?;
    let names: Vec<String> = zip.file_names().map(String::from).collect();
    let mut read = |name: &str| -> Option<String> {
        const MAX: u64 = 2 << 20;
        let mut buf = vec![];
        zip.by_name(name).ok()?.take(MAX + 1).read_to_end(&mut buf).ok()?;
        (buf.len() as u64 <= MAX).then(|| String::from_utf8_lossy(&buf).into_owned())
    };
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = file.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let has = |n: &str| names.iter().any(|x| x == n);
    let has_dir = |d: &str| names.iter().any(|x| x.starts_with(d));

    let mod_meta = ["fabric.mod.json", "quilt.mod.json", "META-INF/mods.toml", "META-INF/neoforge.mods.toml", "mcmod.info"].iter().any(|n| has(n));
    let index = read("modrinth.index.json").and_then(|t| json(&t));
    let manifest = if index.is_none() { read("manifest.json").and_then(|t| json(&t)).filter(|m| m["manifestType"] == "minecraftModpack" || m["minecraft"].is_object()) } else { None };

    let mut d = if let Some(i) = index { modrinth_pack(&i) }
        else if let Some(m) = manifest { curseforge_pack(&m) }
        else if mod_meta || ext == "jar" { mod_file(&mut read, &stem, &releases, mod_meta) }
        else if has_dir("shaders/") { Detected { kind: "shader".into(), ..Default::default() } }
        else if has("pack.mcmeta") { resource_pack(&read("pack.mcmeta").unwrap_or_default(), has_dir("assets/") || !has_dir("data/")) }
        else {
            let mut d = Detected::default();
            let nested = |what: &str| names.iter().any(|n| n.split_once('/').map_or(false, |(_, r)| r.starts_with(what)));
            for (what, kind, label) in [("pack.mcmeta", "resourcepack", "pack.mcmeta"), ("shaders/", "shader", "the shaders folder")] {
                if d.kind.is_empty() && nested(what) {
                    d.kind = kind.into();
                    d.notes.push(format!("The pack is inside another folder. Zip it again so that {label} is at the top of the ZIP, or it will be refused."));
                }
            }
            if d.kind.is_empty() { d.notes.push("Could not tell what this file is. Please choose the type yourself.".into()); }
            d
        };

    // what the file does not say itself comes from its name
    let (name_title, name_version) = split_name(&clean(&stem, 200), &releases);
    if d.title.is_empty() { d.title = name_title; }
    if d.version.is_empty() { d.version = name_version.unwrap_or_else(|| "1.0.0".into()); }
    if d.mc_versions.is_empty() {
        d.mc_versions = versions_in_name(&stem, &d.version, &releases);
        if !d.mc_versions.is_empty() { d.notes.push("The Minecraft version is taken from the file name. Please check it.".into()); }
        else if !d.kind.is_empty() { d.notes.push("The file does not say which Minecraft versions it is for. Please add them.".into()); }
    }
    d.title = clean(&d.title, MAX_TITLE).replace('\n', " ");
    d.version = clean(&d.version, 40);
    d.description = clean(&d.description, MAX_DESCRIPTION);
    sort_versions(&mut d.mc_versions);
    Ok(d)
}

fn modrinth_pack(v: &Value) -> Detected {
    let deps = &v["dependencies"];
    Detected {
        kind: "modpack".into(), title: field(&v["name"]), description: field(&v["summary"]), version: field(&v["versionId"]),
        mc_versions: deps["minecraft"].as_str().map(String::from).into_iter().collect(),
        loaders: [("fabric-loader", "fabric"), ("quilt-loader", "quilt"), ("forge", "forge"), ("neoforge", "neoforge")].iter()
            .filter(|(k, _)| deps[*k].is_string()).map(|(_, l)| l.to_string()).collect(),
        notes: vec![],
    }
}

fn curseforge_pack(v: &Value) -> Detected {
    let ids: Vec<&str> = v["minecraft"]["modLoaders"].as_array().into_iter().flatten().filter_map(|l| l["id"].as_str()).collect();
    Detected {
        kind: "modpack".into(), title: field(&v["name"]), description: field(&v["description"]), version: field(&v["version"]),
        mc_versions: v["minecraft"]["version"].as_str().map(String::from).into_iter().collect(),
        loaders: LOADERS.iter().filter(|l| ids.iter().any(|i| i.split('-').next() == Some(l))).map(|l| l.to_string()).collect(),
        notes: vec![],
    }
}

fn resource_pack(meta: &str, is_resource_pack: bool) -> Detected {
    let v = json(meta).unwrap_or(Value::Null);
    let pack = &v["pack"];
    let mut d = Detected { kind: "resourcepack".into(), description: component_text(&pack["description"]), ..Default::default() };
    if !is_resource_pack {
        d.notes.push("This looks like a data pack (it has data/ but no assets/). Data packs are not a type of their own here.".into());
        return d; // data packs number their formats differently
    }
    // "69" means 69.0 as the lowest and 69.anything as the highest supported format
    let one = |x: &Value, minor: u32| -> Option<(u32, u32)> {
        match x {
            Value::Array(a) => Some((a.first()?.as_u64()? as u32, a.get(1).and_then(|m| m.as_u64()).map_or(minor, |m| m as u32))),
            x => Some((x.as_u64()? as u32, minor)),
        }
    };
    let sup = &pack["supported_formats"];
    let (lo, hi) = match sup { Value::Array(a) => (a.first(), a.get(1)), Value::Object(o) => (o.get("min_inclusive"), o.get("max_inclusive")), x => (Some(x), Some(x)) };
    let mins = [one(&pack["pack_format"], 0), lo.and_then(|x| one(x, 0)), one(&pack["min_format"], 0)];
    let maxs = [one(&pack["pack_format"], u32::MAX), hi.and_then(|x| one(x, u32::MAX)), one(&pack["max_format"], u32::MAX)];
    if let (Some(min), Some(max)) = (mins.into_iter().flatten().min(), maxs.into_iter().flatten().max()) {
        d.mc_versions = PACK_FORMATS.iter().filter(|(_, f)| *f >= min && *f <= max).map(|(v, _)| v.to_string()).collect();
    }
    d
}

fn mod_file(read: &mut impl FnMut(&str) -> Option<String>, stem: &str, releases: &[String], has_meta: bool) -> Detected {
    let mut d = Detected { kind: "mod".into(), ..Default::default() };
    if !has_meta { d.notes.push("This .jar has no Fabric, Quilt, Forge or NeoForge information, so it will be refused.".into()); }
    let mut found: Vec<Targets> = vec![];
    // the first file that has a value wins; loaders and versions add up
    let fill = |d: &mut Detected, title: String, version: String, desc: String| {
        for (to, v) in [(&mut d.title, title), (&mut d.version, version), (&mut d.description, desc)] { if to.is_empty() { *to = v; } }
    };
    let or = |a: String, b: String| if a.is_empty() { b } else { a };

    if let Some(v) = read("fabric.mod.json").and_then(|t| json(&t)) {
        d.loaders.push("fabric".into());
        fill(&mut d, or(field(&v["name"]), field(&v["id"])), field(&v["version"]), field(&v["description"]));
        let mc = &v["depends"]["minecraft"];
        if !mc.is_null() { found.push(targets(releases, |r| json_match(mc, r))); }
    }
    if let Some(v) = read("quilt.mod.json").and_then(|t| json(&t)) {
        d.loaders.push("quilt".into());
        let q = &v["quilt_loader"];
        fill(&mut d, or(field(&q["metadata"]["name"]), field(&q["id"])), field(&q["version"]), field(&q["metadata"]["description"]));
        let mc = q["depends"].as_array().into_iter().flatten().find(|x| x["id"] == "minecraft").map(|x| &x["versions"]);
        if let Some(mc) = mc.filter(|m| !m.is_null()) { found.push(targets(releases, |r| json_match(mc, r))); }
    }
    let jar_version = read("META-INF/MANIFEST.MF")
        .and_then(|m| m.lines().find_map(|l| l.strip_prefix("Implementation-Version:").map(|v| v.trim().to_string()))).unwrap_or_default();
    let mut forge_like = false;
    for (file, neo_file) in [("META-INF/mods.toml", false), ("META-INF/neoforge.mods.toml", true)] {
        let Some(text) = read(file) else { continue };
        forge_like = true;
        let tables = toml_tables(&text);
        let get = |t: &[(String, String)], k: &str| t.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).filter(|v| !v.contains("${")).unwrap_or_default();
        let deps: Vec<_> = tables.iter().filter(|(h, _)| h.starts_with("[[dependencies")).map(|(_, t)| t).collect();
        let needs = |id: &str| deps.iter().any(|t| get(t, "modId") == id);
        // NeoForge for 1.20.2-1.20.4 still used mods.toml
        if !neo_file && (needs("forge") || !needs("neoforge")) { d.loaders.push("forge".into()); }
        if neo_file || needs("neoforge") { d.loaders.push("neoforge".into()); }
        if let Some((_, m)) = tables.iter().find(|(h, _)| h == "[[mods]]") {
            let version = or(get(m, "version"), jar_version.clone());
            fill(&mut d, or(get(m, "displayName"), get(m, "modId")), version, get(m, "description"));
        }
        if let Some(t) = deps.iter().find(|t| get(t, "modId") == "minecraft") {
            let range = get(t, "versionRange");
            if !range.is_empty() { found.push(targets(releases, |r| maven_match(&range, r))); }
        }
    }
    if !forge_like {
        if let Some(v) = read("mcmod.info").and_then(|t| json(&t)) {
            let m = if v["modList"].is_array() { &v["modList"][0] } else { &v[0] };
            d.loaders.push("forge".into());
            fill(&mut d, or(field(&m["name"]), field(&m["modid"])), field(&m["version"]), field(&m["description"]));
            let mc = field(&m["mcversion"]);
            if !mc.is_empty() { found.push(targets(releases, |r| maven_match(&mc, r))); }
        }
    }
    d.loaders.sort_by_key(|l| LOADERS.iter().position(|x| x == l));
    d.loaders.dedup();

    // "1.20 or newer" says little about newer versions: prefer an exact range of another loader's
    // file, then the version in the file name, and only then everything the range allows
    let closed: Vec<String> = found.iter().filter(|t| !t.open).flat_map(|t| t.versions.clone()).collect();
    let open: Vec<String> = found.iter().filter(|t| t.open).flat_map(|t| t.versions.clone()).collect();
    if !closed.is_empty() { d.mc_versions = closed; }
    else if !open.is_empty() {
        let named: Vec<String> = versions_in_name(stem, &d.version, releases).into_iter().filter(|v| open.contains(v)).collect();
        if named.is_empty() {
            d.notes.push("The mod says it works on this version \"or newer\". Remove the versions you have not tested.".into());
            d.mc_versions = open;
        } else {
            d.notes.push("The mod also allows newer versions. Add the ones it works on.".into());
            d.mc_versions = named;
        }
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn rel() -> Vec<String> { releases_or_builtin(&[]) }

    fn make(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("stclient-detect-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let mut z = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for (n, t) in files {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(t.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        path
    }
    fn run(name: &str, files: &[(&str, &str)]) -> Detected {
        let p = make(name, files);
        let d = detect(&p, &[]).unwrap();
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
        d
    }
    fn fabric(range: &str) -> Vec<String> { targets(&rel(), |r| predicate(range, r)).versions }
    fn maven(range: &str) -> Vec<String> { targets(&rel(), |r| maven_match(range, r)).versions }

    #[test]
    fn fabric_ranges() {
        assert_eq!(fabric("1.20.1"), ["1.20.1"]);
        assert_eq!(fabric("~1.20.4"), ["1.20.6", "1.20.5", "1.20.4"]);
        assert_eq!(fabric(">=1.21 <1.21.2"), ["1.21.1", "1.21"]);
        assert_eq!(fabric(">=1.21- <1.21.2-"), ["1.21.1", "1.21"], "pre-release bounds");
        assert_eq!(fabric(">1.21.10-rc.1 <=1.21.11"), ["1.21.11", "1.21.10"]);
        assert_eq!(fabric("1.19.x"), ["1.19.4", "1.19.3", "1.19.2", "1.19.1", "1.19"]);
        assert_eq!(fabric("~26.1"), ["26.1.2", "26.1.1", "26.1"]);
        assert_eq!(fabric("*").len(), rel().len());
        assert!(fabric("nonsense").is_empty());
        assert!(targets(&rel(), |r| predicate(">=1.20", r)).open);
        assert!(!targets(&rel(), |r| predicate("~1.20", r)).open);
    }

    #[test]
    fn maven_ranges() {
        assert_eq!(maven("[1.20.1]"), ["1.20.1"]);
        assert_eq!(maven("1.20.1"), ["1.20.1"]);
        assert_eq!(maven("[1.20,1.20.2)"), ["1.20.1", "1.20"]);
        assert_eq!(maven("(1.20,1.20.2]"), ["1.20.2", "1.20.1"]);
        assert_eq!(maven("[1.18.2],[1.21,1.21.1]"), ["1.21.1", "1.21", "1.18.2"]);
        assert!(targets(&rel(), |r| maven_match("[1.20.1,)", r)).open);
        assert!(maven("[1.20").is_empty(), "broken range");
    }

    #[test]
    fn fabric_mod() {
        let d = run("sodium.jar", &[("fabric.mod.json", r#"{"schemaVersion":1,"id":"sodium","name":"Sodium","version":"0.6.0+mc1.21.1","description":"Fast rendering","depends":{"minecraft":["1.21","1.21.1"],"fabricloader":">=0.16"}}"#)]);
        assert_eq!((d.kind.as_str(), d.title.as_str(), d.version.as_str(), d.description.as_str()), ("mod", "Sodium", "0.6.0+mc1.21.1", "Fast rendering"));
        assert_eq!(d.mc_versions, ["1.21.1", "1.21"]);
        assert_eq!(d.loaders, ["fabric"]);
        assert!(d.notes.is_empty(), "{:?}", d.notes);
    }

    #[test]
    fn quilt_mod_with_nested_ranges() {
        let d = run("q.jar", &[("quilt.mod.json", r#"{"quilt_loader":{"id":"q","version":"2.0","metadata":{"name":"Quilty","description":"d"},"depends":["quilt_base",{"id":"minecraft","versions":{"any":["1.19.2",{"all":[">=1.20","<1.20.2"]}]}}]}}"#)]);
        assert_eq!((d.title.as_str(), d.version.as_str()), ("Quilty", "2.0"));
        assert_eq!(d.mc_versions, ["1.20.1", "1.20", "1.19.2"]);
        assert_eq!(d.loaders, ["quilt"]);
    }

    const TOML: &str = "modLoader=\"javafml\" # comment\n[[mods]] #first\nmodId=\"cool\"\nversion=\"${file.jarVersion}\"\ndisplayName=\"Cool \\\"Mod\\\"\"\ndescription='''\nLine one = yes\n[not a table]\n'''\n[[mods]]\nmodId=\"second\"\ndisplayName=\"Second\"\n";

    #[test]
    fn forge_and_neoforge_mods() {
        let forge = format!("{TOML}[[dependencies.cool]]\nmodId=\"forge\"\nversionRange=\"[47,)\"\n[[dependencies.cool]]\n  modId = \"minecraft\"\n  versionRange = \"[1.20,1.21)\" # mc\n");
        let d = run("cool.jar", &[("META-INF/mods.toml", &forge), ("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\nImplementation-Version: 3.1\r\n")]);
        assert_eq!((d.title.as_str(), d.version.as_str(), d.description.as_str()), ("Cool \"Mod\"", "3.1", "Line one = yes\n[not a table]"));
        assert_eq!(d.loaders, ["forge"]);
        assert_eq!(d.mc_versions, ["1.20.6", "1.20.5", "1.20.4", "1.20.3", "1.20.2", "1.20.1", "1.20"]);

        let neo = format!("{TOML}[[dependencies.cool]]\nmodId=\"neoforge\"\n[[dependencies.cool]]\nmodId=\"minecraft\"\nversionRange=\"[1.21.1]\"\n");
        assert_eq!(run("cool.jar", &[("META-INF/neoforge.mods.toml", &neo)]).loaders, ["neoforge"]);
        assert_eq!(run("cool.jar", &[("META-INF/mods.toml", &neo)]).loaders, ["neoforge"], "NeoForge before 1.20.5 used mods.toml");
        // one jar for every loader
        let d = run("cool.jar", &[("META-INF/neoforge.mods.toml", &neo), ("META-INF/mods.toml", &forge), ("fabric.mod.json", r#"{"id":"cool","name":"Cool","version":"3","depends":{"minecraft":">=1.21"}}"#)]);
        assert_eq!(d.loaders, ["fabric", "forge", "neoforge"]);
        assert_eq!(d.mc_versions[0], "1.21.1", "exact ranges win over 'or newer'");
        assert_eq!(d.mc_versions.len(), 8);
    }

    #[test]
    fn old_forge_mod() {
        let d = run("old.jar", &[("mcmod.info", "[{\"modid\":\"old\",\"name\":\"Old\",\"version\":\"1\",\"mcversion\":\"1.12.2\",\"description\":\"raw\nbreak\"}]")]);
        assert_eq!((d.title.as_str(), d.description.as_str()), ("Old", "raw break"));
        assert_eq!((d.loaders, d.mc_versions), (vec!["forge".to_string()], vec!["1.12.2".to_string()]));
    }

    #[test]
    fn open_ended_ranges() {
        let meta = r#"{"id":"m","name":"Mod","version":"1.8","depends":{"minecraft":">=1.21.10"}}"#;
        let d = run("mod-1.8.jar", &[("fabric.mod.json", meta)]);
        assert_eq!(d.mc_versions.first().unwrap(), "26.4.1");
        assert_eq!(d.mc_versions.last().unwrap(), "1.21.10");
        assert_eq!(d.notes.len(), 1);
        assert_eq!(run("mod-1.8-mc1.21.11.jar", &[("fabric.mod.json", meta)]).mc_versions, ["1.21.11"], "the file name is more exact");
        // no Minecraft dependency: the mod's own version is not mistaken for Minecraft's
        let d = run("mod-1.8.jar", &[("fabric.mod.json", r#"{"id":"m","name":"Mod","version":"1.8"}"#)]);
        assert!(d.mc_versions.is_empty());
        let d = run("kotlin-1.14.4+kotlin.2.5.0.jar", &[("fabric.mod.json", r#"{"id":"k","name":"Kotlin","version":"1.14.4+kotlin.2.5.0"}"#)]);
        assert!(d.mc_versions.is_empty(), "{:?}", d.mc_versions);
    }

    #[test]
    fn resource_packs() {
        let pack = |meta: &str| run("Faithful_32x - 1.20.1.zip", &[("pack.mcmeta", meta), ("assets/minecraft/x.png", "")]);
        let d = pack(r#"{"pack":{"pack_format":15,"description":[{"text":"§aNice "},"pack"]}}"#);
        assert_eq!((d.kind.as_str(), d.title.as_str(), d.version.as_str(), d.description.as_str()), ("resourcepack", "Faithful 32x", "1.0.0", "Nice pack"));
        assert_eq!(d.mc_versions, ["1.20.1", "1.20"]);
        assert!(d.loaders.is_empty());
        assert_eq!(pack(r#"{"pack":{"pack_format":15,"supported_formats":[15,22]}}"#).mc_versions, ["1.20.4", "1.20.3", "1.20.2", "1.20.1", "1.20"]);
        assert_eq!(pack(r#"{"pack":{"pack_format":34,"supported_formats":{"min_inclusive":32,"max_inclusive":34}}}"#).mc_versions.len(), 4);
        assert_eq!(pack(r#"{"pack":{"min_format":[69,0],"max_format":97}}"#).mc_versions, ["26.3", "26.2", "26.1.2", "26.1.1", "26.1", "1.21.11", "1.21.10", "1.21.9"]);
    }

    #[test]
    fn shaders_and_unknown_files() {
        let d = run("BSL_v8.2.09.zip", &[("shaders/final.fsh", "")]);
        assert_eq!((d.kind.as_str(), d.title.as_str(), d.version.as_str()), ("shader", "BSL", "8.2.09"));
        assert!(d.mc_versions.is_empty() && !d.notes.is_empty());
        let d = run("thing.zip", &[("Thing/pack.mcmeta", "{}")]);
        assert_eq!(d.kind, "resourcepack");
        assert!(d.notes[0].contains("another folder"));
        assert_eq!(run("notes.zip", &[("readme.txt", "x")]).kind, "");
        let p = make("bad.jar", &[]);
        std::fs::write(&p, "not a zip").unwrap();
        assert!(detect(&p, &[]).is_err());
    }

    #[test]
    fn modpacks() {
        let d = run("p.mrpack", &[("modrinth.index.json", r#"{"game":"minecraft","name":"Pack","versionId":"4.2","summary":"s","dependencies":{"minecraft":"1.21.4","fabric-loader":"0.16"}}"#)]);
        assert_eq!((d.kind.as_str(), d.title.as_str(), d.version.as_str(), d.description.as_str()), ("modpack", "Pack", "4.2", "s"));
        assert_eq!((d.mc_versions, d.loaders), (vec!["1.21.4".to_string()], vec!["fabric".to_string()]));
        let d = run("p.zip", &[("manifest.json", r#"{"manifestType":"minecraftModpack","name":"CF","version":"1","minecraft":{"version":"1.20.1","modLoaders":[{"id":"neoforge-47.1.0","primary":true}]}}"#)]);
        assert_eq!((d.kind.as_str(), d.title.as_str()), ("modpack", "CF"));
        assert_eq!((d.mc_versions, d.loaders), (vec!["1.20.1".to_string()], vec!["neoforge".to_string()]));
    }

    #[test]
    fn typed_versions() {
        let p = |t: &str| parse_versions(t, &rel());
        assert_eq!(p("1.20, 1.21").unwrap(), ["1.21", "1.20"]);
        assert_eq!(p("1.20-1.20.2").unwrap(), ["1.20.2", "1.20.1", "1.20"]);
        assert_eq!(p("1.18.x").unwrap(), ["1.18.2", "1.18.1", "1.18"]);
        assert_eq!(p("25w14a, 1.21.11-pre1").unwrap().len(), 2);
        assert!(p("1.201").is_err());
        assert!(p("hello").is_err());
    }
}
