//! "Jump back in": servers and worlds an instance was recently played on.
//! Servers come from the game's log ("Connecting to host, port"); worlds from saves/*/level.dat.
use crate::{instance::Instance, paths::Paths};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, time::{SystemTime, UNIX_EPOCH}};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Kind { Server, World }

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Entry {
    pub kind: Kind,
    /// host[:port] for servers, folder name under saves/ for worlds.
    pub id: String,
    pub last: u64, // unix seconds
}

impl Entry {
    pub fn label(&self) -> &str { &self.id }
    pub fn quick_play(&self) -> crate::launch::QuickPlay {
        match self.kind {
            Kind::Server => crate::launch::QuickPlay::Server(self.id.clone()),
            Kind::World => crate::launch::QuickPlay::World(self.id.clone()),
        }
    }
    /// world icon.png, if the world has one
    pub fn icon(&self, paths: &Paths, inst: &Instance) -> Option<PathBuf> {
        if self.kind != Kind::World { return None; }
        let p = inst.game_dir(paths).join("saves").join(&self.id).join("icon.png");
        p.exists().then_some(p)
    }
}

/// Watches game output for server connections.
#[derive(Default)]
pub struct Tracker {
    pub servers: Vec<(String, u64)>,
}

impl Tracker {
    pub fn observe(&mut self, line: &str) {
        if let Some(addr) = parse_connect(line) {
            self.servers.retain(|(a, _)| *a != addr);
            self.servers.push((addr, now()));
        }
    }
}

/// "[12:00:00] [Render thread/INFO]: Connecting to mc.example.net, 25565" -> "mc.example.net" (":port" when not 25565)
pub fn parse_connect(line: &str) -> Option<String> {
    let rest = &line[line.find("Connecting to ")? + "Connecting to ".len()..];
    let (host, port) = rest.split_once(',')?;
    let host = host.trim();
    let port: u16 = port.trim().split_whitespace().next()?.parse().ok()?;
    if host.is_empty() || host.contains(' ') { return None; }
    Some(if port == 25565 { host.to_string() } else { format!("{host}:{port}") })
}

fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }
fn file(paths: &Paths, inst: &str) -> PathBuf { Instance::dir(paths, inst).join("recent.json") }

fn load_saved(paths: &Paths, inst: &str) -> Vec<Entry> {
    std::fs::read(file(paths, inst)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Remembers servers seen during a run (worlds are read live from the saves folder).
pub fn record_run(paths: &Paths, inst: &Instance, servers: &[(String, u64)], _started: SystemTime) -> Result<()> {
    if servers.is_empty() { return Ok(()); }
    let mut all = load_saved(paths, &inst.name);
    for (addr, t) in servers {
        all.retain(|e| !(e.kind == Kind::Server && e.id == *addr));
        all.push(Entry { kind: Kind::Server, id: addr.clone(), last: *t });
    }
    all.sort_by(|a, b| b.last.cmp(&a.last));
    all.truncate(30);
    std::fs::write(file(paths, &inst.name), serde_json::to_vec_pretty(&all)?)?;
    Ok(())
}

pub fn forget(paths: &Paths, inst: &str, entry: &Entry) -> Result<()> {
    let mut all = load_saved(paths, inst);
    all.retain(|e| !(e.kind == entry.kind && e.id == entry.id));
    std::fs::write(file(paths, inst), serde_json::to_vec_pretty(&all)?)?;
    Ok(())
}

/// Recent servers and worlds, newest first.
pub fn list(paths: &Paths, inst: &Instance, limit: usize) -> Vec<Entry> {
    let mut out: Vec<Entry> = load_saved(paths, &inst.name).into_iter().filter(|e| e.kind == Kind::Server).collect();
    if let Ok(rd) = std::fs::read_dir(inst.game_dir(paths).join("saves")) {
        for e in rd.flatten() {
            let level = e.path().join("level.dat");
            let Ok(m) = std::fs::metadata(&level) else { continue };
            let t = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
            if let Some(name) = e.file_name().to_str() {
                out.push(Entry { kind: Kind::World, id: name.to_string(), last: t });
            }
        }
    }
    out.sort_by(|a, b| b.last.cmp(&a.last));
    out.truncate(limit);
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn connect_lines() {
        assert_eq!(super::parse_connect("[12:00:01] [Render thread/INFO]: Connecting to mc.hypixel.net, 25565").as_deref(), Some("mc.hypixel.net"));
        assert_eq!(super::parse_connect("[Server Connector #1/INFO]: Connecting to 10.0.0.5, 25570").as_deref(), Some("10.0.0.5:25570"));
        assert_eq!(super::parse_connect("Connecting to the server..."), None);
    }
}
