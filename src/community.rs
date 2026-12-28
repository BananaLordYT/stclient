//! STClient community client: Supabase Auth + PostgREST + Storage.
//! Uses only the publishable key; Row Level Security (supabase/schema.sql) enforces every rule.
use crate::paths::Paths;
use anyhow::{bail, Context, Result};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{path::Path, time::{SystemTime, UNIX_EPOCH}};

// Publishable keys are designed to ship in clients. Override with env vars if needed.
const DEFAULT_URL: &str = "https://yfnlozbmbbmiteomvycf.supabase.co";
const DEFAULT_KEY: &str = "sb_publishable_cI843EsjwWlZvj2lhy_jqQ_3yVARrk1";

/// The STClient server (URL, publishable key), as used by Community::new.
pub fn server() -> (String, String) {
    (std::env::var("STCLIENT_SUPABASE_URL").unwrap_or_else(|_| DEFAULT_URL.into()),
     std::env::var("STCLIENT_SUPABASE_KEY").unwrap_or_else(|_| DEFAULT_KEY.into()))
}

#[derive(Serialize, Deserialize, Clone)]
struct Session {
    access_token: String,
    refresh_token: String,
    expires_at: u64,
    user_id: String,
}

pub struct Downloaded {
    pub path: std::path::PathBuf,
    pub kind: String,
    pub title: String,
    pub version: String,
}

pub struct Community {
    url: String,
    key: String,
    http: reqwest::Client,
    session_path: std::path::PathBuf,
    session: Option<Session>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Usernames go into URL filters, so only allow what the database allows.
fn clean_name(n: &str) -> Result<&str> {
    if n.len() >= 3 && n.len() <= 32 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') { Ok(n) } else { bail!("invalid username '{n}'") }
}
fn clean_uuid(u: &str) -> Result<&str> {
    if u.len() == 36 && u.chars().all(|c| c.is_ascii_hexdigit() || c == '-') { Ok(u) } else { bail!("invalid id '{u}'") }
}

impl Community {
    pub fn new(paths: &Paths, http: reqwest::Client) -> Self {
        let session_path = paths.root.join("community_session.json");
        let session = std::fs::read(&session_path).ok().and_then(|b| serde_json::from_slice(&b).ok());
        Self {
            url: std::env::var("STCLIENT_SUPABASE_URL").unwrap_or_else(|_| DEFAULT_URL.into()),
            key: std::env::var("STCLIENT_SUPABASE_KEY").unwrap_or_else(|_| DEFAULT_KEY.into()),
            http,
            session_path,
            session,
        }
    }

    pub fn signed_in(&self) -> bool { self.session.is_some() }

    fn uid(&self) -> Result<String> {
        self.session.as_ref().map(|s| s.user_id.clone()).context("not signed in; run `stclient community login`")
    }

    fn store_session(&mut self, v: &Value) -> Result<()> {
        let s = Session {
            access_token: v["access_token"].as_str().context("no access token in response")?.to_string(),
            refresh_token: v["refresh_token"].as_str().context("no refresh token in response")?.to_string(),
            expires_at: now() + v["expires_in"].as_u64().unwrap_or(3600),
            user_id: v["user"]["id"].as_str().context("no user in response")?.to_string(),
        };
        if let Some(p) = self.session_path.parent() { std::fs::create_dir_all(p)?; }
        std::fs::write(&self.session_path, serde_json::to_vec(&s)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&self.session_path, std::fs::Permissions::from_mode(0o600))?;
        }
        self.session = Some(s);
        Ok(())
    }

    async fn parse(r: reqwest::Response) -> Result<Value> {
        let status = r.status();
        let text = r.text().await?;
        if !status.is_success() {
            let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let m = ["message", "msg", "error_description", "error"].iter().find_map(|k| v[*k].as_str()).unwrap_or(text.as_str());
            bail!("{m} (HTTP {status})");
        }
        if text.is_empty() { Ok(Value::Null) } else { Ok(serde_json::from_str(&text)?) }
    }

    async fn auth_post(&self, path: &str, body: Value) -> Result<Value> {
        let r = self.http.post(format!("{}{path}", self.url)).header("apikey", &self.key).json(&body).send().await?;
        Self::parse(r).await
    }

    async fn ensure_fresh(&mut self) -> Result<()> {
        let Some(s) = self.session.clone() else { return Ok(()) };
        if s.expires_at > now() + 60 { return Ok(()); }
        let v = self.auth_post("/auth/v1/token?grant_type=refresh_token", json!({"refresh_token": s.refresh_token})).await
            .context("session expired; sign in again")?;
        self.store_session(&v)
    }

    /// New-style publishable keys are not JWTs: send them as `apikey` only, and add
    /// `Authorization: Bearer` only when we hold a real user session token.
    async fn req(&mut self, method: Method, path: &str, query: &[(&str, String)], body: Option<Value>, prefer: Option<&str>) -> Result<Value> {
        self.ensure_fresh().await?;
        let mut rb = self.http.request(method, format!("{}{path}", self.url)).header("apikey", &self.key).query(query);
        if let Some(s) = &self.session { rb = rb.bearer_auth(&s.access_token); }
        if let Some(p) = prefer { rb = rb.header("Prefer", p); }
        if let Some(b) = body { rb = rb.json(&b); }
        Self::parse(rb.send().await?).await
    }

    async fn id_of(&mut self, username: &str) -> Result<String> {
        let name = clean_name(username)?;
        let v = self.req(Method::GET, "/rest/v1/profiles", &[("select", "id".into()), ("username", format!("ilike.{name}"))], None, None).await?;
        v[0]["id"].as_str().map(String::from).with_context(|| format!("no user named '{name}'"))
    }

    // ---------- account ----------

    pub fn user_id(&self) -> Result<String> { self.uid() }

    /// For the live (Realtime) connection: project URL, key, a fresh user token and its expiry.
    pub async fn realtime_auth(&mut self) -> Result<(String, String, String, u64)> {
        self.ensure_fresh().await?;
        let s = self.session.as_ref().context("not signed in")?;
        Ok((self.url.clone(), self.key.clone(), s.access_token.clone(), s.expires_at))
    }

    /// A token for the STClient Social mod in a running game: refreshed early so it lasts at least
    /// `min_left` seconds. Only the short-lived access token leaves the launcher, never the refresh token.
    pub async fn game_session(&mut self, min_left: u64) -> Result<(String, u64, String)> {
        let s = self.session.clone().context("not signed in")?;
        if s.expires_at < now() + min_left {
            let v = self.auth_post("/auth/v1/token?grant_type=refresh_token", json!({"refresh_token": s.refresh_token})).await
                .context("session expired; sign in again")?;
            self.store_session(&v)?;
        }
        let s = self.session.as_ref().context("not signed in")?;
        Ok((s.access_token.clone(), s.expires_at, s.user_id.clone()))
    }

    /// Signs in with a Minecraft access token. The server verifies it with Mojang and returns a
    /// one-time token that we exchange for a regular Supabase session.
    pub async fn sign_in_with_minecraft(&mut self, mc_token: &str) -> Result<()> {
        let r = self.http.post(format!("{}/functions/v1/mc-login", self.url)).header("apikey", &self.key).json(&json!({"mc_token": mc_token})).send().await?;
        let v = Self::parse(r).await.context("community login failed (is the mc-login function deployed?)")?;
        let hash = v["token_hash"].as_str().context("no token from server")?;
        let session = self.auth_post("/auth/v1/verify", json!({"type": "magiclink", "token_hash": hash})).await?;
        self.store_session(&session)
    }

