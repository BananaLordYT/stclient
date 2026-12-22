//! Microsoft -> Xbox Live -> XSTS -> Minecraft services login (device-code flow).
use crate::{launch::Account, paths::Paths};
// Account store: Microsoft accounts (tokens) and local offline profiles, in <data>/accounts.json (0600).
use anyhow::{anyhow, bail, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::RngCore;
use sha2::{Digest, Sha256};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpListener};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashMap, path::PathBuf, time::{Duration, SystemTime, UNIX_EPOCH}};

const AUTH_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize";
const DEVICE_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode";
const TOKEN_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";
const SCOPE: &str = "XboxLive.signin offline_access";

#[derive(Serialize, Deserialize, Clone)]
pub struct Stored {
    pub uuid: String,
    pub username: String,
    pub refresh_token: String,
    #[serde(default)]
    pub mc_token: Option<String>,
    #[serde(default)]
    pub mc_expires: u64,
    /// Local (offline) profile: no Microsoft login, launches in offline mode.
    #[serde(default)]
    pub local: bool,
}

pub struct AccountInfo {
    pub username: String,
    pub uuid: String,
    pub active: bool,
    pub local: bool,
}

#[derive(Serialize, Deserialize, Default)]
struct Store {
    active: Option<String>,
    accounts: Vec<Stored>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
fn store_path(p: &Paths) -> PathBuf { p.root.join("accounts.json") }

fn load(p: &Paths) -> Store {
    std::fs::read(store_path(p)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(p: &Paths, s: &Store) -> Result<()> {
    std::fs::create_dir_all(&p.root)?;
    let path = store_path(p);
    std::fs::write(&path, serde_json::to_vec_pretty(s)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// STClient's own Azure app, approved by Microsoft/Mojang for Minecraft sign-in. A public client id
/// (device-code flow, no client secret), so it is safe to ship in the code.
pub const DEFAULT_MS_CLIENT_ID: &str = "3977b794-a71a-42d9-9fa5-8628865e3bb9";

/// Azure app (client) id: env STCLIENT_MS_CLIENT_ID, {"ms_client_id": "..."} in config.json, or STClient's own.
fn client_id(p: &Paths) -> Result<String> {
    if let Ok(v) = std::env::var("STCLIENT_MS_CLIENT_ID") { if !v.is_empty() { return Ok(v); } }
    let cfg: Option<Value> = std::fs::read(p.root.join("config.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
    if let Some(id) = cfg.as_ref().and_then(|c| c["ms_client_id"].as_str()).map(str::trim).filter(|s| !s.is_empty()) { return Ok(id.to_string()); }
    Ok(DEFAULT_MS_CLIENT_ID.to_string())
}

async fn token_request(http: &reqwest::Client, params: &[(&str, &str)]) -> Result<Value> {
    // Pending/denied states come back as HTTP 400 with a JSON body, so don't error on status.
    Ok(http.post(TOKEN_URL).form(params).send().await?.json().await?)
}

fn xsts_error(code: Option<u64>) -> &'static str {
    match code {
        Some(2148916233) => "this Microsoft account has no Xbox profile; create one at xbox.com first",
        Some(2148916235) => "Xbox Live is not available in your country",
        Some(2148916236) | Some(2148916237) => "this account needs adult verification on Xbox",
        Some(2148916238) => "this is a child account; an adult must add it to a Microsoft family group",
        _ => "Xbox authorization failed",
    }
}

/// Returns (minecraft token, seconds valid, uuid, username).
async fn minecraft_login(http: &reqwest::Client, ms_token: &str) -> Result<(String, u64, String, String)> {
    let xbl = http
        .post("https://user.auth.xboxlive.com/user/authenticate")
        .header("Accept", "application/json")
        .json(&json!({
            "Properties": {"AuthMethod": "RPS", "SiteName": "user.auth.xboxlive.com", "RpsTicket": format!("d={ms_token}")},
            "RelyingParty": "http://auth.xboxlive.com",
            "TokenType": "JWT"
        }))
        .send().await.context("Xbox Live sign-in")?;
    if !xbl.status().is_success() { bail!("Xbox Live sign-in failed (HTTP {})", xbl.status().as_u16()); }
    let xbl: Value = xbl.json().await?;
    let xbl_token = xbl["Token"].as_str().context("no Xbox Live token")?;

    let r = http
        .post("https://xsts.auth.xboxlive.com/xsts/authorize")
        .header("Accept", "application/json")
        .json(&json!({
            "Properties": {"SandboxId": "RETAIL", "UserTokens": [xbl_token]},
            "RelyingParty": "rp://api.minecraftservices.com/",
            "TokenType": "JWT"
        }))
        .send().await?;
    let ok = r.status().is_success();
    let xsts: Value = r.json().await?;
    if !ok { bail!("{}", xsts_error(xsts["XErr"].as_u64())); }
    let xsts_token = xsts["Token"].as_str().context("no XSTS token")?;
    let uhs = xsts["DisplayClaims"]["xui"][0]["uhs"].as_str().context("no user hash")?;

    let mc = http
        .post("https://api.minecraftservices.com/authentication/login_with_xbox")
        .json(&json!({"identityToken": format!("XBL3.0 x={uhs};{xsts_token}")}))
        .send().await.context("Minecraft sign-in")?;
    let st = mc.status();
    if !st.is_success() {
        let body = mc.text().await.unwrap_or_default();
        if st == reqwest::StatusCode::FORBIDDEN {
            // New Azure apps must be approved by Mojang before they may use the Minecraft API.
            bail!("Minecraft rejected this Azure app (HTTP 403). The app id in config.json must be approved for Minecraft: apply at https://aka.ms/mce-reviewappid. Server said: {}", body.chars().take(200).collect::<String>());
        }
        bail!("Minecraft sign-in failed (HTTP {}): {}", st.as_u16(), body.chars().take(200).collect::<String>());
    }
    let mc: Value = mc.json().await?;
    let access = mc["access_token"].as_str().context("no Minecraft token")?;
    let expires = mc["expires_in"].as_u64().unwrap_or(86400);

    let r = http.get("https://api.minecraftservices.com/minecraft/profile").bearer_auth(access).send().await?;
    if r.status() == reqwest::StatusCode::NOT_FOUND { bail!("this Microsoft account does not own Minecraft: Java Edition"); }
    let prof: Value = r.error_for_status()?.json().await?;
    Ok((
        access.to_string(),
        expires,
        prof["id"].as_str().context("no profile id")?.to_string(),
        prof["name"].as_str().context("no profile name")?.to_string(),
    ))
}

/// Browser sign-in (authorization code + PKCE with a loopback redirect), or the device-code fallback.
pub async fn login(paths: &Paths, http: &reqwest::Client, device: bool) -> Result<String> {
    let cid = client_id(paths)?;
    let resp = if device { device_flow(http, &cid).await? } else { browser_flow(http, &cid).await? };
    complete(paths, http, &resp).await
}

fn rand_b64(n: usize) -> String {
    let mut b = vec![0u8; n];
    rand::thread_rng().fill_bytes(&mut b);
    URL_SAFE_NO_PAD.encode(b)
}

fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(url).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(url).spawn();
    let _ = r; // the URL is printed too, so a failure here is fine
}

/// The sign-in page of the browser login in progress, so a GUI can offer it when no browser opened.
pub static LOGIN_URL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Waits for Microsoft to redirect the browser back to us and returns the authorization code.
/// Listens on IPv4 and (when available) IPv6, since browsers may resolve "localhost" to either.
async fn wait_for_redirect(v4: &TcpListener, v6: Option<&TcpListener>, state: &str) -> Result<String> {
    loop {
        let (mut sock, _) = match v6 {
            Some(v6) => tokio::select! { r = v4.accept() => r?, r = v6.accept() => r? },
            None => v4.accept().await?,
        };
        let mut buf = vec![0u8; 8192];
        let n = sock.read(&mut buf).await?;
        let req = String::from_utf8_lossy(&buf[..n]).into_owned();
        let path = req.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("/").to_string();
        let url = reqwest::Url::parse(&format!("http://localhost{path}"))?;
        let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
        if !q.contains_key("code") && !q.contains_key("error") {
            let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await; // favicon etc.
            continue;
        }
        let (msg, res): (&str, Result<String>) = if let Some(e) = q.get("error") {
            ("Login failed. You can close this window.", Err(anyhow!("Microsoft returned an error: {e}")))
        } else if q.get("state").map(String::as_str) != Some(state) {
            ("Login failed. You can close this window.", Err(anyhow!("state mismatch; login rejected")))
        } else {
            ("Signed in. You can close this window and return to STClient.", Ok(q["code"].clone()))
        };
        let body = format!("<html><body style=\"font-family:sans-serif;text-align:center;margin-top:20vh\"><h2>{msg}</h2></body></html>");
        let out = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        let _ = sock.write_all(out.as_bytes()).await;
        let _ = sock.shutdown().await;
        return res;
    }
}

async fn browser_flow(http: &reqwest::Client, cid: &str) -> Result<Value> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let listener6 = TcpListener::bind(("::1", listener.local_addr()?.port())).await.ok();
    // "http://127.0.0.1" (any port) must be a redirect URI of the Azure app ("Mobile and desktop applications").
    // The IP (not "localhost") avoids browsers trying IPv6 first.
    let redirect = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
    let verifier = rand_b64(32);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let state = rand_b64(16);
    let url = reqwest::Url::parse_with_params(
        AUTH_URL,
        &[
            ("client_id", cid),
            ("response_type", "code"),
            ("redirect_uri", redirect.as_str()),
            ("response_mode", "query"),
            ("scope", SCOPE),
            ("state", state.as_str()),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("prompt", "select_account"),
        ],
    )?;
    println!("Opening your browser to sign in. If it doesn't open, visit:\n{url}");
    *LOGIN_URL.lock().unwrap() = Some(url.to_string());
    open_browser(url.as_str());
    let code = tokio::time::timeout(Duration::from_secs(300), wait_for_redirect(&listener, listener6.as_ref(), &state)).await;
    *LOGIN_URL.lock().unwrap() = None;
    let code = code.context("login timed out")??;
    let r = token_request(http, &[
        ("client_id", cid),
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", redirect.as_str()),
        ("code_verifier", verifier.as_str()),
        ("scope", SCOPE),
    ]).await?;
    if !r["access_token"].is_string() {
        bail!("Microsoft token exchange failed: {} {}", r["error"].as_str().unwrap_or(""), r["error_description"].as_str().unwrap_or("unknown error"));
    }
    Ok(r)
}

async fn device_flow(http: &reqwest::Client, cid: &str) -> Result<Value> {
    let dc: Value = http.post(DEVICE_URL).form(&[("client_id", cid), ("scope", SCOPE)]).send().await?.json().await?;
    let device_code = dc["device_code"]
        .as_str()
        .with_context(|| format!("device code request failed: {}", dc["error_description"].as_str().unwrap_or("unknown error")))?;
    println!(
        "Open {} and enter the code: {}",
        dc["verification_uri"].as_str().unwrap_or("https://microsoft.com/link"),
        dc["user_code"].as_str().unwrap_or("?")
    );
    let mut interval = dc["interval"].as_u64().unwrap_or(5);
    let deadline = now() + dc["expires_in"].as_u64().unwrap_or(900);
    loop {
        tokio::time::sleep(Duration::from_secs(interval)).await;
        if now() > deadline { bail!("login code expired"); }
        let r = token_request(http, &[
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("client_id", cid),
            ("device_code", device_code),
        ]).await?;
        if r["access_token"].is_string() { return Ok(r); }
        match r["error"].as_str() {
            Some("authorization_pending") => {}
            Some("slow_down") => interval += 5,
            Some(e) => bail!("login failed: {e}"),
            None => bail!("unexpected response from Microsoft"),
        }
    }
}

/// Microsoft token -> Xbox Live -> XSTS -> Minecraft, then save the account.
async fn complete(paths: &Paths, http: &reqwest::Client, resp: &Value) -> Result<String> {
    let (mc_token, expires, uuid, name) = minecraft_login(http, resp["access_token"].as_str().context("no access token")?).await?;
    let acct = Stored {
        uuid: uuid.clone(),
        username: name.clone(),
        refresh_token: resp["refresh_token"].as_str().context("no refresh token")?.to_string(),
        mc_token: Some(mc_token),
        mc_expires: now() + expires,
        local: false,
    };
    let mut st = load(paths);
    st.accounts.retain(|a| a.uuid != uuid);
    st.accounts.push(acct);
    st.active = Some(uuid);
    save(paths, &st)?;
    Ok(name)
}

/// The active Microsoft account as launch credentials, refreshing tokens when needed.
pub async fn active_account(paths: &Paths, http: &reqwest::Client) -> Result<Option<Account>> {
    let mut st = load(paths);
    let Some(active) = st.active.clone() else { return Ok(None) };
    let Some(idx) = st.accounts.iter().position(|a| a.uuid == active) else { return Ok(None) };
    let acc = &mut st.accounts[idx];
    if acc.local {
        return Ok(Some(Account::offline(&acc.username)));
    }

    if let Some(t) = &acc.mc_token {
        if acc.mc_expires > now() + 300 {
            return Ok(Some(Account { username: acc.username.clone(), uuid: acc.uuid.clone(), access_token: t.clone(), user_type: "msa".into() }));
        }
    }
    let cid = client_id(paths)?;
    let r = token_request(http, &[
        ("client_id", cid.as_str()),
        ("grant_type", "refresh_token"),
        ("refresh_token", acc.refresh_token.as_str()),
        ("scope", SCOPE),
    ]).await?;
    let at = r["access_token"].as_str().context("session expired; run `stclient account login` again")?;
    if let Some(rt) = r["refresh_token"].as_str() { acc.refresh_token = rt.to_string(); }
    let (tok, exp, uuid, name) = minecraft_login(http, at).await?;
    acc.mc_token = Some(tok.clone());
    acc.mc_expires = now() + exp;
    acc.username = name.clone();
    save(paths, &st)?;
    Ok(Some(Account { username: name, uuid, access_token: tok, user_type: "msa".into() }))
}

/// Adds (or re-activates) a local offline profile. Names follow Minecraft's rules: 3-16 of A-Z a-z 0-9 _.
pub fn add_local(paths: &Paths, name: &str) -> Result<()> {
    let ok = (3..=16).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !ok { bail!("local names are 3-16 letters, numbers or _"); }
    let acct = Account::offline(name);
    let mut st = load(paths);
    st.accounts.retain(|a| a.uuid != acct.uuid);
    st.accounts.push(Stored { uuid: acct.uuid.clone(), username: name.into(), refresh_token: String::new(), mc_token: None, mc_expires: 0, local: true });
    st.active = Some(acct.uuid);
    save(paths, &st)
}

pub fn accounts(paths: &Paths) -> Vec<AccountInfo> {
    let st = load(paths);
    st.accounts.iter().map(|a| AccountInfo {
        username: a.username.clone(),
        uuid: a.uuid.clone(),
        active: st.active.as_deref() == Some(a.uuid.as_str()),
        local: a.local,
    }).collect()
}

/// The active account is a signed-in Microsoft account (not a local profile).
pub fn active_is_microsoft(paths: &Paths) -> bool {
    accounts(paths).iter().any(|a| a.active && !a.local)
}

/// Name and UUID of the active account without touching the network (for offline play).
pub fn cached_identity(paths: &Paths) -> Option<(String, String)> {
    let st = load(paths);
    let id = st.active.as_deref()?;
    st.accounts.iter().find(|a| a.uuid == id).map(|a| (a.username.clone(), a.uuid.clone()))
}

pub fn list(paths: &Paths) -> Vec<(String, bool)> {
    let st = load(paths);
    st.accounts.iter().map(|a| (a.username.clone(), st.active.as_deref() == Some(a.uuid.as_str()))).collect()
}

pub fn set_active(paths: &Paths, name: &str) -> Result<()> {
    let mut st = load(paths);
    let uuid = st.accounts.iter().find(|a| a.username.eq_ignore_ascii_case(name)).map(|a| a.uuid.clone()).with_context(|| format!("no account named '{name}'"))?;
    st.active = Some(uuid);
    save(paths, &st)
}

pub fn remove(paths: &Paths, name: &str) -> Result<()> {
    let mut st = load(paths);
    let Some(a) = st.accounts.iter().find(|a| a.username.eq_ignore_ascii_case(name)).cloned() else { bail!("no account named '{name}'") };
    st.accounts.retain(|x| x.uuid != a.uuid);
    if st.active.as_deref() == Some(a.uuid.as_str()) { st.active = st.accounts.first().map(|x| x.uuid.clone()); }
    save(paths, &st)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn microsoft_sign_in_works_without_any_setup() {
        if std::env::var("STCLIENT_MS_CLIENT_ID").is_ok_and(|v| !v.is_empty()) { return; }
        let root = std::env::temp_dir().join(format!("stclient-msid-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let p = Paths { root: root.clone() };
        assert_eq!(client_id(&p).unwrap(), DEFAULT_MS_CLIENT_ID, "fresh install: STClient's own app");
        std::fs::write(root.join("config.json"), r#"{"ms_client_id": "  "}"#).unwrap();
        assert_eq!(client_id(&p).unwrap(), DEFAULT_MS_CLIENT_ID, "a blank setting means the default");
        std::fs::write(root.join("config.json"), r#"{"ms_client_id": "my-own-app"}"#).unwrap();
        assert_eq!(client_id(&p).unwrap(), "my-own-app", "Settings → Advanced still overrides it");
        let _ = std::fs::remove_dir_all(&root);
    }
}
