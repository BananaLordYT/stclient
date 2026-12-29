pub mod archive;
pub mod banners;
pub mod auth;
pub mod community;
pub mod detect;
pub mod device;
pub mod discord;
pub mod download;
pub mod importer;
pub mod install;
pub mod instance;
pub mod java;
pub mod launch;
pub mod library;
pub mod loader;
pub mod manifest;
pub mod migrate;
pub mod mods;
pub mod search;
pub mod mrpack;
pub mod paths;
pub mod progress;
pub mod realtime;
pub mod recent;
pub mod shared;
pub mod social_mod;
pub mod crash;
pub mod backup;
pub mod skin;
pub mod updater;

use std::time::Duration;

pub fn http_client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("STClient/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .build()?)
}

/// Starts a console program (Java) without a terminal window popping up on Windows.
/// Its output can still be read through pipes. Does nothing on other systems.
pub fn hide_console(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}