    pub async fn sign_out(&mut self) -> Result<()> {
        if self.session.is_some() { let _ = self.req(Method::POST, "/auth/v1/logout", &[], None, None).await; }
        self.session = None;
        let _ = std::fs::remove_file(&self.session_path);
        Ok(())
    }

    pub async fn me(&mut self) -> Result<Value> {
        let uid = self.uid()?;
        let v = self.req(Method::GET, "/rest/v1/profiles", &[("select", "*,role:roles(name,color,permissions)".into()), ("id", format!("eq.{uid}"))], None, None).await?;
        Ok(v[0].clone())
    }

    pub async fn set_status(&mut self, status: &str, activity: Option<&str>) -> Result<()> {
        self.rpc("set_presence", json!({"new_status": status, "new_activity": activity})).await?;
        Ok(())
    }

    /// The server I'm on and my game ("1.21.1 Fabric"), visible to friends only; None clears it.
    pub async fn set_game_presence(&mut self, server: Option<&str>, game: Option<&str>) -> Result<()> {
        self.rpc("set_game_presence", json!({"server": server, "game": game})).await?;
        Ok(())
    }
    /// Game presence of my friends (row-level security returns only friends).
    pub async fn friends_games(&mut self) -> Result<Value> {
        self.req(Method::GET, "/rest/v1/game_presence", &[("select", "user_id,server,game,updated_at".into())], None, None).await
    }
    pub async fn update_profile(&mut self, display_name: Option<&str>, friends_only_messages: Option<bool>) -> Result<()> {
        let uid = self.uid()?;
        let mut patch = serde_json::Map::new();
        if let Some(n) = display_name { patch.insert("display_name".into(), n.into()); }
        if let Some(f) = friends_only_messages { patch.insert("friends_only_messages".into(), f.into()); }
        self.req(Method::PATCH, "/rest/v1/profiles", &[("id", format!("eq.{uid}"))], Some(Value::Object(patch)), None).await?;
        Ok(())
    }

    pub async fn apply_creator(&mut self, message: &str) -> Result<()> {
        let uid = self.uid()?;
        self.req(Method::POST, "/rest/v1/creator_applications", &[], Some(json!({"user_id": uid, "message": message})), None).await?;
        Ok(())
    }

    // ---------- uploads ----------

    pub async fn search_uploads(&mut self, query: &str, kind: Option<&str>) -> Result<Value> {
        let mut q = vec![("select", "*".to_string()), ("order", "downloads.desc".into()), ("limit", "30".into())];
        if !query.is_empty() { q.push(("title", format!("ilike.*{}*", query.replace(['*', '%', ',', '(', ')'], "")))); }
        if let Some(k) = kind { q.push(("kind", format!("eq.{k}"))); }
        self.req(Method::GET, "/rest/v1/uploads_view", &q, None, None).await
    }

    /// Uploads the file to B2 through the storage functions, then records it. Needs creator status.
    pub async fn publish(&mut self, file: &Path, kind: &str, title: &str, description: &str, version: &str, mc_versions: &[String], loaders: &[String]) -> Result<String> {
        let uid = self.uid()?;
        let file_id = self.upload_file(kind, file, json!({})).await?;
        let v = self.req(Method::POST, "/rest/v1/uploads", &[], Some(json!({
            "creator_id": uid, "kind": kind, "title": title, "description": description, "version": version,
            "mc_versions": mc_versions, "loaders": loaders, "file_id": file_id,
        })), Some("return=representation")).await?;
        Ok(v[0]["id"].as_str().unwrap_or("?").to_string())
    }

    /// My own uploads, newest first, including ones staff removed.
    pub async fn my_uploads(&mut self) -> Result<Value> {
        let uid = self.uid()?;
        self.req(Method::GET, "/rest/v1/uploads", &[
            ("select", "id,kind,title,description,version,mc_versions,loaders,downloads,status,created_at".into()),
            ("creator_id", format!("eq.{uid}")), ("order", "created_at.desc".into()), ("limit", "500".into()),
        ], None, None).await
    }
    /// Changes the texts, version, Minecraft versions and loaders of my own upload. The file stays the same.
    pub async fn update_upload(&mut self, id: &str, title: &str, description: &str, version: &str, mc_versions: &[String], loaders: &[String]) -> Result<()> {
        let uid = self.uid()?;
        let v = self.req(Method::PATCH, "/rest/v1/uploads", &[("id", format!("eq.{}", clean_uuid(id)?)), ("creator_id", format!("eq.{uid}")), ("select", "id".into())],
            Some(json!({"title": title, "description": description, "version": version, "mc_versions": mc_versions, "loaders": loaders})),
            Some("return=representation")).await?;
        if v.as_array().map_or(true, |a| a.is_empty()) { bail!("this upload no longer exists, or it is not yours"); }
        Ok(())
    }
    /// Deletes my own upload for everyone; the server then removes its file.
    pub async fn delete_upload(&mut self, id: &str) -> Result<()> {
        let uid = self.uid()?;
        let v = self.req(Method::DELETE, "/rest/v1/uploads", &[("id", format!("eq.{}", clean_uuid(id)?)), ("creator_id", format!("eq.{uid}")), ("select", "id".into())],
            None, Some("return=representation")).await?;
        if v.as_array().map_or(true, |a| a.is_empty()) { bail!("this upload no longer exists, or it is not yours"); }
        Ok(())
    }

    /// Downloads an upload, verifying its SHA-256. `dest_for(kind)` picks the folder. Returns the file and its metadata.
    pub async fn download(&mut self, upload_id: &str, dest_for: impl Fn(&str) -> std::path::PathBuf) -> Result<Downloaded> {
        let id = clean_uuid(upload_id)?;
        let v = self.req(Method::GET, "/rest/v1/uploads_view", &[("select", "file_path,file_id,sha256,kind,title,version".into()), ("id", format!("eq.{id}"))], None, None).await?;
        let row = v.get(0).context("upload not found")?;
        let kind = row["kind"].as_str().unwrap_or("mod").to_string();
        let dir = dest_for(&kind);
        let out = if row["file_id"].is_string() {
            self.download_to(json!({"upload_id": id}), &dir).await?
        } else {
            // legacy entries stored in Supabase Storage before the move to B2
            let path = row["file_path"].as_str().context("no file")?;
            let bytes = self.http.get(format!("{}/storage/v1/object/public/uploads/{path}", self.url)).send().await?.error_for_status()?.bytes().await?;
            if let Some(expected) = row["sha256"].as_str() {
                if hex::encode(Sha256::digest(&bytes)) != expected { bail!("download is corrupted (hash mismatch)"); }
            }
            let name = Path::new(path).file_name().and_then(|n| n.to_str()).context("bad path")?;
            tokio::fs::create_dir_all(&dir).await?;
            let out = dir.join(name);
            tokio::fs::write(&out, &bytes).await?;
            out
        };
        Ok(Downloaded {
            path: out,
            kind,
            title: row["title"].as_str().unwrap_or("").to_string(),
            version: row["version"].as_str().unwrap_or("").to_string(),
        })
    }

