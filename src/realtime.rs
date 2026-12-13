//! Live updates from Supabase Realtime (Phoenix channels over a WebSocket): new, edited and
//! deleted chat messages, notifications and friendship changes arrive instantly, without polling.
//! Row-level security still applies, so only rows the user may read are delivered.
use crate::community::Community;
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::Message;

/// One database change: table ("messages", ...), event ("INSERT" / "UPDATE" / "DELETE"), new row, old row.
#[derive(Debug, Clone)]
pub struct Change {
    pub table: String,
    pub event: String,
    pub record: Value,
    pub old: Value,
}

const TABLES: [&str; 5] = ["messages", "notifications", "friendships", "conversation_members", "game_presence"];

/// Keeps a live connection open (reconnecting with a fresh token) and calls `on_change` for each change.
/// `on_state(true/false)` reports whether the connection is up. Runs until the task is aborted.
pub async fn run(c: Arc<Mutex<Community>>, on_change: impl Fn(Change) + Send + Sync + 'static, on_state: impl Fn(bool) + Send + Sync + 'static) {
    let mut backoff = 2u64;
    let mut tables: Vec<String> = TABLES.iter().map(|t| t.to_string()).collect();
    loop {
        let auth = c.lock().await.realtime_auth().await;
        let (url, key, token, expires) = match auth {
            Ok(a) => a,
            Err(_) => { tokio::time::sleep(Duration::from_secs(30)).await; continue; }
        };
        let started = std::time::Instant::now();
        let r = session(&url, &key, &token, expires, &tables, &on_change, &on_state).await;
        on_state(false);
        if let Err(e) = r {
            let msg = format!("{e:#}");
            // a table not enabled for Realtime on this server: carry on without it
            if let Some(t) = tables.iter().find(|t| msg.contains(&format!("table: {t},"))).cloned() {
                eprintln!("realtime: {t} is not live on this server; continuing without it");
                tables.retain(|x| *x != t);
                continue;
            }
            eprintln!("realtime: {msg}");
        }
        // a session that lasted a while resets the backoff
        backoff = if started.elapsed() > Duration::from_secs(60) { 2 } else { (backoff * 2).min(60) };
        tokio::time::sleep(Duration::from_secs(backoff)).await;
    }
}

async fn session(url: &str, key: &str, token: &str, expires: u64, tables: &[String], on_change: &(impl Fn(Change) + Send + Sync), on_state: &(impl Fn(bool) + Send + Sync)) -> anyhow::Result<()> {
    let ws_url = format!("{}/realtime/v1/websocket?apikey={key}&vsn=1.0.0", url.replacen("https://", "wss://", 1).replacen("http://", "ws://", 1));
    let (ws, _) = tokio_tungstenite::connect_async(ws_url).await?;
    let (mut tx, mut rx) = ws.split();
    let changes: Vec<Value> = tables.iter().map(|t| json!({"event": "*", "schema": "public", "table": t})).collect();
    let join = json!({
        "topic": "realtime:stclient", "event": "phx_join", "ref": "1", "join_ref": "1",
        "payload": {"config": {"broadcast": {"self": false}, "presence": {"key": ""}, "postgres_changes": changes}, "access_token": token},
    });
    tx.send(Message::Text(join.to_string())).await?;
    let mut beat = tokio::time::interval(Duration::from_secs(25));
    let mut n = 2u64;
    // reconnect a minute before the token expires so the next session gets a fresh one
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let life = Duration::from_secs(expires.saturating_sub(now).saturating_sub(60).max(120));
    let deadline = tokio::time::sleep(life);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = &mut deadline => return Ok(()),
            _ = beat.tick() => {
                n += 1;
                tx.send(Message::Text(json!({"topic": "phoenix", "event": "heartbeat", "payload": {}, "ref": n.to_string()}).to_string())).await?;
            }
            m = rx.next() => {
                let Some(m) = m else { anyhow::bail!("connection closed") };
                let text = match m? { Message::Text(t) => t, Message::Close(_) => anyhow::bail!("server closed the connection"), _ => continue };
                let v: Value = match serde_json::from_str(&text) { Ok(v) => v, Err(_) => continue };
                match v["event"].as_str() {
                    Some("phx_reply") if v["ref"] == "1" => {
                        if v["payload"]["status"] == "ok" { on_state(true); } else { anyhow::bail!("join refused: {}", v["payload"]["response"]); }
                    }
                    Some("postgres_changes") => {
                        let d = &v["payload"]["data"];
                        on_change(Change {
                            table: d["table"].as_str().unwrap_or("").to_string(),
                            event: d["type"].as_str().unwrap_or("").to_string(),
                            record: d["record"].clone(),
                            old: d["old_record"].clone(),
                        });
                    }
                    Some("phx_error") | Some("phx_close") => anyhow::bail!("channel closed"),
                    Some("system") if v["payload"]["status"] == "error" => anyhow::bail!("realtime error: {}", v["payload"]["message"]),
                    _ => {}
                }
            }
        }
    }
}
