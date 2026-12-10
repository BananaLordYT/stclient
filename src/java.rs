use crate::paths::Paths;
use std::path::PathBuf;
use std::process::Command;

pub struct JavaInstall {
    pub path: PathBuf,
    pub major: u32,
}

const EXE: &str = if cfg!(windows) { "java.exe" } else { "java" };

fn probe(path: &PathBuf) -> Option<u32> {
    let out = Command::new(path).arg("-version").output().ok()?;
    let s = String::from_utf8_lossy(&out.stderr).into_owned();
    let v = s.split('"').nth(1)?;
    let mut parts = v.split(|c| matches!(c, '.' | '_' | '-' | '+'));
    let first: u32 = parts.next()?.parse().ok()?;
    if first == 1 { parts.next()?.parse().ok() } else { Some(first) } // "1.8.0" -> 8
}

fn candidates(paths: &Paths) -> Vec<PathBuf> {
    let mut c: Vec<PathBuf> = vec![PathBuf::from(EXE)]; // whatever is on PATH
    if let Ok(h) = std::env::var("JAVA_HOME") { c.push(PathBuf::from(h).join("bin").join(EXE)); }
    let mut roots: Vec<(PathBuf, Vec<&str>)> = vec![
        (paths.java(), vec!["bin"]),
        (PathBuf::from("/usr/lib/jvm"), vec!["bin"]),
        (PathBuf::from("/Library/Java/JavaVirtualMachines"), vec!["Contents", "Home", "bin"]),
    ];
    for r in ["Java", "Eclipse Adoptium", "Microsoft", "Zulu", "BellSoft"] {
        roots.push((PathBuf::from(r"C:\Program Files").join(r), vec!["bin"]));
    }
    for (root, sub) in roots {
        let Ok(rd) = std::fs::read_dir(&root) else { continue };
        for e in rd.flatten() {
            let mut p = e.path();
            for s in &sub { p = p.join(s); }
            c.push(p.join(EXE));
        }
    }
    c
}

pub fn detect(paths: &Paths) -> Vec<JavaInstall> {
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for c in candidates(paths) {
        if let Some(major) = probe(&c) {
            let key = std::fs::canonicalize(&c).unwrap_or_else(|_| c.clone());
            if seen.insert((key, major)) { out.push(JavaInstall { path: c, major }); }
        }
    }
    out.sort_by_key(|j| j.major);
    out
}

/// Exact major match first, otherwise the smallest newer one.
pub fn pick(installs: &[JavaInstall], required: u32) -> Option<&JavaInstall> {
    installs.iter().find(|j| j.major == required).or_else(|| installs.iter().find(|j| j.major > required))
}