    pub async fn like(&mut self, upload_id: &str) -> Result<()> {
        let uid = self.uid()?;
        self.req(Method::POST, "/rest/v1/upload_likes", &[], Some(json!({"upload_id": clean_uuid(upload_id)?, "user_id": uid})), None).await?;
        Ok(())
    }
    /// Likes or unlikes a Library instance ("library") or community upload ("upload"). Returns (liked, total).
    pub async fn like_toggle(&mut self, target_type: &str, id: &str) -> Result<(bool, u64)> {
        let v = self.rpc("like_toggle", json!({"target_type": target_type, "target_id": clean_uuid(id)?})).await?;
        Ok((v["liked"].as_bool().unwrap_or(false), v["likes"].as_u64().unwrap_or(0)))
    }
    /// Ids of the things I liked.
    pub async fn my_likes(&mut self, target_type: &str) -> Result<Vec<String>> {
        let v = self.rpc("my_likes", json!({"target_type": target_type})).await?;
        Ok(v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect())
    }
    pub async fn comment(&mut self, upload_id: &str, body: &str) -> Result<()> {
        let uid = self.uid()?;
        self.req(Method::POST, "/rest/v1/upload_comments", &[], Some(json!({"upload_id": clean_uuid(upload_id)?, "user_id": uid, "body": body})), None).await?;
        Ok(())
    }
    pub async fn rate(&mut self, upload_id: &str, stars: u8) -> Result<()> {
        let uid = self.uid()?;
        self.req(Method::POST, "/rest/v1/upload_ratings", &[("on_conflict", "upload_id,user_id".into())],
            Some(json!({"upload_id": clean_uuid(upload_id)?, "user_id": uid, "stars": stars})), Some("resolution=merge-duplicates")).await?;
        Ok(())
    }

    // ---------- friends ----------

    pub async fn friends(&mut self) -> Result<Value> {
        let uid = self.uid()?;
        self.req(Method::GET, "/rest/v1/friendships", &[
            ("select", "requester,addressee,status,req:profiles!friendships_requester_fkey(id,username,status,activity,last_seen,about,custom_status,avatar_id,created_at),addr:profiles!friendships_addressee_fkey(id,username,status,activity,last_seen,about,custom_status,avatar_id,created_at)".into()),
            ("or", format!("(requester.eq.{uid},addressee.eq.{uid})")),
        ], None, None).await
    }
    pub async fn friend_request(&mut self, username: &str) -> Result<()> {
        let (uid, other) = (self.uid()?, self.id_of(username).await?);
        self.req(Method::POST, "/rest/v1/friendships", &[], Some(json!({"requester": uid, "addressee": other})), None).await?;
        Ok(())
    }
    pub async fn friend_accept(&mut self, username: &str) -> Result<()> {
        let (uid, other) = (self.uid()?, self.id_of(username).await?);
        self.req(Method::PATCH, "/rest/v1/friendships", &[("requester", format!("eq.{other}")), ("addressee", format!("eq.{uid}"))], Some(json!({"status": "accepted"})), None).await?;
        Ok(())
    }
    pub async fn friend_remove(&mut self, username: &str) -> Result<()> {
        let (uid, other) = (self.uid()?, self.id_of(username).await?);
        self.req(Method::DELETE, "/rest/v1/friendships", &[("or", format!("(and(requester.eq.{uid},addressee.eq.{other}),and(requester.eq.{other},addressee.eq.{uid}))"))], None, None).await?;
        Ok(())
    }
    pub async fn block(&mut self, username: &str) -> Result<()> {
        let (uid, other) = (self.uid()?, self.id_of(username).await?);
        self.req(Method::POST, "/rest/v1/blocks", &[], Some(json!({"blocker": uid, "blocked": other})), None).await?;
        Ok(())
    }

    // ---------- messages ----------

    pub async fn send_dm(&mut self, username: &str, text: &str) -> Result<()> {
        let (uid, other) = (self.uid()?, self.id_of(username).await?);
        let cid = self.req(Method::POST, "/rest/v1/rpc/start_dm", &[], Some(json!({"other": other})), None).await?;
        let cid = cid.as_str().context("no conversation id")?.to_string();
        self.req(Method::POST, "/rest/v1/messages", &[], Some(json!({"conversation_id": cid, "sender_id": uid, "body": text})), None).await?;
        Ok(())
    }
    pub async fn inbox(&mut self) -> Result<Value> {
        self.req(Method::GET, "/rest/v1/messages", &[("select", "body,created_at,conversation_id,sender:profiles!messages_sender_id_fkey(username)".into()), ("order", "created_at.desc".into()), ("limit", "30".into())], None, None).await
    }
    pub async fn notifications(&mut self) -> Result<Value> {
        let mut v = self.req(Method::GET, "/rest/v1/notifications", &[("select", "*".into()), ("read", "eq.false".into()), ("order", "created_at.desc".into()), ("limit", "50".into())], None, None).await?;
        let ids: Vec<String> = v.as_array().into_iter().flatten()
            .filter_map(|n| n["data"]["from"].as_str().map(String::from))
            .filter(|u| clean_uuid(u).is_ok())
            .collect::<std::collections::HashSet<_>>().into_iter().collect();
        if !ids.is_empty() {
            let names = self.req(Method::GET, "/rest/v1/profiles", &[("select", "id,username".into()), ("id", format!("in.({})", ids.join(",")))], None, None).await?;
            let map: std::collections::HashMap<String, String> = names.as_array().into_iter().flatten()
                .filter_map(|p| Some((p["id"].as_str()?.to_string(), p["username"].as_str()?.to_string()))).collect();
            for n in v.as_array_mut().into_iter().flatten() {
                if let Some(name) = n["data"]["from"].as_str().and_then(|f| map.get(f)).cloned() { n["from_name"] = name.into(); }
            }
        }
        Ok(v)
    }
    pub async fn mark_all_read(&mut self) -> Result<()> {
        let uid = self.uid()?;
        self.req(Method::PATCH, "/rest/v1/notifications", &[("user_id", format!("eq.{uid}")), ("read", "eq.false".into())], Some(json!({"read": true})), None).await?;
        Ok(())
    }

    // ---------- social extras ----------

