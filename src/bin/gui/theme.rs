//! Appearance: theme (System / Light / Dark), primary + secondary colours, fonts, navigation placement.
use eframe::egui::{self, Color32, FontFamily, FontId, Stroke, TextStyle};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use stclient::paths::Paths;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ThemeMode { #[default] System, Light, Dark }

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum NavPos { #[default] Left, Right, Top, Bottom }

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FontChoice { #[default] Default, Minecraft, Minecraftia, Custom }

/// Persisted GUI settings (<data dir>/gui.json). Unknown/old fields are ignored, missing ones default.
#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeMode,
    #[serde(alias = "accent")]
    pub primary: [u8; 3],
    pub secondary: [u8; 3],
    pub font: FontChoice,
    pub nav: NavPos,
    pub animations: bool,
    pub compact: bool,
    /// Opacity of the content area over a custom background image (60–255).
    pub panel_alpha: u8,
    pub offline_name: String,
    pub setup_done: bool,
    pub selected_instance: Option<String>,
    pub recent: Vec<String>,
    /// Discord Rich Presence ("Playing … in STClient").
    pub discord_rpc: bool,
    /// Show my STClient username in the Discord status (so people can add me).
    pub discord_show_name: bool,
    /// Show the server I'm on in the Discord status.
    pub discord_show_server: bool,
    /// Version (date) of the Terms of Service + Privacy Policy the user accepted; empty = not yet.
    pub terms_accepted: String,
    /// Add the STClient Social mod (in-game friends and chat) to Fabric and Quilt instances.
    pub social_mod: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            primary: [67, 160, 71],    // green accent
            secondary: [120, 124, 130], // gray
            font: FontChoice::Default,
            nav: NavPos::Left,
            animations: true,
            compact: false,
            panel_alpha: 200,
            offline_name: "Player".into(),
            setup_done: false,
            selected_instance: None,
            recent: vec![],
            discord_rpc: true,
            discord_show_name: true,
            discord_show_server: true,
            terms_accepted: String::new(),
            social_mod: true,
        }
    }
}

