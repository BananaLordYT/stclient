//! Process-wide registry of long-running tasks (downloads, installs, imports, exports, uploads).
//! Core code reports progress here; the GUI reads a snapshot every frame and the CLI ignores it.
use std::{
    collections::BTreeMap,
    sync::{atomic::{AtomicU64, Ordering}, Mutex, OnceLock},
    time::Instant,
};

#[derive(Clone, Debug)]
pub struct Task {
    pub id: u64,
    pub label: String,
    pub done: u64,
    pub total: u64, // 0 = unknown (indeterminate)
    pub started: Instant,
}

impl Task {
    pub fn fraction(&self) -> Option<f32> {
        if self.total == 0 { None } else { Some((self.done as f32 / self.total as f32).clamp(0.0, 1.0)) }
    }
}

fn reg() -> &'static Mutex<BTreeMap<u64, Task>> {
    static R: OnceLock<Mutex<BTreeMap<u64, Task>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(BTreeMap::new()))
}
static NEXT: AtomicU64 = AtomicU64::new(1);

/// A running task. Removed from the registry when dropped, so errors and panics clean up too.
pub struct Handle(u64);

impl Handle {
    pub fn set(&self, done: u64, total: u64) {
        if let Some(t) = reg().lock().unwrap().get_mut(&self.0) { t.done = done; t.total = total; }
    }
    pub fn add(&self, n: u64) {
        if let Some(t) = reg().lock().unwrap().get_mut(&self.0) { t.done += n; }
    }
    pub fn label(&self, label: impl Into<String>) {
        if let Some(t) = reg().lock().unwrap().get_mut(&self.0) { t.label = label.into(); }
    }
}

impl Drop for Handle {
    fn drop(&mut self) { reg().lock().unwrap().remove(&self.0); }
}

pub fn start(label: impl Into<String>, total: u64) -> Handle {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    reg().lock().unwrap().insert(id, Task { id, label: label.into(), done: 0, total, started: Instant::now() });
    Handle(id)
}

pub fn snapshot() -> Vec<Task> {
    reg().lock().unwrap().values().cloned().collect()
}