    pub async fn blocks(&mut self) -> Result<Value> {
        let uid = self.uid()?;
        self.req(Method::GET, "/rest/v1/blocks", &[("select", "blocked,user:profiles!blocks_blocked_fkey(username)".into()), ("blocker", format!("eq.{uid}"))], None, None).await
    }
    pub async fn unblock(&mut self, username: &str) -> Result<()> {
        let (uid, other) = (self.uid()?, self.id_of(username).await?);
        self.req(Method::DELETE, "/rest/v1/blocks", &[("blocker", format!("eq.{uid}")), ("blocked", format!("eq.{other}"))], None, None).await?;
        Ok(())
    }
    pub async fn start_dm(&mut self, username: &str) -> Result<String> {
        let other = self.id_of(username).await?;
        let v = self.rpc("start_dm", json!({"other": other})).await?;
        v.as_str().map(String::from).context("no conversation id")
    }
    pub async fn conversations(&mut self) -> Result<Value> {
        let uid = self.uid()?;
        self.req(Method::GET, "/rest/v1/conversation_members", &[
            ("select", "conversation:conversations(id,is_group,name,created_at,created_by,members:conversation_members(user:profiles(id,username,avatar_id)))".into()),
            ("user_id", format!("eq.{uid}")),
        ], None, None).await
    }
    pub async fn messages_of(&mut self, conversation: &str) -> Result<Value> {
        self.req(Method::GET, "/rest/v1/messages", &[
            ("select", "*,sender:profiles!messages_sender_id_fkey(id,username,avatar_id)".into()),
            ("conversation_id", format!("eq.{}", clean_uuid(conversation)?)),
            ("order", "created_at.desc".into()), ("limit", "100".into()),
        ], None, None).await
    }
    pub async fn send_message(&mut self, conversation: &str, text: &str) -> Result<()> {
        let uid = self.uid()?;
        self.req(Method::POST, "/rest/v1/messages", &[], Some(json!({"conversation_id": clean_uuid(conversation)?, "sender_id": uid, "body": text})), None).await?;
        Ok(())
    }
    /// Sends a picture or file (max 50 MB, stored on B2) with optional text.
    pub async fn send_message_file(&mut self, conversation: &str, text: &str, file: &Path) -> Result<()> {
        let uid = self.uid()?;
        let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let purpose = if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") { "chat_image" } else { "chat_file" };
        let file_id = self.upload_file(purpose, file, json!({})).await?;
        self.req(Method::POST, "/rest/v1/messages", &[], Some(json!({"conversation_id": clean_uuid(conversation)?, "sender_id": uid, "body": text, "file_id": file_id})), None).await?;
        Ok(())
    }
    /// Bytes of a message's attachment (members only).
    pub async fn message_file(&mut self, message_id: &str) -> Result<Vec<u8>> {
        self.download_bytes(json!({"message_id": clean_uuid(message_id)?})).await
    }
    /// Saves a message's attachment into `dir`.
    pub async fn save_message_file(&mut self, message_id: &str, dir: &Path) -> Result<std::path::PathBuf> {
        self.download_to(json!({"message_id": clean_uuid(message_id)?}), dir).await
    }
    /// Your own message: change its text (marked as edited).
    pub async fn edit_message(&mut self, id: &str, text: &str) -> Result<()> {
        self.rpc("edit_message", json!({"mid": clean_uuid(id)?, "new_body": text})).await?;
        Ok(())
    }
    /// Your own message: delete it for everyone.
    pub async fn delete_message(&mut self, id: &str) -> Result<()> {
        let uid = self.uid()?;
        let v = self.req(Method::DELETE, "/rest/v1/messages", &[("id", format!("eq.{}", clean_uuid(id)?)), ("sender_id", format!("eq.{uid}"))], None, Some("return=representation")).await?;
        if v.as_array().map_or(true, |a| a.is_empty()) { bail!("you can only delete your own messages"); }
        Ok(())
    }
    /// Someone else's message: hide it for yourself only.
    pub async fn hide_message(&mut self, id: &str) -> Result<()> {
        self.rpc("hide_message", json!({"mid": clean_uuid(id)?})).await?;
        Ok(())
    }
    /// Leave a group chat.
    pub async fn leave_group(&mut self, conversation: &str) -> Result<()> {
        let uid = self.uid()?;
        self.req(Method::DELETE, "/rest/v1/conversation_members", &[("conversation_id", format!("eq.{}", clean_uuid(conversation)?)), ("user_id", format!("eq.{uid}"))], None, None).await?;
        Ok(())
    }
    /// Delete a group chat you created (for everyone).
    pub async fn delete_group(&mut self, conversation: &str) -> Result<()> {
        self.rpc("delete_group", json!({"cid": clean_uuid(conversation)?})).await?;
        Ok(())
    }
    pub async fn create_group(&mut self, name: &str, members: &[String]) -> Result<String> {
        let mut ids = vec![];
        for m in members { ids.push(self.id_of(m).await?); }
        let v = self.rpc("create_group", json!({"group_name": name, "members": ids})).await?;
        v.as_str().map(String::from).context("no conversation id")
    }
    pub async fn discussions_list(&mut self) -> Result<Value> {
        self.req(Method::GET, "/rest/v1/discussions", &[
            ("select", "id,title,body,created_at,author:profiles(username),replies:discussion_replies(count)".into()),
            ("order", "created_at.desc".into()), ("limit", "40".into()),
        ], None, None).await
    }
    pub async fn discussion_replies(&mut self, id: &str) -> Result<Value> {
        self.req(Method::GET, "/rest/v1/discussion_replies", &[
            ("select", "id,body,created_at,author:profiles(username)".into()),
            ("discussion_id", format!("eq.{}", clean_uuid(id)?)), ("order", "created_at.asc".into()), ("limit", "200".into()),
        ], None, None).await
    }
    pub async fn discussion_create(&mut self, title: &str, body: &str) -> Result<()> {
        let uid = self.uid()?;
        self.req(Method::POST, "/rest/v1/discussions", &[], Some(json!({"author_id": uid, "title": title, "body": body})), None).await?;
        Ok(())
    }
    pub async fn discussion_reply(&mut self, id: &str, body: &str) -> Result<()> {
        let uid = self.uid()?;
        self.req(Method::POST, "/rest/v1/discussion_replies", &[], Some(json!({"discussion_id": clean_uuid(id)?, "author_id": uid, "body": body})), None).await?;
        Ok(())
    }

    // ---------- reports ----------

    pub async fn report(&mut self, target_type: &str, target: &str, reason: &str) -> Result<()> {
        let uid = self.uid()?;
        let target_id = if target_type == "user" { self.id_of(target).await? } else { clean_uuid(target)?.to_string() };
        self.req(Method::POST, "/rest/v1/reports", &[], Some(json!({"reporter_id": uid, "target_type": target_type, "target_id": target_id, "reason": reason})), None).await?;
        Ok(())
    }

    // ---------- library ----------

    /// `official`: staff-published only; `default`: Default (true) or Community (false) entries.
    pub async fn library_search(&mut self, query: &str, official: Option<bool>, default: Option<bool>) -> Result<Value> {
        let mut q = vec![("select", "*".to_string()), ("order", "downloads.desc".into()), ("limit", "40".into())];
        if !query.is_empty() { q.push(("name", format!("ilike.*{}*", query.replace(['*', '%', ',', '(', ')'], "")))); }
        if let Some(o) = official { q.push(("official", format!("eq.{o}"))); }
        let base = q.clone();
        if let Some(d) = default { q.push(("is_default", format!("eq.{d}"))); }
        match self.req(Method::GET, "/rest/v1/library_view", &q, None, None).await {
            // Server without migration 7 (no is_default column yet): Default = staff-published
            // entries, Community = everything else, so the Library keeps working.
            Err(e) if default.is_some() && format!("{e:#}").contains("is_default") => {
                let mut q = base;
                if official.is_none() { q.push(("official", format!("eq.{}", default.unwrap()))); }
                self.req(Method::GET, "/rest/v1/library_view", &q, None, None).await
            }
            r => r,
        }
    }
    pub async fn library_get(&mut self, id: &str) -> Result<Value> {
        let v = self.req(Method::GET, "/rest/v1/library_view", &[("select", "*".into()), ("id", format!("eq.{}", clean_uuid(id)?))], None, None).await?;
        v.get(0).cloned().context("library entry not found")
    }
    pub async fn library_create(&mut self, name: &str, description: &str, mc_version: &str, loader: Option<&str>, loader_version: Option<&str>, mods: Vec<Value>) -> Result<String> {
        let uid = self.uid()?;
        let v = self.req(Method::POST, "/rest/v1/library_instances", &[], Some(json!({
            "creator_id": uid, "name": name, "description": description, "mc_version": mc_version,
            "loader": loader, "loader_version": loader_version, "mods": mods,
        })), Some("return=representation")).await.context("could not publish (only creators and staff can publish)")?;
        Ok(v[0]["id"].as_str().unwrap_or("?").to_string())
    }
    /// Newer version of an installed Library entry, if the creator published an update.
    pub async fn library_latest(&mut self, id: &str) -> Result<Option<Value>> {
        let v = self.rpc("library_latest", json!({"lib": clean_uuid(id)?})).await?;
        Ok(if v.is_object() { Some(v) } else { None })
    }
    /// Marks `new_id` as the new version of `old_id` (both mine).
    pub async fn library_replace(&mut self, old_id: &str, new_id: &str) -> Result<()> {
        self.rpc("library_replace", json!({"old_id": clean_uuid(old_id)?, "new_id": clean_uuid(new_id)?})).await?;
        Ok(())
    }
    /// Download counts are incremented server-side by the file-url function; kept for older callers.
    pub async fn library_bump(&mut self, _id: &str) -> Result<()> { Ok(()) }