impl Settings {
    pub fn load(paths: &Paths) -> Self {
        std::fs::read(paths.root.join("gui.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub fn save(&self, paths: &Paths) -> anyhow::Result<()> {
        std::fs::create_dir_all(&paths.root)?;
        let tmp = paths.root.join("gui.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, paths.root.join("gui.json"))?;
        Ok(())
    }
    pub fn primary(&self) -> Color32 { rgb(self.primary) }
    pub fn secondary(&self) -> Color32 { rgb(self.secondary) }
    pub fn touch_recent(&mut self, name: &str) {
        self.recent.retain(|n| n != name);
        self.recent.insert(0, name.to_string());
        self.recent.truncate(8);
    }
}

pub fn rgb(c: [u8; 3]) -> Color32 { Color32::from_rgb(c[0], c[1], c[2]) }

/// Colours the UI code uses directly (everything else comes from egui's Visuals).
#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub primary: Color32,
    pub secondary: Color32,
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub weak: Color32,
    pub danger: Color32,
    pub warn: Color32,
    pub ok: Color32,
    pub chrome: Color32,
}

pub fn palette(st: &Settings, dark: bool) -> Palette {
    let primary = st.primary();
    let secondary = st.secondary();
    if dark {
        Palette {
            dark, primary, secondary,
            bg: Color32::from_rgb(24, 26, 28),
            panel: Color32::from_rgb(31, 34, 37),
            card: Color32::from_rgb(38, 41, 45),
            card_hover: Color32::from_rgb(46, 50, 55),
            border: Color32::from_rgb(56, 60, 66),
            text: Color32::from_rgb(236, 238, 240),
            weak: Color32::from_rgb(160, 165, 172),
            danger: Color32::from_rgb(229, 83, 75),
            warn: Color32::from_rgb(240, 180, 60),
            ok: Color32::from_rgb(102, 187, 106),
            chrome: Color32::from_rgb(20, 22, 24),
        }
    } else {
        Palette {
            dark, primary, secondary,
            bg: Color32::from_rgb(243, 244, 246),
            panel: Color32::WHITE,
            card: Color32::WHITE,
            card_hover: Color32::from_rgb(248, 249, 250),
            border: Color32::from_rgb(222, 225, 229),
            text: Color32::from_rgb(28, 30, 33),
            weak: Color32::from_rgb(105, 110, 118),
            danger: Color32::from_rgb(211, 47, 47),
            warn: Color32::from_rgb(200, 130, 0),
            ok: Color32::from_rgb(56, 142, 60),
            chrome: Color32::from_rgb(232, 234, 237),
        }
    }
}

fn visuals(p: &Palette, compact: bool) -> egui::Visuals {
    let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.override_text_color = None; // text colour comes from the widget states below
    v.panel_fill = p.bg;
    v.window_fill = p.panel;
    v.extreme_bg_color = if p.dark { Color32::from_rgb(20, 22, 24) } else { Color32::from_rgb(250, 250, 251) };
    v.faint_bg_color = p.card_hover;
    v.selection.bg_fill = p.primary;
    v.selection.stroke = Stroke::new(1.0f32, Color32::WHITE);
    v.hyperlink_color = p.primary;
    v.window_stroke = Stroke::new(1.0f32, p.border);
    v.window_shadow = egui::epaint::Shadow { offset: egui::vec2(0.0, 8.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(if p.dark { 120 } else { 40 }) };
    v.popup_shadow = egui::epaint::Shadow { offset: egui::vec2(0.0, 4.0), blur: 12.0, spread: 0.0, color: Color32::from_black_alpha(if p.dark { 100 } else { 30 }) };
    let r = egui::Rounding::same(if compact { 4.0 } else { 6.0 });
    v.widgets.noninteractive.bg_fill = p.card;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0f32, p.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0f32, p.text);
    v.widgets.inactive.bg_fill = p.card_hover;
    v.widgets.inactive.weak_bg_fill = if p.dark { Color32::from_rgb(48, 52, 57) } else { Color32::from_rgb(236, 238, 241) };
    v.widgets.inactive.bg_stroke = Stroke::new(1.0f32, p.border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0f32, p.text);
    v.widgets.hovered.weak_bg_fill = if p.dark { Color32::from_rgb(58, 63, 69) } else { Color32::from_rgb(226, 230, 234) };
    v.widgets.hovered.bg_fill = v.widgets.hovered.weak_bg_fill;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0f32, p.primary);
    v.widgets.hovered.fg_stroke = Stroke::new(1.5f32, p.text);
    v.widgets.active.weak_bg_fill = p.primary.gamma_multiply(0.85);
    v.widgets.active.bg_fill = p.primary;
    v.widgets.active.bg_stroke = Stroke::new(1.0f32, p.primary);
    v.widgets.active.fg_stroke = Stroke::new(1.5f32, p.text); // also egui's "strong" text colour
    v.widgets.open.weak_bg_fill = v.widgets.hovered.weak_bg_fill;
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.rounding = r;
    }
    v.window_rounding = egui::Rounding::same(10.0);
    v.menu_rounding = egui::Rounding::same(8.0);
    v
}

