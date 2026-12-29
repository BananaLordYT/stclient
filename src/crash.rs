//! Works out why the game crashed, so the launcher can show a helpful crash screen
//! (e.g. "Sodium Extra needs Sodium" with a button to install it).
use crate::mods::{Kind, Project, Source};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct MissingDep {
    /// Mod that needs the dependency.
    pub needed_by: String,
    pub needed_by_id: String,
    /// Mod id of the missing dependency (fabric.mod.json / mods.toml id).
    pub dep_id: String,
    pub dep_name: String,
    /// "any version", "version 0.5.4 or later", "[9,)" ...
    pub version: String,
}

#[derive(Clone, Debug, Default)]
pub struct CrashInfo {
    pub title: String,
    pub detail: String,
    pub missing: Vec<MissingDep>,
}

fn between<'a>(s: &'a str, a: &str, b: &str) -> Option<(&'a str, &'a str)> {
    let i = s.find(a)? + a.len();
    let j = s[i..].find(b)? + i;
    Some((&s[i..j], &s[j + b.len()..]))
}

/// "'Sodium' (sodium)" / "mod 'sodium'" / "fabric-api" -> (id, name)
fn dep_ref(s: &str) -> (String, String) {
    let s = s.trim().trim_start_matches("mod ").trim();
    if let Some((name, rest)) = between(s, "'", "'") {
        if let Some((id, _)) = between(rest, "(", ")") { return (id.to_string(), name.to_string()); }
        return (name.to_string(), name.to_string());
    }
    let id = s.split_whitespace().next().unwrap_or(s).trim_matches(|c| c == '\'' || c == ',').to_string();
    (id.clone(), id)
}

fn parse_fabric(line: &str) -> Option<MissingDep> {
    // Mod 'Iris' (iris) 1.6.11 requires version 0.5.4 or later of mod 'Sodium' (sodium), which is missing!
    if !line.contains("which is missing") { return None; }
    let (name, rest) = between(line, "Mod '", "'")?;
    let (id, rest) = between(rest, "(", ")")?;
    let req = &rest[rest.find(" requires ")? + " requires ".len()..];
    let req = &req[..req.find(", which is missing")?];
    let (version, dep) = match req.rfind(" of ") {
        Some(i) => (req[..i].trim().to_string(), &req[i + 4..]),
        None => ("any version".to_string(), req),
    };
    let (dep_id, dep_name) = dep_ref(dep);
    Some(MissingDep { needed_by: name.into(), needed_by_id: id.into(), dep_id, dep_name, version })
}

fn parse_forge(line: &str) -> Option<MissingDep> {
    // Mod ID: 'architectury', Requested by: 'rei', Expected range: '[9,)', Actual version: '[MISSING]'
    let (dep, rest) = between(line, "Mod ID: '", "'")?;
    let (by, rest) = between(rest, "Requested by: '", "'")?;
    let version = between(rest, "Expected range: '", "'").map(|x| x.0.to_string()).unwrap_or_else(|| "any version".into());
    if !line.contains("MISSING") && !line.contains("Actual version: '[MISSING]'") && line.contains("Actual version:") { return None; }
    Some(MissingDep { needed_by: by.into(), needed_by_id: by.into(), dep_id: dep.into(), dep_name: dep.into(), version })
}

/// Looks at the game output (and the crash report text, if one was written).
pub fn analyze(lines: &[String], report: Option<&str>, exit_code: Option<i32>) -> CrashInfo {
    let mut missing: Vec<MissingDep> = vec![];
    let all = lines.iter().map(String::as_str).chain(report.into_iter().flat_map(|r| r.lines()));
    let mut oom = false;
    let mut java_old: Option<String> = None;
    let mut first_error: Option<String> = None;
    let mut description: Option<String> = None;
    for l in all {
        if let Some(m) = parse_fabric(l).or_else(|| parse_forge(l)) {
            if !missing.iter().any(|x| x.dep_id == m.dep_id && x.needed_by_id == m.needed_by_id) { missing.push(m); }
        }
        if l.contains("java.lang.OutOfMemoryError") { oom = true; }
        if l.contains("UnsupportedClassVersionError") && java_old.is_none() { java_old = Some(l.trim().to_string()); }
        if let Some(d) = l.strip_prefix("Description: ") { description.get_or_insert(d.trim().to_string()); }
        if first_error.is_none() && (l.contains("Exception") || l.contains("/ERROR]") || l.contains("Error:")) && !l.contains("WARN") {
            first_error = Some(l.trim().chars().take(300).collect());
        }
    }
    let (title, detail) = if !missing.is_empty() {
        let n = missing.len();
        (if n == 1 { "A mod is missing a dependency".to_string() } else { format!("{n} mods are missing dependencies") },
         "Install what's missing below, then play again.".to_string())
    } else if oom {
        ("Minecraft ran out of memory".into(), "Give the instance more RAM in its Settings tab (Maximum memory), or remove some heavy mods.".into())
    } else if let Some(l) = java_old {
        ("Wrong Java version".into(), format!("A mod or Minecraft needs a newer Java. Pick another Java in Settings → Java or the instance settings.\n{l}"))
    } else {
        let d = description.or(first_error).unwrap_or_else(|| match exit_code {
            Some(c) => format!("The game exited with code {c}."),
            None => "The game stopped unexpectedly.".into(),
        });
        ("Minecraft crashed".into(), d)
    };
    CrashInfo { title, detail, missing }
}