    // ---------- admin (every call is re-checked by the database) ----------

    pub async fn rpc(&mut self, name: &str, args: Value) -> Result<Value> {
        self.req(Method::POST, &format!("/rest/v1/rpc/{name}"), &[], Some(args), None).await
    }
    pub async fn admin_members(&mut self, query: &str) -> Result<Value> {
        let mut q = vec![
            ("select", "id,username,display_name,mc_name,is_creator,status,created_at,role:roles(name,color),ban:bans!bans_user_id_fkey(reason,until)".to_string()),
            ("order", "created_at.desc".into()),
            ("limit", "50".into()),
        ];
        if !query.is_empty() { q.push(("username", format!("ilike.*{}*", query.replace(|c: char| !(c.is_ascii_alphanumeric() || c == '_'), "")))); }
        self.req(Method::GET, "/rest/v1/profiles", &q, None, None).await
    }
    pub async fn admin_member_detail(&mut self, id: &str) -> Result<Value> {
        self.rpc("admin_member_detail", json!({"target": clean_uuid(id)?})).await
    }
    pub async fn admin_roles(&mut self) -> Result<Value> {
        self.req(Method::GET, "/rest/v1/roles", &[("select", "*".into()), ("order", "name.asc".into())], None, None).await
    }
    pub async fn admin_create_role(&mut self, name: &str, color: &str, perms: &[&str]) -> Result<()> {
        let p: serde_json::Map<String, Value> = perms.iter().map(|k| (k.to_string(), Value::Bool(true))).collect();
        self.req(Method::POST, "/rest/v1/roles", &[], Some(json!({"name": name, "color": color, "permissions": p})), None).await?;
        Ok(())
    }
    pub async fn admin_set_role(&mut self, target: &str, role: Option<&str>) -> Result<()> {
        let role = match role { Some(r) => Some(clean_uuid(r)?), None => None };
        self.rpc("admin_set_role", json!({"target": clean_uuid(target)?, "role": role})).await?;
        Ok(())
    }
    pub async fn admin_ban(&mut self, target: &str, why: &str, days: Option<i32>) -> Result<()> {
        self.rpc("admin_ban", json!({"target": clean_uuid(target)?, "why": why, "days": days})).await?;
        Ok(())
    }
    pub async fn admin_unban(&mut self, target: &str) -> Result<()> {
        self.rpc("admin_unban", json!({"target": clean_uuid(target)?})).await?;
        Ok(())
    }
    pub async fn admin_applications(&mut self) -> Result<Value> {
        self.req(Method::GET, "/rest/v1/creator_applications", &[
            ("select", "id,message,created_at,user:profiles!creator_applications_user_id_fkey(username,mc_name)".into()),
            ("status", "eq.pending".into()), ("order", "created_at.asc".into()),
        ], None, None).await
    }
    pub async fn admin_review(&mut self, app: &str, approve: bool) -> Result<()> {
        self.rpc("admin_review_application", json!({"app": clean_uuid(app)?, "approve": approve})).await?;
        Ok(())
    }
    pub async fn admin_reports(&mut self) -> Result<Value> {
        self.req(Method::GET, "/rest/v1/reports", &[
            ("select", "id,target_type,target_id,reason,created_at,reporter:profiles!reports_reporter_id_fkey(username)".into()),
            ("status", "eq.open".into()), ("order", "created_at.asc".into()),
        ], None, None).await
    }
    pub async fn admin_resolve(&mut self, report: &str, resolution: &str) -> Result<()> {
        self.rpc("admin_resolve_report", json!({"report": clean_uuid(report)?, "resolution": resolution})).await?;
        Ok(())
    }
    pub async fn admin_remove_content(&mut self, target_type: &str, id: &str, why: &str) -> Result<()> {
        match target_type {
            "upload" => self.rpc("admin_remove_upload", json!({"upload": clean_uuid(id)?, "why": why})).await?,
            "library" => self.rpc("admin_remove_library", json!({"lib": clean_uuid(id)?, "why": why})).await?,
            "message" => self.rpc("admin_remove_message", json!({"mid": clean_uuid(id)?, "why": why})).await?,
            _ => bail!("this report type has no removable content"),
        };
        Ok(())
    }
    pub async fn admin_logs(&mut self) -> Result<Value> {
        self.req(Method::GET, "/rest/v1/moderation_logs", &[("select", "action,target,details,created_at,actor:profiles!moderation_logs_actor_id_fkey(username)".into()), ("order", "created_at.desc".into()), ("limit", "60".into())], None, None).await
    }

    // =================================================================== STClient accounts

    /// Password accounts log in with a private derived address (no email is ever asked for).
    pub fn login_email(username: &str) -> String { format!("{}@users.stclient.invalid", username.to_ascii_lowercase()) }

    /// Is the community backend reachable? (Library and Social need it; local instances don't.)
    pub async fn online(&self) -> bool {
        self.http.get(format!("{}/auth/v1/health", self.url)).header("apikey", &self.key)
            .timeout(std::time::Duration::from_secs(6)).send().await.map_or(false, |r| r.status().as_u16() < 500)
    }

    async fn func(&mut self, name: &str, body: Value, auth: bool) -> Result<Value> {
        if auth { self.ensure_fresh().await?; }
        let mut rb = self.http.post(format!("{}/functions/v1/{name}", self.url)).header("apikey", &self.key).json(&body);
        if auth { rb = rb.bearer_auth(&self.session.as_ref().context("not signed in")?.access_token); }
        Self::parse(rb.send().await?).await
    }

    pub async fn register(&mut self, username: &str, password: &str) -> Result<()> {
        let name = clean_name(username)?;
        if password.len() < 8 { bail!("the password must be at least 8 characters"); }
        self.func("account-register", json!({"username": name, "password": password, "device_hash": crate::device::device_hash()}), false).await?;
        self.login_password(name, password).await
    }

