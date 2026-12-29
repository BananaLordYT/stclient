//! Discord Rich Presence over Discord's local IPC socket (no Discord SDK needed).
//! Linux/macOS: $XDG_RUNTIME_DIR (or /tmp)/discord-ipc-N, also inside Flatpak/Snap folders.
//! Windows: the named pipe \\.\pipe\discord-ipc-N.
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::io::{Read, Write};

/// The Discord application ("STClient") whose name and logo appear in the status.
/// Overridable with {"discord_app_id": "..."} in config.json.
pub const DEFAULT_APP_ID: &str = "1587571619075981517";

/// The logo in the status, loaded by Discord itself, so nothing has to be uploaded to the application.
const LOGO: &str = "https://stclient.run.place/stclient.png";

/// Discord refuses the whole status when a text is longer than 128 characters.
fn clip(s: &str) -> String {
    if s.chars().count() <= 128 { s.to_string() } else { s.chars().take(127).chain(['…']).collect() }
}

pub fn app_id(paths: &crate::paths::Paths) -> Option<String> {
    let cfg: Value = std::fs::read(paths.root.join("config.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    cfg["discord_app_id"].as_str().map(String::from).or_else(|| Some(DEFAULT_APP_ID.to_string()))
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Activity {
    pub details: String,
    pub state: String,
    pub start: Option<u64>, // unix seconds
    pub large_text: String,
    pub small_text: Option<String>,
}

trait Pipe: Read + Write + Send {}
impl<T: Read + Write + Send> Pipe for T {}

pub struct Client {
    pipe: Box<dyn Pipe>,
    nonce: u64,
}

fn frame(op: u32, v: &Value) -> Vec<u8> {
    let body = v.to_string().into_bytes();
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&op.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

#[cfg(unix)]
fn open() -> Result<Box<dyn Pipe>> {
    let mut dirs: Vec<std::path::PathBuf> = vec![];
    for var in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
        if let Some(d) = std::env::var_os(var) { dirs.push(d.into()); }
    }
    dirs.push("/tmp".into());
    let mut all = vec![];
    for d in dirs {
        all.push(d.clone());
        all.push(d.join("app/com.discordapp.Discord"));
        all.push(d.join("snap.discord"));
        all.push(d.join(".flatpak/dev.vencord.Vesktop/xdg-run"));
    }
    for d in all {
        for i in 0..10 {
            if let Ok(s) = std::os::unix::net::UnixStream::connect(d.join(format!("discord-ipc-{i}"))) {
                s.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
                return Ok(Box::new(s));
            }
        }
    }
    bail!("Discord is not running")
}

#[cfg(windows)]
fn open() -> Result<Box<dyn Pipe>> {
    for i in 0..10 {
        if let Ok(f) = std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{i}")) {
            return Ok(Box::new(f));
        }
    }
    bail!("Discord is not running")
}

impl Client {
    pub fn connect(app_id: &str) -> Result<Self> {
        let mut c = Client { pipe: open()?, nonce: 0 };
        c.pipe.write_all(&frame(0, &json!({"v": 1, "client_id": app_id})))?;
        let ready = c.read()?;
        if ready["evt"] != "READY" { bail!("Discord refused the connection: {ready}"); }
        Ok(c)
    }

    fn read(&mut self) -> Result<Value> {
        let mut head = [0u8; 8];
        self.pipe.read_exact(&mut head).context("Discord closed the connection")?;
        let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        if len > 1 << 20 { bail!("bad frame from Discord"); }
        let mut body = vec![0u8; len];
        self.pipe.read_exact(&mut body)?;
        Ok(serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    /// Sets (Some) or clears (None) the status.
    pub fn set(&mut self, a: Option<&Activity>) -> Result<()> {
        self.nonce += 1;
        let activity = a.map(|a| {
            let mut v = json!({
                "details": clip(&a.details),
                "assets": {"large_image": LOGO, "large_text": clip(&a.large_text)},
                "instance": false,
            });
            if !a.state.is_empty() { v["state"] = json!(clip(&a.state)); }
            if let Some(t) = a.start { v["timestamps"] = json!({"start": t}); }
            if let Some(s) = &a.small_text { v["assets"]["small_image"] = json!("minecraft"); v["assets"]["small_text"] = json!(clip(s)); }
            v
        });
        let msg = json!({"cmd": "SET_ACTIVITY", "args": {"pid": std::process::id(), "activity": activity}, "nonce": self.nonce.to_string()});
        self.pipe.write_all(&frame(1, &msg))?;
        let r = self.read()?;
        if r["evt"] == "ERROR" { bail!("Discord: {}", r["data"]["message"]); }
        Ok(())
    }
}

/// Background worker: keeps Discord's status in line with the latest wanted activity,
/// reconnecting when Discord starts later or restarts.
pub fn spawn(app_id: String) -> std::sync::mpsc::Sender<Option<Activity>> {
    let (tx, rx) = std::sync::mpsc::channel::<Option<Activity>>();
    std::thread::spawn(move || {
        let mut client: Option<Client> = None;
        let mut want: Option<Activity> = None;
        let mut shown: Option<Option<Activity>> = None;
        loop {
            match rx.recv_timeout(std::time::Duration::from_secs(15)) {
                Ok(a) => want = a,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => { if let Some(c) = client.as_mut() { let _ = c.set(None); } return; }
            }
            while let Ok(a) = rx.try_recv() { want = a; }
            if shown.as_ref() == Some(&want) && client.is_some() { continue; }
            if client.is_none() {
                if want.is_none() { shown = Some(None); continue; }
                client = Client::connect(&app_id).ok();
            }
            if let Some(c) = client.as_mut() {
                match c.set(want.as_ref()) {
                    Ok(()) => shown = Some(want.clone()),
                    Err(e) => { eprintln!("discord: {e:#}"); client = None; shown = None; }
                }
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_texts_fit_discords_limit() {
        assert_eq!(clip("Playing Test"), "Playing Test");
        let long = clip(&"é".repeat(300));
        assert_eq!(long.chars().count(), 128);
        assert!(long.ends_with('…'));
    }

    /// Shows a status for 20 seconds: STCLIENT_TEST_DISCORD=<application id> cargo test --lib live_discord -- --ignored
    #[test]
    #[ignore]
    fn live_discord() {
        let id = std::env::var("STCLIENT_TEST_DISCORD").unwrap();
        let mut c = Client::connect(&id).unwrap();
        c.set(Some(&Activity { details: "Playing a test".into(), state: "Minecraft 1.20.1 · Fabric".into(), start: None,
            large_text: format!("STClient v{}", env!("CARGO_PKG_VERSION")), small_text: Some("Minecraft 1.20.1".into()) })).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(20));
        c.set(None).unwrap();
    }
}