/// Finds a mod on Modrinth by its mod id (project slugs usually match), else by searching.
pub async fn find_project(http: &reqwest::Client, mod_id: &str, name: &str, mc: Option<&str>, loader: Option<&str>) -> Option<Project> {
    let alias = match mod_id {
        "fabric" | "fabric-api-base" => "fabric-api",
        "cloth_config" | "cloth-config2" => "cloth-config",
        "architectury" => "architectury-api",
        "geckolib3" | "geckolib" => "geckolib",
        "yet_another_config_lib_v3" | "yet-another-config-lib" => "yacl",
        "owo" => "owo-lib",
        "fabric_language_kotlin" => "fabric-language-kotlin",
        x => x,
    };
    let base = "https://api.modrinth.com/v2";
    if let Ok(r) = http.get(format!("{base}/project/{alias}")).send().await {
        if r.status().is_success() {
            if let Ok(v) = r.json::<Value>().await { return Some(to_project(&v, true)); }
        }
    }
    let mut facets = vec![vec!["project_type:mod".to_string()]];
    if let Some(m) = mc { facets.push(vec![format!("versions:{m}")]); }
    if let Some(l) = loader { facets.push(vec![format!("categories:{l}")]); }
    let q = if name.is_empty() { mod_id } else { name };
    let v: Value = http.get(format!("{base}/search"))
        .query(&[("query", q.to_string()), ("limit", "1".into()), ("facets", serde_json::to_string(&facets).ok()?)])
        .send().await.ok()?.json().await.ok()?;
    v["hits"].get(0).map(|h| to_project(h, false))
}

fn to_project(v: &Value, full: bool) -> Project {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let strs = |k: &str| v[k].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect::<Vec<_>>();
    Project {
        source: Source::Modrinth,
        id: if full { s("id") } else { s("project_id") },
        title: s("title"),
        description: s("description"),
        author: s("author"),
        downloads: v["downloads"].as_u64().unwrap_or(0),
        url: format!("https://modrinth.com/mod/{}", s("slug")),
        icon_url: v["icon_url"].as_str().filter(|x| !x.is_empty()).map(String::from),
        categories: strs("categories"),
        game_versions: strs(if full { "game_versions" } else { "versions" }),
        loaders: strs("loaders"),
        also: vec![],
    }
}

/// Kind is always Mod for dependencies.
pub const DEP_KIND: Kind = Kind::Mod;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fabric_lines() {
        let a = parse_fabric("\t - Mod 'Iris' (iris) 1.6.11 requires version 0.5.4 or later of mod 'Sodium' (sodium), which is missing!").unwrap();
        assert_eq!((a.needed_by.as_str(), a.dep_id.as_str(), a.dep_name.as_str()), ("Iris", "sodium", "Sodium"));
        assert_eq!(a.version, "version 0.5.4 or later");
        let b = parse_fabric(" - Mod 'Sodium Extra' (sodium-extra) 0.5.1 requires any version of fabric-api, which is missing!").unwrap();
        assert_eq!((b.dep_id.as_str(), b.version.as_str()), ("fabric-api", "any version"));
        let c = parse_fabric("Mod 'X' (x) 1.0 requires any version of mod 'cloth-config2', which is missing!").unwrap();
        assert_eq!(c.dep_id, "cloth-config2");
    }
    #[test]
    fn forge_line() {
        let a = parse_forge("\tMod ID: 'architectury', Requested by: 'rei', Expected range: '[9,)', Actual version: '[MISSING]'").unwrap();
        assert_eq!((a.dep_id.as_str(), a.needed_by.as_str(), a.version.as_str()), ("architectury", "rei", "[9,)"));
    }
    #[test]
    fn summary() {
        let lines = vec!["Exception in thread \"main\" java.lang.OutOfMemoryError: Java heap space".to_string()];
        assert!(analyze(&lines, None, Some(1)).title.contains("memory"));
    }
}