    pub async fn login_password(&mut self, username: &str, password: &str) -> Result<()> {
        let name = clean_name(username)?;
        let v = self.auth_post("/auth/v1/token?grant_type=password", json!({"email": Self::login_email(name), "password": password})).await
            .map_err(|e| if format!("{e}").contains("Invalid login") { anyhow::anyhow!("wrong username or password") } else { e })?;
        self.store_session(&v)?;
        let st = self.device_check().await?;
        if st["banned"] == true {
            let _ = self.sign_out().await;
            bail!("this account or device is banned");
        }
        Ok(())
    }

    /// Records this device for the account and reports ban / kick state.
    pub async fn device_check(&mut self) -> Result<Value> {
        self.func("device-check", json!({"device_hash": crate::device::device_hash()}), true).await
    }

    pub async fn change_password(&mut self, new_password: &str) -> Result<()> {
        if new_password.len() < 8 { bail!("the password must be at least 8 characters"); }
        self.req(Method::PUT, "/auth/v1/user", &[], Some(json!({"password": new_password})), None).await?;
        Ok(())
    }

    // =================================================================== B2 storage (through Edge Functions)

    /// upload-init -> PUT to the presigned B2 URL -> upload-complete (server verifies size, type, content, SHA-256).
    pub async fn upload_file(&mut self, purpose: &str, file: &Path, extra: Value) -> Result<String> {
        let bytes = tokio::fs::read(file).await.with_context(|| format!("reading {}", file.display()))?;
        let name = file.file_name().and_then(|n| n.to_str()).context("bad file name")?.to_string();
        self.upload_bytes(purpose, &name, bytes, extra).await
    }

    pub async fn upload_bytes(&mut self, purpose: &str, filename: &str, bytes: Vec<u8>, extra: Value) -> Result<String> {
        if bytes.len() as u64 > crate::archive::MAX_PART { bail!("{filename} is {} MB; the upload limit is 50 MB", bytes.len() >> 20); }
        let sha = hex::encode(Sha256::digest(&bytes));
        let size = bytes.len();
        let mut body = json!({"purpose": purpose, "filename": filename, "size": size, "sha256": sha});
        if let (Some(b), Some(e)) = (body.as_object_mut(), extra.as_object()) { for (k, v) in e { b.insert(k.clone(), v.clone()); } }
        let init = self.func("upload-init", body, true).await.context("upload refused")?;
        let fid = init["file_id"].as_str().context("no file id from server")?.to_string();
        let url = init["upload_url"].as_str().context("no upload URL from server")?.to_string();
        let task = crate::progress::start(format!("Uploading {filename}"), size as u64);
        let mut last = None;
        for attempt in 0..3 {
            let r = self.http.put(&url).header("Content-Length", size).body(bytes.clone())
                .timeout(std::time::Duration::from_secs(900)).send().await;
            match r {
                Ok(r) if r.status().is_success() => { last = None; break; }
                Ok(r) => last = Some(anyhow::anyhow!("storage answered HTTP {}", r.status())),
                Err(e) => last = Some(e.into()),
            }
            tokio::time::sleep(std::time::Duration::from_secs(2 << attempt)).await;
        }
        if let Some(e) = last { return Err(e.context(format!("uploading {filename} failed"))); }
        task.set(size as u64, size as u64);
        task.label(format!("Verifying {filename}"));
        self.func("upload-complete", json!({"file_id": fid}), true).await.with_context(|| format!("{filename} was rejected"))?;
        Ok(fid)
    }

    pub async fn file_url(&mut self, body: Value) -> Result<Value> {
        let auth = self.session.is_some();
        self.func("file-url", body, auth).await
    }

    /// Streams a stored file into `dir` (verifying its SHA-256) and returns the path.
    pub async fn download_to(&mut self, body: Value, dir: &Path) -> Result<std::path::PathBuf> {
        let info = self.file_url(body).await?;
        let url = info["url"].as_str().context("no download URL")?;
        let name = Path::new(info["filename"].as_str().unwrap_or("download")).file_name().and_then(|n| n.to_str()).context("bad file name")?.to_string();
        let size = info["size"].as_u64().unwrap_or(0);
        tokio::fs::create_dir_all(dir).await?;
        let out = dir.join(&name);
        let part = dir.join(format!("{name}.part"));
        let task = crate::progress::start(format!("Downloading {name}"), size);
        let mut resp = self.http.get(url).timeout(std::time::Duration::from_secs(1800)).send().await?.error_for_status()?;
        let mut f = tokio::fs::File::create(&part).await?;
        let mut h = Sha256::new();
        let mut got = 0u64;
        use tokio::io::AsyncWriteExt;
        while let Some(chunk) = resp.chunk().await? {
            got += chunk.len() as u64;
            if size > 0 && got > size { bail!("{name} is larger than expected; download refused"); }
            h.update(&chunk);
            f.write_all(&chunk).await?;
            task.set(got, size);
        }
        f.flush().await?;
        drop(f);
        if let Some(exp) = info["sha256"].as_str() {
            if hex::encode(h.finalize()) != exp { let _ = tokio::fs::remove_file(&part).await; bail!("{name} is corrupted (SHA-256 mismatch)"); }
        }
        tokio::fs::rename(&part, &out).await?;
        Ok(out)
    }

    pub async fn download_bytes(&mut self, body: Value) -> Result<Vec<u8>> {
        let info = self.file_url(body).await?;
        let url = info["url"].as_str().context("no download URL")?;
        Ok(self.http.get(url).send().await?.error_for_status()?.bytes().await?.to_vec())
    }

    // =================================================================== profiles and social

    /// Patch your own profile. Allowed keys: display_name, about, custom_status, friends_only_messages, friend_requests.
    pub async fn update_me(&mut self, patch: Value) -> Result<()> {
        let uid = self.uid()?;
        let allowed = ["display_name", "about", "custom_status", "friends_only_messages", "friend_requests", "avatar_id", "banner_id", "share_server"];
        let mut m = serde_json::Map::new();
        for (k, v) in patch.as_object().context("patch must be an object")? {
            if !allowed.contains(&k.as_str()) { bail!("cannot change {k}"); }
            m.insert(k.clone(), v.clone());
        }
        self.req(Method::PATCH, "/rest/v1/profiles", &[("id", format!("eq.{uid}"))], Some(Value::Object(m)), None).await?;
        Ok(())
    }

    pub async fn set_avatar(&mut self, file: &Path) -> Result<()> {
        let id = self.upload_file("avatar", file, json!({})).await?;
        self.update_me(json!({"avatar_id": id})).await
    }
    pub async fn set_profile_banner(&mut self, file: &Path) -> Result<()> {
        let id = self.upload_file("banner", file, json!({"for_profile": true})).await?;
        self.update_me(json!({"banner_id": id})).await
    }
    pub async fn profile_image(&mut self, profile_id: &str, which: &str) -> Result<Vec<u8>> {
        self.download_bytes(json!({"profile_id": clean_uuid(profile_id)?, "image": which})).await
    }
    pub async fn library_image(&mut self, library_id: &str) -> Result<Vec<u8>> {
        self.download_bytes(json!({"library_id": clean_uuid(library_id)?, "banner": true})).await
    }

    pub async fn public_profile(&mut self, username: &str) -> Result<Value> {
        let v = self.rpc("public_profile", json!({"uname": clean_name(username)?})).await?;
        if v.is_null() { bail!("no user named '{username}'"); }
        Ok(v)
    }

    pub async fn social_counts(&mut self) -> Result<Value> { self.rpc("social_counts", json!({})).await }

