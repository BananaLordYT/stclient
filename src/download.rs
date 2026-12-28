use anyhow::{bail, Context, Result};
use futures::{stream, StreamExt};
use sha1::{Digest, Sha1};
use std::{collections::HashSet, path::PathBuf};

const CONCURRENCY: usize = 16;
const RETRIES: usize = 3;

pub struct Job {
    pub url: String,
    pub dest: PathBuf,
    pub sha1: Option<String>,
    pub size: Option<u64>,
}

pub fn sha1_hex(data: &[u8]) -> String {
    hex::encode(Sha1::digest(data))
}

/// Skip files that already exist with the right size; `verify` also re-hashes them (repair mode).
async fn needs_download(job: &Job, verify: bool) -> bool {
    let Ok(meta) = tokio::fs::metadata(&job.dest).await else { return true };
    if job.size.is_some_and(|s| s != meta.len()) { return true; }
    if verify {
        if let Some(h) = &job.sha1 {
            return match tokio::fs::read(&job.dest).await {
                Ok(b) => &sha1_hex(&b) != h,
                Err(_) => true,
            };
        }
    }
    false
}

async fn fetch_one(http: &reqwest::Client, job: &Job) -> Result<()> {
    if let Some(p) = job.dest.parent() { tokio::fs::create_dir_all(p).await?; }
    let mut last = None;
    for _ in 0..RETRIES {
        let attempt = async {
            let bytes = http.get(&job.url).send().await?.error_for_status()?.bytes().await?;
            if let Some(h) = &job.sha1 {
                if &sha1_hex(&bytes) != h { bail!("hash mismatch"); }
            }
            let mut part = job.dest.clone().into_os_string();
            part.push(format!(".{}.part", crate::paths::unique())); // two downloads of one file must not share it
            let part = PathBuf::from(part);
            tokio::fs::write(&part, &bytes).await?;
            tokio::fs::rename(&part, &job.dest).await?;
            anyhow::Ok(())
        }
        .await;
        match attempt {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap()).with_context(|| format!("downloading {}", job.url))
}

/// Parallel, hash-verified, resumable-by-skipping downloads.
pub async fn download_all(http: &reqwest::Client, mut jobs: Vec<Job>, verify: bool, label: &str) -> Result<()> {
    let mut seen = HashSet::new();
    jobs.retain(|j| seen.insert(j.dest.clone()));
    let total = jobs.len();
    if total == 0 { return Ok(()); }
    let task = crate::progress::start(label.to_string(), total as u64);
    let mut done = 0usize;
    let mut s = stream::iter(jobs)
        .map(|job| {
            let http = http.clone();
            async move {
                if needs_download(&job, verify).await { fetch_one(&http, &job).await } else { Ok(()) }
            }
        })
        .buffer_unordered(CONCURRENCY);
    while let Some(r) = s.next().await {
        r?;
        done += 1;
        task.set(done as u64, total as u64);
        if done % 25 == 0 || done == total { eprint!("\r{label}: {done}/{total}"); }
    }
    eprintln!();
    Ok(())
}
