pub mod auth;
pub mod community;
pub mod download;
pub mod install;
pub mod instance;
pub mod java;
pub mod launch;
pub mod library;
pub mod loader;
pub mod manifest;
pub mod mods;
pub mod paths;
pub mod skin;

use std::time::Duration;

pub fn http_client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("STClient/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .build()?)
}