    pub async fn mark_conversation_read(&mut self, conversation: &str) -> Result<()> {
        self.rpc("mark_conversation_read", json!({"cid": clean_uuid(conversation)?})).await?;
        Ok(())
    }

    /// Recent notifications, read and unread, with sender names resolved.
    pub async fn notifications_all(&mut self) -> Result<Value> {
        let mut v = self.req(Method::GET, "/rest/v1/notifications", &[("select", "*".into()), ("order", "created_at.desc".into()), ("limit", "60".into())], None, None).await?;
        let ids: Vec<String> = v.as_array().into_iter().flatten()
            .filter_map(|n| n["data"]["from"].as_str().map(String::from)).filter(|u| clean_uuid(u).is_ok())
            .collect::<std::collections::HashSet<_>>().into_iter().collect();
        if !ids.is_empty() {
            let names = self.req(Method::GET, "/rest/v1/profiles", &[("select", "id,username".into()), ("id", format!("in.({})", ids.join(",")))], None, None).await?;
            let map: std::collections::HashMap<String, String> = names.as_array().into_iter().flatten()
                .filter_map(|p| Some((p["id"].as_str()?.to_string(), p["username"].as_str()?.to_string()))).collect();
            for n in v.as_array_mut().into_iter().flatten() {
                if let Some(name) = n["data"]["from"].as_str().and_then(|f| map.get(f)).cloned() { n["from_name"] = name.into(); }
            }
        }
        Ok(v)
    }
    pub async fn mark_notification_read(&mut self, id: &str) -> Result<()> {
        self.req(Method::PATCH, "/rest/v1/notifications", &[("id", format!("eq.{}", clean_uuid(id)?))], Some(json!({"read": true})), None).await?;
        Ok(())
    }

    pub async fn system_settings(&mut self) -> Result<Value> {
        let v = self.req(Method::GET, "/rest/v1/system_settings", &[("select", "key,value".into())], None, None).await?;
        let mut m = serde_json::Map::new();
        for r in v.as_array().into_iter().flatten() {
            if let Some(k) = r["key"].as_str() { m.insert(k.into(), r["value"].clone()); }
        }
        Ok(Value::Object(m))
    }
    pub async fn owner_set_setting(&mut self, key: &str, value: Value) -> Result<()> {
        let uid = self.uid()?;
        self.req(Method::POST, "/rest/v1/system_settings", &[("on_conflict", "key".into())],
            Some(json!({"key": key, "value": value, "updated_by": uid})), Some("resolution=merge-duplicates")).await?;
        Ok(())
    }

    // =================================================================== Library (complete instances)

    #[allow(clippy::too_many_arguments)]
    pub async fn library_create_full(&mut self, name: &str, description: &str, mc_version: &str, loader: Option<&str>, loader_version: Option<&str>,
                                     mods: Vec<Value>, part_ids: Vec<String>, banner_id: Option<String>, banner_color: Option<String>,
                                     is_default: bool) -> Result<String> {
        let uid = self.uid()?;
        let mut body = json!({
            "creator_id": uid, "name": name, "description": description, "mc_version": mc_version,
            "loader": loader, "loader_version": loader_version, "mods": mods, "part_ids": part_ids,
            "banner_id": banner_id, "banner_color": banner_color,
        });
        // only sent when set, so publishing still works against a server without migration 7
        if is_default { body["is_default"] = json!(true); }
        let v = self.req(Method::POST, "/rest/v1/library_instances", &[], Some(body), Some("return=representation")).await
            .context(if is_default { "could not publish to Default (admins only)" } else { "could not publish (are you an approved creator?)" })?;
        Ok(v[0]["id"].as_str().unwrap_or("?").to_string())
    }
    /// Admins and the owner: move a Library entry in or out of Default (logged).
    pub async fn admin_set_library_default(&mut self, id: &str, value: bool) -> Result<()> {
        self.rpc("admin_set_library_default", json!({"lib": clean_uuid(id)?, "val": value})).await?;
        Ok(())
    }

    pub async fn my_standing_can_apply(&mut self) -> Result<bool> {
        let v = self.rpc("can_apply_creator", json!({})).await?;
        Ok(v.as_bool().unwrap_or(false))
    }

    // =================================================================== administration (re-checked server-side)

    pub async fn admin_dashboard(&mut self) -> Result<Value> { self.rpc("admin_dashboard", json!({})).await }

    // =================================================================== version banners

    /// Public list of version banners (works signed out).
    pub async fn version_banners(&mut self) -> Result<Value> {
        self.req(Method::GET, "/rest/v1/version_banners", &[("select", "version,title,file_id".into()), ("order", "version.desc".into())], None, None).await
    }
    /// Admins and the owner: add or change an entry; `image` is uploaded to B2 first.
    pub async fn admin_set_version_banner(&mut self, version: &str, title: &str, image: Option<&Path>) -> Result<()> {
        crate::banners::valid_version(version)?;
        let title = title.trim();
        if title.is_empty() || title.chars().count() > 60 { bail!("the update name must be 1–60 characters"); }
        let file = match image { Some(p) => Some(self.upload_file("banner", p, json!({})).await?), None => None };
        self.rpc("admin_set_version_banner", json!({"ver": version, "name": title, "file": file})).await?;
        Ok(())
    }
    pub async fn admin_delete_version_banner(&mut self, version: &str) -> Result<()> {
        self.rpc("admin_delete_version_banner", json!({"ver": version})).await?;
        Ok(())
    }
    /// Every STClient account for Admin → People (profiles are readable by signed-in users), newest first.
    pub async fn admin_people_list(&mut self) -> Result<Value> {
        self.req(Method::GET, "/rest/v1/profiles", &[
            ("select", "id,username,avatar_id,status,activity,last_seen,created_at,is_creator".into()),
            ("order", "created_at.desc".into()),
            ("limit", "5000".into()),
        ], None, None).await
    }
    pub async fn admin_people_suggest(&mut self, q: &str) -> Result<Value> { self.rpc("admin_people_suggest", json!({"q": q})).await }
    pub async fn admin_person(&mut self, id: &str) -> Result<Value> { self.rpc("admin_person", json!({"target": clean_uuid(id)?})).await }
    pub async fn admin_kick(&mut self, id: &str, why: &str) -> Result<()> {
        self.rpc("admin_kick", json!({"target": clean_uuid(id)?, "why": why})).await?; Ok(())
    }
    pub async fn admin_ban_device(&mut self, id: &str, why: &str) -> Result<()> {
        self.rpc("admin_ban_device", json!({"target": clean_uuid(id)?, "why": why})).await?; Ok(())
    }
    pub async fn admin_suspend_creator(&mut self, id: &str, why: &str) -> Result<String> {
        let v = self.rpc("admin_suspend_creator", json!({"target": clean_uuid(id)?, "why": why})).await?;
        Ok(v.as_str().unwrap_or("suspended").to_string())
    }
    pub async fn admin_revoke_permanent(&mut self, id: &str) -> Result<()> {
        self.rpc("admin_revoke_permanent", json!({"target": clean_uuid(id)?})).await?; Ok(())
    }
    pub async fn admin_applications_full(&mut self) -> Result<Value> { self.rpc("admin_applications", json!({})).await }
    pub async fn admin_review_reason(&mut self, app: &str, approve: bool, reason: &str) -> Result<()> {
        self.rpc("admin_review_application", json!({"app": clean_uuid(app)?, "approve": approve, "reason": reason})).await?; Ok(())
    }
    pub async fn staff_reports(&mut self) -> Result<Value> { self.rpc("staff_reports", json!({})).await }
    pub async fn admin_edit_library(&mut self, id: &str, name: &str, desc: &str, mc: &str, loader: &str, banner_color: Option<&str>, banner_id: Option<&str>) -> Result<()> {
        self.rpc("admin_edit_library", json!({"lib": clean_uuid(id)?, "new_name": name, "new_desc": desc, "new_mc": mc, "new_loader": loader,
            "new_banner_color": banner_color, "new_banner_id": banner_id})).await?; Ok(())
    }
    pub async fn admin_edit_upload(&mut self, id: &str, title: &str, desc: &str, mc: &[String], loaders: &[String]) -> Result<()> {
        self.rpc("admin_edit_upload", json!({"upload": clean_uuid(id)?, "new_title": title, "new_desc": desc, "new_mc": mc, "new_loaders": loaders})).await?; Ok(())
    }
    pub async fn admin_delete_creation(&mut self, kind: &str, id: &str) -> Result<()> {
        self.rpc("admin_delete_creation", json!({"kind": kind, "cid": clean_uuid(id)?})).await?; Ok(())
    }
    pub async fn admin_logs_full(&mut self, limit: u32) -> Result<Value> {
        self.req(Method::GET, "/rest/v1/moderation_logs", &[("select", "id,action,summary,actor_name,subject_name,target,details,created_at".into()),
            ("order", "created_at.desc".into()), ("limit", limit.min(1000).to_string())], None, None).await
    }
    pub async fn owner_delete_logs(&mut self, ids: &[String]) -> Result<u64> {
        for i in ids { clean_uuid(i)?; }
        let v = self.rpc("owner_delete_logs", json!({"ids": ids})).await?;
        Ok(v.as_u64().unwrap_or(0))
    }
    pub async fn admin_update_role(&mut self, id: &str, name: &str, color: &str, perms: &[&str]) -> Result<()> {
        let p: serde_json::Map<String, Value> = perms.iter().map(|k| (k.to_string(), Value::Bool(true))).collect();
        self.req(Method::PATCH, "/rest/v1/roles", &[("id", format!("eq.{}", clean_uuid(id)?))], Some(json!({"name": name, "color": color, "permissions": p})), None).await?;
        Ok(())
    }
    pub async fn admin_delete_role(&mut self, id: &str) -> Result<()> {
        self.req(Method::DELETE, "/rest/v1/roles", &[("id", format!("eq.{}", clean_uuid(id)?))], None, None).await?;
        Ok(())
    }
}