/// Applies colours, spacing and animation speed for both light and dark, and the theme preference.
pub fn apply(ctx: &egui::Context, st: &Settings) {
    for (theme, dark) in [(egui::Theme::Dark, true), (egui::Theme::Light, false)] {
        let p = palette(st, dark);
        ctx.set_visuals_of(theme, visuals(&p, st.compact));
        let mut style = (*ctx.style_of(theme)).clone();
        style.visuals = visuals(&p, st.compact);
        style.spacing.item_spacing = if st.compact { egui::vec2(6.0, 4.0) } else { egui::vec2(8.0, 7.0) };
        style.spacing.button_padding = if st.compact { egui::vec2(8.0, 3.0) } else { egui::vec2(12.0, 6.0) };
        style.spacing.interact_size.y = if st.compact { 24.0 } else { 30.0 };
        style.animation_time = if st.animations { 0.16 } else { 0.0 };
        style.text_styles = [
            (TextStyle::Heading, FontId::new(22.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(14.5, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(14.5, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(12.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
        ].into();
        ctx.set_style_of(theme, style);
    }
    ctx.set_theme(match st.theme {
        ThemeMode::System => egui::ThemePreference::System,
        ThemeMode::Light => egui::ThemePreference::Light,
        ThemeMode::Dark => egui::ThemePreference::Dark,
    });
}

/// "Minecraft" by CraftronGaming (free font), built into the launcher.
const MINECRAFT_FONT: &[u8] = include_bytes!("../../../assets/fonts/Minecraft.ttf");

pub fn fonts_dir(paths: &Paths) -> PathBuf { paths.root.join("fonts") }

/// Minecraftia is not bundled (it is a third-party font). It is used when installed on the system
/// or imported once into STClient's fonts folder.
pub fn find_minecraftia(paths: &Paths) -> Option<PathBuf> {
    let mut dirs = vec![fonts_dir(paths)];
    if let Some(b) = directories::BaseDirs::new() {
        dirs.push(b.home_dir().join(".local/share/fonts"));
        dirs.push(b.home_dir().join(".fonts"));
        dirs.push(b.data_local_dir().join("Microsoft/Windows/Fonts"));
    }
    dirs.extend([PathBuf::from("/usr/share/fonts"), PathBuf::from("/usr/local/share/fonts"), PathBuf::from(r"C:\Windows\Fonts")]);
    for d in dirs { if let Some(p) = find_font_in(&d, "minecraftia", 3) { return Some(p); } }
    None
}

fn find_font_in(dir: &Path, needle: &str, depth: u32) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        let n = e.file_name().to_string_lossy().to_ascii_lowercase();
        if p.is_dir() && depth > 0 { if let Some(f) = find_font_in(&p, needle, depth - 1) { return Some(f); } }
        else if n.contains(needle) && (n.ends_with(".ttf") || n.ends_with(".otf")) { return Some(p); }
    }
    None
}

pub fn custom_font_path(paths: &Paths) -> PathBuf { fonts_dir(paths).join("custom.ttf") }

/// Copies a font file into STClient's fonts folder after checking it is a TrueType/OpenType font.
pub fn import_font(paths: &Paths, src: &Path, as_name: &str) -> anyhow::Result<PathBuf> {
    let bytes = std::fs::read(src)?;
    let sig = bytes.get(0..4).unwrap_or(&[]);
    let ok = sig == [0, 1, 0, 0] || sig == b"OTTO" || sig == b"true" || sig == b"ttcf";
    if !ok { anyhow::bail!("that file is not a TrueType or OpenType font"); }
    if bytes.len() > 20 << 20 { anyhow::bail!("font file is too large"); }
    std::fs::create_dir_all(fonts_dir(paths))?;
    let out = fonts_dir(paths).join(as_name);
    std::fs::write(&out, bytes)?;
    Ok(out)
}

/// Puts a font first for all text; the default fonts stay as fallback for symbols, accents and emoji it lacks.
fn use_font(fonts: &mut egui::FontDefinitions, data: egui::FontData) {
    fonts.font_data.insert("user".into(), data);
    for fam in [FontFamily::Proportional, FontFamily::Monospace] { fonts.families.entry(fam).or_default().insert(0, "user".into()); }
}

/// Installs the selected font for all text. Returns an error message if the font could not be used.
pub fn apply_font(ctx: &egui::Context, paths: &Paths, st: &Settings) -> Option<String> {
    let mut fonts = egui::FontDefinitions::default();
    let (path, label) = match st.font {
        FontChoice::Default => { ctx.set_fonts(fonts); return None; }
        FontChoice::Minecraft => {
            use_font(&mut fonts, egui::FontData::from_static(MINECRAFT_FONT));
            ctx.set_fonts(fonts);
            return None;
        }
        FontChoice::Minecraftia => (find_minecraftia(paths), "Minecraftia"),
        FontChoice::Custom => (Some(custom_font_path(paths)).filter(|p| p.exists()), "custom font"),
    };
    let Some(path) = path else { ctx.set_fonts(fonts); return Some(format!("{label} is not installed; using the default font")); };
    match std::fs::read(&path) {
        Ok(bytes) => {
            use_font(&mut fonts, egui::FontData::from_owned(bytes));
            ctx.set_fonts(fonts);
            None
        }
        Err(e) => { ctx.set_fonts(fonts); Some(format!("could not read {label}: {e}")) }
    }
}
