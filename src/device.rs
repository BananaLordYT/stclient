//! Device identifier for device bans.
//!
//! The hash is derived from the operating system's install identity (Linux /etc/machine-id,
//! Windows MachineGuid), never from a value STClient itself writes, so deleting STClient's files
//! does not change it. The server pairs it with the caller's IP, which the client cannot forge
//! (see supabase/functions/device-check). No client-side identifier is tamper-proof on its own;
//! the combination is what makes evasion costly.
use sha2::{Digest, Sha256};

const SALT: &str = "stclient-device-v1";

#[cfg(target_os = "linux")]
fn machine_id() -> Option<String> {
    ["/etc/machine-id", "/var/lib/dbus/machine-id"]
        .iter()
        .find_map(|p| std::fs::read_to_string(p).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(windows)]
fn machine_id() -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("reg")
        .args(["query", r"HKLM\SOFTWARE\Microsoft\Cryptography", "/v", "MachineGuid"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().find(|l| l.contains("MachineGuid")).and_then(|l| l.split_whitespace().last()).map(String::from)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn machine_id() -> Option<String> { None }

/// 64 hex chars. Falls back to host name + user when the OS has no machine id (rare).
pub fn device_hash() -> String {
    let base = machine_id().unwrap_or_else(|| {
        let host = std::env::var("HOSTNAME").or_else(|_| std::env::var("COMPUTERNAME")).unwrap_or_default();
        let user = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
        format!("fallback:{host}:{user}")
    });
    hex::encode(Sha256::digest(format!("{SALT}:{base}").as_bytes()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn stable_and_hex() {
        let a = super::device_hash();
        assert_eq!(a, super::device_hash());
        assert_eq!(a.len(), 64);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
