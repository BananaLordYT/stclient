//! One module per navigation section.
pub mod admin;
pub mod content;
pub mod game;
pub mod likes;
pub mod home;
pub mod instances;
pub mod library;
pub mod migrate;
pub mod settings;
pub mod social;
pub mod storage;
pub mod terms;

use eframe::egui::{self, RichText};

/// Page header: big title + optional subtitle, with room for actions on the right.
pub fn header(ui: &mut egui::Ui, p: &crate::theme::Palette, title: &str, sub: &str, right: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(title).size(24.0).strong().color(p.text));
            if !sub.is_empty() { ui.label(RichText::new(sub).color(p.weak)); }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right);
    });
    ui.add_space(10.0);
}

/// Combo box of Minecraft versions (releases, optionally snapshots).
pub fn version_combo(ui: &mut egui::Ui, id: &str, value: &mut String, releases: &[String], snapshots: &[String], show_snap: &mut bool) {
    egui::ComboBox::from_id_salt(id).selected_text(if value.is_empty() { "choose…".to_string() } else { value.clone() }).height(300.0).show_ui(ui, |ui| {
        ui.checkbox(show_snap, "show snapshots");
        let list: Vec<&String> = if *show_snap { snapshots.iter().chain(releases.iter()).collect() } else { releases.iter().collect() };
        for v in list { ui.selectable_value(value, v.clone(), v); }
    });
}

pub fn loader_combo(ui: &mut egui::Ui, id: &str, value: &mut Option<String>) {
    let label = value.clone().unwrap_or_else(|| "Vanilla".into());
    egui::ComboBox::from_id_salt(id).selected_text(cap(&label)).show_ui(ui, |ui| {
        ui.selectable_value(value, None, "Vanilla");
        for l in ["fabric", "quilt", "forge", "neoforge"] { ui.selectable_value(value, Some(l.to_string()), cap(l)); }
    });
}

pub fn cap(s: &str) -> String {
    match s { "neoforge" => "NeoForge".into(), _ => { let mut c = s.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() } }
}

pub fn fmt_size(b: u64) -> String {
    match b { 0..=1023 => format!("{b} B"), 1024..=1048575 => format!("{:.0} KB", b as f64 / 1024.0), _ => format!("{:.1} MB", b as f64 / 1048576.0) }
}

pub fn fmt_playtime(s: u64) -> String {
    if s < 60 { "never played".into() } else if s < 3600 { format!("{} min played", s / 60) } else { format!("{:.1} h played", s as f64 / 3600.0) }
}

/// Opens a folder in the system file manager.
pub fn open_folder(path: &std::path::Path) {
    let _ = std::fs::create_dir_all(path);
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(not(windows))]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

pub fn open_url(url: &str) {
    #[cfg(windows)]
    let _ = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    #[cfg(not(windows))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}