#[cfg(test)]
mod my_uploads_tests {
    use super::*;
    use std::io::{Read, Write};

    const ID: &str = "00000000-0000-0000-0000-0000000000a1";

    /// Runs `call` against a server that gives one answer; returns the result and the request it got.
    fn with_server<T>(answer: &'static str, call: impl FnOnce(&tokio::runtime::Runtime, &mut Community) -> T) -> (T, String) {
        let srv = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut c = Community {
            url: format!("http://{}", srv.local_addr().unwrap()), key: "k".into(), http: reqwest::Client::new(), session_path: Default::default(),
            session: Some(Session { access_token: "t".into(), refresh_token: "r".into(), expires_at: now() + 3600, user_id: "me".into() }),
        };
        let got = std::thread::spawn(move || {
            let (mut s, _) = srv.accept().unwrap();
            let (mut req, mut buf) = (String::new(), [0u8; 4096]);
            loop {
                let n = s.read(&mut buf).unwrap();
                req.push_str(&String::from_utf8_lossy(&buf[..n]));
                let Some((head, body)) = req.split_once("\r\n\r\n") else { continue };
                let len = head.to_ascii_lowercase().lines().find_map(|l| l.strip_prefix("content-length:").and_then(|v| v.trim().parse().ok())).unwrap_or(0);
                if n == 0 || body.len() >= len { break; }
            }
            write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len()).unwrap();
            req
        });
        let rt = tokio::runtime::Runtime::new().unwrap();
        let r = call(&rt, &mut c);
        (r, got.join().unwrap())
    }

    #[test]
    fn edits_and_deletes_only_my_own_upload() {
        let edit = |rt: &tokio::runtime::Runtime, c: &mut Community| rt.block_on(c.update_upload(ID, "T", "D", "2", &["1.21".into(), "1.20.1".into()], &["fabric".into()]));
        let (r, req) = with_server(r#"[{"id":"x"}]"#, edit);
        r.unwrap();
        assert!(req.starts_with(&format!("PATCH /rest/v1/uploads?id=eq.{ID}&creator_id=eq.me&")), "{req}");
        let body: Value = serde_json::from_str(req.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(body, json!({"title": "T", "description": "D", "version": "2", "mc_versions": ["1.21", "1.20.1"], "loaders": ["fabric"]}));
        let (r, req) = with_server(r#"[{"id":"x"}]"#, |rt, c| rt.block_on(c.delete_upload(ID)));
        r.unwrap();
        assert!(req.starts_with(&format!("DELETE /rest/v1/uploads?id=eq.{ID}&creator_id=eq.me&")), "{req}");
        // nothing matched (not mine, or gone): an error instead of a false "Saved"
        assert!(with_server("[]", edit).0.is_err());
        assert!(with_server("[]", |rt, c| rt.block_on(c.delete_upload(ID))).0.is_err());
    }
}

/// Where the launcher hands its sign-in to the STClient Social mod inside a game folder.
pub fn game_session_file(game_dir: &Path) -> std::path::PathBuf { game_dir.join("config").join("stclient").join("launcher-session.json") }

/// Writes the short-lived game session (readable by the user only) for the mod to pick up.
pub fn write_game_session(game_dir: &Path, token: &str, expires_at: u64, user_id: &str) -> Result<()> {
    let f = game_session_file(game_dir);
    let dir = f.parent().context("bad game folder")?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join("launcher-session.json.tmp");
    let body = serde_json::to_vec(&json!({"access_token": token, "expires_at": expires_at, "user_id": user_id, "device_hash": crate::device::device_hash()}))?;
    {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        { use std::os::unix::fs::OpenOptionsExt; o.mode(0o600); }
        use std::io::Write;
        o.open(&tmp)?.write_all(&body)?;
    }
    std::fs::rename(&tmp, &f)?;
    Ok(())
}

/// Removes the game session (the game exited or the user signed out).
pub fn remove_game_session(game_dir: &Path) { let _ = std::fs::remove_file(game_session_file(game_dir)); }

#[cfg(test)]
mod game_session_tests {
    #[test]
    fn game_session_file_is_written_privately_and_removed() {
        let dir = std::env::temp_dir().join(format!("stclient-gs-{}", std::process::id()));
        super::write_game_session(&dir, "tok", 123, "uid-1").unwrap();
        let f = super::game_session_file(&dir);
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!(v["access_token"], "tok");
        assert_eq!(v["expires_at"], 123);
        assert!(v.get("refresh_token").is_none(), "the refresh token never leaves the launcher");
        #[cfg(unix)]
        { use std::os::unix::fs::PermissionsExt; assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600); }
        super::remove_game_session(&dir);
        assert!(!f.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
