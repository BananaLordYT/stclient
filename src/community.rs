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
    if n.len() >= 3 && n.len() <= 20 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') { Ok(n) } else { bail!("invalid username '{n}'") }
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

    /// Uploads the file to storage, then records it. Needs creator status.
    pub async fn publish(&mut self, file: &Path, kind: &str, title: &str, description: &str, version: &str, mc_versions: &[String], loaders: &[String]) -> Result<String> {
        self.ensure_fresh().await?;
        let uid = self.uid()?;
        let bytes = tokio::fs::read(file).await.with_context(|| format!("reading {}", file.display()))?;
        let fname = file.file_name().and_then(|n| n.to_str()).context("bad file name")?;
        let safe: String = fname.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' }).collect();
        let mut rnd = [0u8; 6];
        rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut rnd);
        let path = format!("{uid}/{}-{safe}", hex::encode(rnd));
        let sha = hex::encode(Sha256::digest(&bytes));
        let size = bytes.len();

        let token = &self.session.as_ref().context("not signed in")?.access_token;
        let r = self.http.post(format!("{}/storage/v1/object/uploads/{path}", self.url))
            .header("apikey", &self.key).bearer_auth(token)
            .header("Content-Type", "application/octet-stream")
            .body(bytes).send().await?;
        Self::parse(r).await.context("file upload failed (are you an approved creator?)")?;

        let v = self.req(Method::POST, "/rest/v1/uploads", &[], Some(json!({
            "creator_id": uid, "kind": kind, "title": title, "description": description, "version": version,
            "mc_versions": mc_versions, "loaders": loaders, "file_path": path, "file_size": size, "sha256": sha,
        })), Some("return=representation")).await?;
        Ok(v[0]["id"].as_str().unwrap_or("?").to_string())
    }

    /// Downloads an upload, verifying its SHA-256. `dest_for(kind)` picks the folder. Returns the file and its metadata.
    pub async fn download(&mut self, upload_id: &str, dest_for: impl Fn(&str) -> std::path::PathBuf) -> Result<Downloaded> {
        let id = clean_uuid(upload_id)?;
        let v = self.req(Method::GET, "/rest/v1/uploads_view", &[("select", "file_path,sha256,kind,title,version".into()), ("id", format!("eq.{id}"))], None, None).await?;
        let row = v.get(0).context("upload not found")?;
        let path = row["file_path"].as_str().context("no file")?;
        let kind = row["kind"].as_str().unwrap_or("mod").to_string();
        let bytes = self.http.get(format!("{}/storage/v1/object/public/uploads/{path}", self.url)).send().await?.error_for_status()?.bytes().await?;
        if let Some(expected) = row["sha256"].as_str() {
            if hex::encode(Sha256::digest(&bytes)) != expected { bail!("download is corrupted (hash mismatch)"); }
        }
        let name = Path::new(path).file_name().and_then(|n| n.to_str()).context("bad path")?;
        let dir = dest_for(&kind);
        tokio::fs::create_dir_all(&dir).await?;
        let out = dir.join(name);
        tokio::fs::write(&out, &bytes).await?;
        let _ = self.req(Method::POST, "/rest/v1/rpc/increment_download", &[], Some(json!({"upload": id})), None).await;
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
            ("select", "requester,addressee,status,req:profiles!friendships_requester_fkey(username,status,activity,last_seen),addr:profiles!friendships_addressee_fkey(username,status,activity,last_seen)".into()),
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
        self.req(Method::GET, "/rest/v1/messages", &[("select", "body,created_at,conversation_id,sender:profiles(username)".into()), ("order", "created_at.desc".into()), ("limit", "30".into())], None, None).await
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
            ("select", "conversation:conversations(id,is_group,name,created_at,members:conversation_members(user:profiles(username)))".into()),
            ("user_id", format!("eq.{uid}")),
        ], None, None).await
    }
    pub async fn messages_of(&mut self, conversation: &str) -> Result<Value> {
        self.req(Method::GET, "/rest/v1/messages", &[
            ("select", "id,body,created_at,sender:profiles(username)".into()),
            ("conversation_id", format!("eq.{}", clean_uuid(conversation)?)),
            ("order", "created_at.desc".into()), ("limit", "100".into()),
        ], None, None).await
    }
    pub async fn send_message(&mut self, conversation: &str, text: &str) -> Result<()> {
        let uid = self.uid()?;
        self.req(Method::POST, "/rest/v1/messages", &[], Some(json!({"conversation_id": clean_uuid(conversation)?, "sender_id": uid, "body": text})), None).await?;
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

    pub async fn library_search(&mut self, query: &str, official: Option<bool>) -> Result<Value> {
        let mut q = vec![("select", "*".to_string()), ("order", "downloads.desc".into()), ("limit", "40".into())];
        if !query.is_empty() { q.push(("name", format!("ilike.*{}*", query.replace(['*', '%', ',', '(', ')'], "")))); }
        if let Some(o) = official { q.push(("official", format!("eq.{o}"))); }
        self.req(Method::GET, "/rest/v1/library_view", &q, None, None).await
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
    pub async fn library_bump(&mut self, id: &str) -> Result<()> {
        self.rpc("increment_library_download", json!({"lib": clean_uuid(id)?})).await?;
        Ok(())
    }

    // ---------- admin (every call is re-checked by the database) ----------

    async fn rpc(&mut self, name: &str, args: Value) -> Result<Value> {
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
            _ => bail!("this report type has no removable content"),
        };
        Ok(())
    }
    pub async fn admin_logs(&mut self) -> Result<Value> {
        self.req(Method::GET, "/rest/v1/moderation_logs", &[("select", "action,target,details,created_at,actor:profiles(username)".into()), ("order", "created_at.desc".into()), ("limit", "60".into())], None, None).await
    }
}
