//! Skins. Microsoft accounts: Mojang's skin API (changes the real skin everyone sees).
//! Offline accounts: a local resource pack that replaces the default skins at launch.
use crate::{instance::Instance, paths::Paths};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::{io::Write, path::{Path, PathBuf}};

const API: &str = "https://api.minecraftservices.com/minecraft/profile";
const PACK_ENTRY: &str = "file/STClientSkin.zip";
// supported_formats covers every pack format; the pack is also force-enabled in options.txt.
const MCMETA: &str = r#"{"pack":{"pack_format":15,"description":"STClient local skin","supported_formats":{"min_inclusive":1,"max_inclusive":999}}}"#;
const DEFAULTS: [&str; 9] = ["steve", "alex", "ari", "efe", "kai", "makena", "noor", "sunny", "zuri"];

pub struct SkinInfo {
    pub url: String,
    pub slim: bool,
}

pub fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 24 || &b[..8] != b"\x89PNG\r\n\x1a\n" { return None; }
    Some((u32::from_be_bytes(b[16..20].try_into().ok()?), u32::from_be_bytes(b[20..24].try_into().ok()?)))
}

/// Mojang accepts 64x64 (and legacy 64x32) PNGs up to 24 KB.
pub fn validate(b: &[u8]) -> Result<()> {
    let (w, h) = png_size(b).context("that is not a PNG file")?;
    if w != 64 || !(h == 64 || h == 32) { bail!("a skin must be 64x64 (or legacy 64x32); this image is {w}x{h}"); }
    if b.len() > 24 * 1024 { bail!("skin file is too large (max 24 KB)"); }
    Ok(())
}

// ---------- Microsoft accounts ----------

pub async fn current(http: &reqwest::Client, token: &str) -> Result<Option<SkinInfo>> {
    let v: Value = http.get(API).bearer_auth(token).send().await?.error_for_status()?.json().await?;
    Ok(v["skins"].as_array().into_iter().flatten().find(|s| s["state"] == "ACTIVE").and_then(|s| {
        Some(SkinInfo { url: s["url"].as_str()?.to_string(), slim: s["variant"] == "SLIM" })
    }))
}

pub async fn download(http: &reqwest::Client, url: &str) -> Result<Vec<u8>> {
    Ok(http.get(url).send().await?.error_for_status()?.bytes().await?.to_vec())
}

pub async fn upload(http: &reqwest::Client, token: &str, png: Vec<u8>, slim: bool) -> Result<()> {
    validate(&png)?;
    let form = reqwest::multipart::Form::new()
        .text("variant", if slim { "slim" } else { "classic" })
        .part("file", reqwest::multipart::Part::bytes(png).file_name("skin.png").mime_str("image/png")?);
    let r = http.post(format!("{API}/skins")).bearer_auth(token).multipart(form).send().await?;
    if r.status().as_u16() == 429 { bail!("Mojang is rate limiting skin changes; try again in a minute"); }
    if !r.status().is_success() {
        let t = r.text().await.unwrap_or_default();
        bail!("Mojang rejected the skin: {t}");
    }
    Ok(())
}

pub async fn reset(http: &reqwest::Client, token: &str) -> Result<()> {
    http.delete(format!("{API}/skins/active")).bearer_auth(token).send().await?.error_for_status()?;
    Ok(())
}

// ---------- offline accounts ----------

pub fn local_path(paths: &Paths, name: &str) -> PathBuf {
    let safe: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    paths.root.join("skins").join(format!("offline_{safe}.png"))
}

pub fn save_local(paths: &Paths, name: &str, png: &[u8]) -> Result<()> {
    validate(png)?;
    if png_size(png).map(|s| s.1) != Some(64) { bail!("local skins must be 64x64"); }
    let p = local_path(paths, name);
    std::fs::create_dir_all(p.parent().context("bad path")?)?;
    std::fs::write(p, png)?;
    Ok(())
}

pub fn clear_local(paths: &Paths, name: &str) -> Result<()> {
    let _ = std::fs::remove_file(local_path(paths, name));
    Ok(())
}

fn quoted_items(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut inq) = (vec![], String::new(), false);
    for c in s.chars() {
        if c == '"' {
            if inq { out.push(std::mem::take(&mut cur)); }
            inq = !inq;
        } else if inq {
            cur.push(c);
        }
    }
    out
}

fn set_pack_option(game: &Path, enable: bool) -> Result<()> {
    let path = game.join("options.txt");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    let idx = lines.iter().position(|l| l.starts_with("resourcePacks:"));
    let mut items = match idx { Some(i) => quoted_items(&lines[i]), None => vec!["vanilla".to_string()] };
    items.retain(|x| x != PACK_ENTRY);
    if enable { items.push(PACK_ENTRY.to_string()); }
    let line = format!("resourcePacks:[{}]", items.iter().map(|i| format!("\"{i}\"")).collect::<Vec<_>>().join(","));
    match idx {
        Some(i) => lines[i] = line,
        None => {
            if !enable { return Ok(()); }
            lines.push(line);
        }
    }
    std::fs::create_dir_all(game)?;
    std::fs::write(&path, lines.join("\n") + "\n")?;
    Ok(())
}

/// Called before launching with an offline account: (re)builds the skin pack, or removes it
/// when no local skin is set.
pub fn prepare_local_pack(paths: &Paths, inst: &Instance, username: &str) -> Result<()> {
    let game = inst.game_dir(paths);
    let packs = game.join("resourcepacks");
    let zip_path = packs.join("STClientSkin.zip");
    let skin = local_path(paths, username);
    if !skin.exists() {
        let _ = std::fs::remove_file(&zip_path);
        return set_pack_option(&game, false);
    }
    let png = std::fs::read(&skin)?;
    std::fs::create_dir_all(&packs)?;
    let mut z = zip::ZipWriter::new(std::fs::File::create(&zip_path)?);
    let opts = zip::write::SimpleFileOptions::default();
    z.start_file("pack.mcmeta", opts)?;
    z.write_all(MCMETA.as_bytes())?;
    // Offline players get a default skin chosen from their UUID; replace every default so
    // the right one is always covered (1.19.3+ layout, plus the older steve/alex paths).
    for name in DEFAULTS {
        for dir in ["wide", "slim"] {
            z.start_file(format!("assets/minecraft/textures/entity/player/{dir}/{name}.png"), opts)?;
            z.write_all(&png)?;
        }
    }
    for legacy in ["steve", "alex"] {
        z.start_file(format!("assets/minecraft/textures/entity/{legacy}.png"), opts)?;
        z.write_all(&png)?;
    }
    z.finish()?;
    set_pack_option(&game, true)
}
