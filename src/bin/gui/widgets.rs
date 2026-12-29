//! Reusable widgets with lightweight animations (all driven by egui's animation helpers, so idle
//! frames cost nothing and nothing repaints unless something is moving).
use crate::theme::Palette;
use eframe::egui::{self, Color32, ColorImage, Id, Rect, Response, RichText, Sense, Stroke, TextureHandle, Ui, Vec2};
use std::collections::HashMap;

pub fn card(p: &Palette) -> egui::Frame {
    egui::Frame::none().fill(p.card).rounding(10.0).inner_margin(14.0).stroke(Stroke::new(1.0f32, p.border))
}

/// A row with actions on the right and content on the left. The actions are laid out first, so
/// the content only gets the width that is really left and never runs underneath the buttons.
/// Text inside `content` should wrap or truncate (`Label::truncate`/`wrap`).
pub fn row_with_actions<R>(ui: &mut Ui, align: egui::Align, actions: impl FnOnce(&mut Ui), content: impl FnOnce(&mut Ui) -> R) -> R {
    ui.with_layout(egui::Layout::right_to_left(align), |ui| {
        actions(ui);
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::left_to_right(align), |ui| {
            ui.set_max_width(ui.available_width());
            content(ui)
        }).inner
    }).inner
}

/// Paints one line of text no wider than `max_w`, cut with "…" when it does not fit.
pub fn paint_text_fit(painter: &egui::Painter, pos: egui::Pos2, align: egui::Align2, text: String, font: egui::FontId, color: Color32, max_w: f32) -> Rect {
    let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
    job.wrap = egui::text::TextWrapping { max_width: max_w.max(10.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    let galley = painter.layout_job(job);
    let rect = align.anchor_size(pos, galley.size());
    painter.galley(rect.min, galley, color);
    rect
}

/// In a `horizontal_wrapped` row: starts a new line when the next `need` pixels do not fit.
/// Needed before ComboBoxes and other compound widgets, which egui does not wrap by itself.
pub fn fit(ui: &mut Ui, need: f32) {
    if ui.available_size_before_wrap().x < need && ui.cursor().min.x > ui.max_rect().min.x + 1.0 { ui.end_row(); }
}

/// Width of a ComboBox button as egui lays it out (for `fit`).
pub fn combo_w(ui: &Ui) -> f32 { ui.spacing().combo_width + ui.spacing().item_spacing.x + 4.0 }

/// A label that is cut with "…" instead of running into what is next to it.
pub fn trunc(ui: &mut Ui, text: impl Into<egui::WidgetText>) -> Response {
    ui.add(egui::Label::new(text).truncate())
}

/// Longer text on a single line, cut with "…" when it does not fit; hovering then shows all of it.
pub fn one_line(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let text = text.trim();
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut job = egui::text::LayoutJob::simple_singleline(line, egui::TextStyle::Body.resolve(ui.style()), color);
    job.wrap = egui::text::TextWrapping { max_width: ui.available_width().max(10.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    let galley = ui.fonts(|f| f.layout_job(job));
    let cut = galley.elided || text.contains('\n');
    let (rect, resp) = ui.allocate_exact_size(galley.size(), Sense::hover());
    ui.painter().galley(rect.min, galley, color);
    if !cut { return resp; }
    resp.on_hover_ui(|ui| {
        // very long texts get a wider tooltip, so that they still fit on the screen
        ui.set_max_width(if text.len() > 1200 { 800.0 } else { 460.0 });
        ui.label(text);
    })
}

pub fn subtle(p: &Palette) -> egui::Frame {
    egui::Frame::none().fill(p.card_hover).rounding(8.0).inner_margin(10.0)
}

fn shade(c: Color32, f: f32) -> Color32 {
    let m = |x: u8| ((x as f32) * f).clamp(0.0, 255.0) as u8;
    Color32::from_rgb(m(c.r()), m(c.g()), m(c.b()))
}

/// Filled button with hover/press animation.
pub fn filled(ui: &mut Ui, text: impl Into<String>, fill: Color32, enabled: bool) -> Response {
    let text: String = text.into();
    let galley = ui.painter().layout_no_wrap(text.clone(), egui::TextStyle::Button.resolve(ui.style()), Color32::WHITE);
    let pad = ui.spacing().button_padding;
    let size = Vec2::new(galley.size().x + pad.x * 2.0 + 6.0, ui.spacing().interact_size.y.max(galley.size().y + pad.y * 2.0));
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let hover = ui.ctx().animate_bool_with_time(resp.id.with("h"), enabled && resp.hovered(), 0.12);
    let press = ui.ctx().animate_bool_with_time(resp.id.with("p"), enabled && resp.is_pointer_button_down_on(), 0.06);
    let base = if enabled { fill } else { lerp_col(fill, ui.visuals().widgets.inactive.weak_bg_fill, 0.6) };
    let col = shade(base, 1.0 + 0.12 * hover - 0.12 * press);
    let r = rect.shrink(press * 1.0);
    ui.painter().rect_filled(r.translate(egui::vec2(0.0, 2.0 - press * 2.0)), 6.0, shade(base, 0.7)); // bottom edge (blocky depth)
    ui.painter().rect_filled(r, 6.0, col);
    let text_col = if enabled { Color32::WHITE } else { Color32::from_white_alpha(200) };
    ui.painter().galley(r.center() - galley.size() / 2.0, galley, text_col);
    if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp }
}

pub fn primary(ui: &mut Ui, p: &Palette, text: impl Into<String>) -> Response { filled(ui, text, p.primary, true) }
pub fn primary_if(ui: &mut Ui, p: &Palette, text: impl Into<String>, enabled: bool) -> Response { filled(ui, text, p.primary, enabled) }
pub fn danger(ui: &mut Ui, p: &Palette, text: impl Into<String>) -> Response { filled(ui, text, p.danger, true) }

/// Colours of the pixel-art PLAY button (measured from the reference image).
#[derive(Clone, Copy)]
pub struct PlayColors { pub main: Color32, pub main_bottom: Color32, pub bright: Color32, pub side: Color32, pub bottom: Color32, pub text_shadow: Color32 }

pub const PLAY_GREEN: PlayColors = PlayColors {
    main: Color32::from_rgb(0, 180, 54), main_bottom: Color32::from_rgb(0, 165, 59), bright: Color32::from_rgb(36, 220, 52),
    side: Color32::from_rgb(1, 142, 42), bottom: Color32::from_rgb(0, 96, 39), text_shadow: Color32::from_rgb(2, 47, 23),
};
pub const KILL_RED: PlayColors = PlayColors {
    main: Color32::from_rgb(206, 32, 32), main_bottom: Color32::from_rgb(190, 26, 30), bright: Color32::from_rgb(244, 78, 66),
    side: Color32::from_rgb(160, 22, 24), bottom: Color32::from_rgb(108, 12, 16), text_shadow: Color32::from_rgb(52, 6, 8),
};

/// Blocky 2-unit-stroke letters of the PLAY button, as (x, y, w, h) rectangles in pixel units
/// on a 7-unit-tall grid. Returns the glyph width, or None for letters it does not have.
fn play_glyph(c: char) -> Option<(f32, &'static [(f32, f32, f32, f32)])> {
    Some(match c.to_ascii_uppercase() {
        'P' => (5.0, &[(0.0, 0.0, 5.0, 1.0), (0.0, 0.0, 2.0, 7.0), (3.0, 0.0, 2.0, 4.0), (0.0, 3.0, 5.0, 1.0)]),
        'L' => (5.0, &[(0.0, 0.0, 2.0, 7.0), (0.0, 5.0, 5.0, 2.0)]),
        'A' => (5.0, &[(0.0, 0.0, 5.0, 1.0), (0.0, 0.0, 2.0, 7.0), (3.0, 0.0, 2.0, 7.0), (0.0, 3.0, 5.0, 1.0)]),
        'Y' => (5.0, &[(0.0, 0.0, 2.0, 3.0), (3.0, 0.0, 2.0, 3.0), (0.0, 2.0, 5.0, 1.0), (1.5, 2.0, 2.0, 5.0)]),
        'K' => (5.0, &[(0.0, 0.0, 2.0, 7.0), (3.0, 0.0, 2.0, 2.0), (2.0, 2.0, 2.0, 1.0), (2.0, 3.0, 1.0, 1.0), (2.0, 4.0, 2.0, 1.0), (3.0, 5.0, 2.0, 2.0)]),
        'I' => (2.0, &[(0.0, 0.0, 2.0, 7.0)]),
        ' ' => (2.0, &[]),
        _ => return None,
    })
}

/// The big pixel-art PLAY button (green), drawn to match the reference artwork at any size.
pub fn play_button(ui: &mut Ui, p: &Palette, label: &str, enabled: bool, width: f32) -> Response {
    pixel_button(ui, p, label, enabled, width, PLAY_GREEN)
}

/// The same button in red (KILL while the game runs).
pub fn kill_button(ui: &mut Ui, p: &Palette, label: &str, enabled: bool, width: f32) -> Response {
    pixel_button(ui, p, label, enabled, width, KILL_RED)
}

pub fn pixel_button(ui: &mut Ui, p: &Palette, label: &str, enabled: bool, width: f32, col: PlayColors) -> Response {
    // reference: 1878 x 430 px button, 24 px letter units; everything below is in those pixels * h
    let height = (width * 430.0 / 1878.0).round();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height + 3.0), if enabled { Sense::click() } else { Sense::hover() });
    let hover = ui.ctx().animate_bool_with_time(resp.id.with("h"), enabled && resp.hovered(), 0.12);
    let press = ui.ctx().animate_bool_with_time(resp.id.with("p"), enabled && resp.is_pointer_button_down_on(), 0.05);
    let tone = |c: Color32| {
        let c = if enabled { c } else { lerp_col(c, p.secondary, 0.65) };
        shade(c, 1.0 + 0.08 * hover - 0.08 * press)
    };
    let painter = ui.painter();
    let r = Rect::from_min_size(rect.min + egui::vec2(0.0, (press * 3.0).round()), egui::vec2(width, height));
    let h = height / 430.0;
    let (o, c) = (16.0 * h, 22.0 * h); // outline thickness, corner step
    let px = |v: f32| v.round();
    let rr = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(egui::pos2(px(x0), px(y0)), egui::pos2(px(x1), px(y1)));
    // stepped (pixel-rounded) shape: three overlapping rectangles
    let stepped = |a: Rect, step: f32| [
        rr(a.left() + 2.0 * step, a.top(), a.right() - 2.0 * step, a.bottom()),
        rr(a.left() + step, a.top() + step, a.right() - step, a.bottom() - step),
        rr(a.left(), a.top() + 2.0 * step, a.right(), a.bottom() - 2.0 * step),
    ];
    for q in stepped(r, c) { painter.rect_filled(q, 0.0, Color32::BLACK); }
    let inner = r.shrink(o);
    let (il, it, ir, ib) = (inner.left(), inner.top(), inner.right(), inner.bottom());
    let shape = stepped(inner, c);
    // main fill with a slight vertical gradient
    for q in shape {
        let mut mesh = egui::Mesh::default();
        let (ct, cb) = (tone(col.main), tone(col.main_bottom));
        let t = |y: f32| lerp_col(ct, cb, ((y - it) / (ib - it)).clamp(0.0, 1.0));
        mesh.colored_vertex(q.left_top(), t(q.top())); mesh.colored_vertex(q.right_top(), t(q.top()));
        mesh.colored_vertex(q.right_bottom(), t(q.bottom())); mesh.colored_vertex(q.left_bottom(), t(q.bottom()));
        mesh.add_triangle(0, 1, 2); mesh.add_triangle(0, 2, 3);
        painter.add(egui::Shape::mesh(mesh));
    }
    // darker side columns (below the corner) and the dark bottom band
    painter.rect_filled(rr(il, it + 2.0 * c, il + 2.0 * c, ib - 2.0 * c), 0.0, tone(col.side));
    painter.rect_filled(rr(ir - 2.0 * c, it + 2.0 * c, ir, ib - 2.0 * c), 0.0, tone(col.side));
    let band = 35.0 * h;
    painter.rect_filled(rr(il + 2.0 * c, ib - band, ir - 2.0 * c, ib), 0.0, tone(col.bottom));
    painter.rect_filled(rr(il + c, ib - band, il + 2.0 * c, ib - c), 0.0, tone(col.bottom));
    painter.rect_filled(rr(ir - 2.0 * c, ib - band, ir - c, ib - c), 0.0, tone(col.bottom));
    // bright top band, wrapping into the top corners
    painter.rect_filled(rr(il + 2.0 * c, it, ir - 2.0 * c, it + 26.0 * h), 0.0, tone(col.bright));
    painter.rect_filled(rr(il + c, it + c, il + 2.0 * c, it + 2.0 * c), 0.0, tone(col.bright));
    painter.rect_filled(rr(ir - 2.0 * c, it + c, ir - c, it + 2.0 * c), 0.0, tone(col.bright));
    // label: white blocky letters with a dark drop shadow
    let u = 24.0 * h;
    let glyphs: Option<Vec<_>> = label.chars().map(play_glyph).collect();
    match glyphs {
        Some(gs) => {
            let total: f32 = gs.iter().map(|g| g.0).sum::<f32>() + (gs.len().saturating_sub(1)) as f32;
            let x0 = r.center().x - total * u / 2.0;
            let y0 = r.top() + 125.0 * h;
            for (shadow, color) in [(true, tone(col.text_shadow)), (false, if enabled { Color32::WHITE } else { Color32::from_gray(225) })] {
                let mut x = x0;
                for (w, rects) in &gs {
                    for &(gx, gy, gw, gh) in rects.iter() {
                        let dy = if shadow { 0.8 * u } else { 0.0 };
                        painter.rect_filled(rr(x + gx * u, y0 + gy * u + dy, x + (gx + gw) * u, y0 + (gy + gh) * u + dy), 0.0, color);
                    }
                    x += (w + 1.0) * u;
                }
            }
        }
        None => {
            let size = (u * 1.0).max(2.0);
            let w = crate::art::pixel_text_width(label, size);
            crate::art::pixel_text(painter, egui::pos2(r.center().x - w / 2.0, r.center().y - 3.5 * size), label, size, Color32::WHITE, tone(col.text_shadow));
        }
    }
    if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp }
}

/// Three dots, drawn (not a font glyph) so they sit exactly in the middle of `center`.
pub fn paint_dots(painter: &egui::Painter, center: egui::Pos2, color: Color32, size: f32) {
    let r = (size * 0.11).max(1.5);
    for i in [-1.0f32, 0.0, 1.0] { painter.circle_filled(center + egui::vec2(i * size * 0.3, 0.0), r, color); }
}

/// "⋯" menu button with centred dots (replaces menu_button("…")).
pub fn dots_menu<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> Response {
    let r = egui::menu::menu_custom_button(ui, egui::Button::new("").min_size(Vec2::new(30.0, ui.spacing().interact_size.y)), add_contents).response;
    let col = if r.hovered() { ui.visuals().strong_text_color() } else { ui.visuals().text_color() };
    paint_dots(ui.painter(), r.rect.center(), col, 16.0);
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Count badge (unread messages, pending requests).
pub fn badge(painter: &egui::Painter, center: egui::Pos2, n: u64, fill: Color32) {
    if n == 0 { return; }
    let t = if n > 99 { "99+".to_string() } else { n.to_string() };
    let font = egui::FontId::proportional(11.0);
    let g = painter.layout_no_wrap(t, font, Color32::WHITE);
    let w = (g.size().x + 10.0).max(18.0);
    let r = Rect::from_center_size(center, egui::vec2(w, 18.0));
    painter.rect_filled(r, 9.0, fill);
    painter.galley(r.center() - g.size() / 2.0, g, Color32::WHITE);
}

/// Navigation entry. `vertical` = sidebar style (full width); otherwise a compact top/bottom bar item.
pub fn nav_item(ui: &mut Ui, p: &Palette, selected: bool, icon: &str, label: &str, badge_n: u64, vertical: bool, anim: bool) -> Response {
    let size = if vertical { Vec2::new(ui.available_width(), 40.0) } else {
        let g = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(14.5), p.text);
        Vec2::new(g.size().x + 54.0, 36.0)
    };
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let t = if anim { 0.14 } else { 0.0 };
    let hover = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered(), t);
    let sel = ui.ctx().animate_bool_with_time(resp.id.with("s"), selected, t);
    let painter = ui.painter();
    let bg = p.primary.gamma_multiply(0.16 * sel + 0.0);
    if sel > 0.0 { painter.rect_filled(rect, 8.0, bg); }
    if hover > 0.0 && !selected { painter.rect_filled(rect, 8.0, p.card_hover.gamma_multiply(hover)); }
    if sel > 0.0 {
        let bar = if vertical {
            Rect::from_min_size(rect.left_top() + egui::vec2(0.0, rect.height() * (0.5 - 0.3 * sel)), egui::vec2(4.0, rect.height() * 0.6 * sel))
        } else {
            Rect::from_min_size(egui::pos2(rect.center().x - rect.width() * 0.3 * sel, rect.bottom() - 3.0), egui::vec2(rect.width() * 0.6 * sel, 3.0))
        };
        painter.rect_filled(bar, 2.0, p.primary);
    }
    let col = if selected { p.primary } else { lerp_col(p.weak, p.text, hover) };
    let x0 = rect.left() + 14.0 + hover * 2.0;
    painter.text(egui::pos2(x0, rect.center().y), egui::Align2::LEFT_CENTER, icon, egui::FontId::proportional(16.0), col);
    painter.text(egui::pos2(x0 + 26.0, rect.center().y), egui::Align2::LEFT_CENTER, label,
        egui::FontId::proportional(14.5), if selected { p.text } else { col });
    if badge_n > 0 {
        let c = if vertical { egui::pos2(rect.right() - 18.0, rect.center().y) } else { egui::pos2(rect.right() - 8.0, rect.top() + 8.0) };
        badge(painter, c, badge_n, p.danger);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn lerp_col(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// Section tabs with an animated underline. Returns the newly picked tab, if any.
pub fn tabs<T: PartialEq + Copy>(ui: &mut Ui, p: &Palette, id: &str, current: T, items: &[(T, String)]) -> Option<T> {
    let mut picked = None;
    let mut sel_rect = None;
    // wraps onto a second row when the window is too narrow, instead of pushing the page wider
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 14.0);
        for (t, label) in items {
            let selected = *t == current;
            let text = RichText::new(label).size(14.5).color(if selected { p.text } else { p.weak });
            let text = if selected { text.strong() } else { text };
            let r = ui.add(egui::Label::new(text).extend().sense(Sense::click())); // a name never breaks in two
            let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
            let rect = r.rect.expand2(egui::vec2(8.0, 6.0));
            if r.hovered() && !selected { ui.painter().rect_filled(rect, 6.0, p.card_hover); }
            if selected { sel_rect = Some(rect); }
            if r.clicked() && !selected { picked = Some(*t); }
            ui.add_space(14.0);
        }
    });
    if let Some(r) = sel_rect {
        // slide the underline between tabs
        let x = ui.ctx().animate_value_with_time(Id::new(("tabline", id)), r.left(), 0.18);
        let w = ui.ctx().animate_value_with_time(Id::new(("tablinew", id)), r.width(), 0.18);
        ui.painter().rect_filled(Rect::from_min_size(egui::pos2(x, r.bottom() - 1.0), egui::vec2(w, 3.0)), 2.0, p.primary);
    }
    picked
}

/// Determinate (Some) or indeterminate (None) progress bar.
pub fn progress(ui: &mut Ui, p: &Palette, fraction: Option<f32>, height: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, height / 2.0, p.border);
    match fraction {
        Some(f) => {
            let shown = ui.ctx().animate_value_with_time(resp.id, f, 0.25);
            let r = Rect::from_min_size(rect.min, egui::vec2(rect.width() * shown.clamp(0.0, 1.0), height));
            painter.rect_filled(r, height / 2.0, p.primary);
        }
        None => {
            let t = ui.input(|i| i.time) as f32;
            let w = rect.width() * 0.3;
            let x = rect.left() + ((t * 0.8).fract() * (rect.width() + w)) - w;
            let r = Rect::from_min_max(egui::pos2(x.max(rect.left()), rect.top()), egui::pos2((x + w).min(rect.right()), rect.bottom()));
            painter.rect_filled(r, height / 2.0, p.primary);
            ui.ctx().request_repaint();
        }
    }
    resp
}

/// Shimmering placeholder while content loads.
pub fn skeleton(ui: &mut Ui, p: &Palette, size: Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let t = ui.input(|i| i.time) as f32;
    let k = ((t * 2.2).sin() * 0.5 + 0.5) * 0.35;
    let c = lerp_col(p.card_hover, p.border, k);
    ui.painter().rect_filled(rect, 6.0, c);
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
}

pub fn skeleton_cards(ui: &mut Ui, p: &Palette, n: usize, h: f32) {
    for _ in 0..n {
        skeleton(ui, p, Vec2::new(ui.available_width(), h));
        ui.add_space(8.0);
    }
}

pub fn empty_state(ui: &mut Ui, p: &Palette, title: &str, body: &str) {
    ui.add_space(30.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(title).size(17.0).strong().color(p.text));
        ui.label(RichText::new(body).color(p.weak));
    });
    ui.add_space(30.0);
}

pub fn status_color(p: &Palette, online: bool, playing: bool) -> Color32 {
    if playing { p.primary } else if online { p.ok } else { p.secondary }
}

/// Round avatar: picture if loaded, otherwise initials on a colour derived from the name.
pub fn avatar(ui: &mut Ui, tex: Option<&TextureHandle>, name: &str, size: f32, dot: Option<Color32>) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let painter = ui.painter();
    match tex {
        Some(t) => { crate::art::paint_cover(painter, rect, t, size / 2.0, Color32::WHITE); }
        None => {
            let h = name.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
            let col = Color32::from_rgb(70 + (h % 120) as u8, 90 + ((h >> 8) % 110) as u8, 70 + ((h >> 16) % 120) as u8);
            painter.rect_filled(rect, size / 2.0, col);
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, name.chars().next().unwrap_or('?').to_uppercase().to_string(),
                egui::FontId::proportional(size * 0.5), Color32::WHITE);
        }
    }
    if let Some(c) = dot {
        let d = (size * 0.28).max(8.0);
        let ctr = rect.right_bottom() - egui::vec2(d * 0.45, d * 0.45);
        painter.circle_filled(ctr, d / 2.0 + 2.0, ui.visuals().panel_fill);
        painter.circle_filled(ctr, d / 2.0, c);
    }
    resp
}

// ------------------------------------------------------------------ window controls (pixel art)

#[derive(Clone, Copy)]
pub enum WinButton { Minimize, Maximize, Restore, Close }

pub fn window_button(ui: &mut Ui, p: &Palette, kind: WinButton) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(40.0, 30.0), Sense::click());
    let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.1);
    let painter = ui.painter();
    let hover_bg = match kind { WinButton::Close => p.danger, _ => p.card_hover };
    if hover > 0.0 { painter.rect_filled(rect.shrink(2.0), 4.0, hover_bg.gamma_multiply(hover)); }
    let fg = if matches!(kind, WinButton::Close) && hover > 0.5 { Color32::WHITE } else { p.text };
    let px = 2.0;
    let o = rect.center() - egui::vec2(4.0 * px, 4.0 * px);
    let dot = |x: i32, y: i32| painter.rect_filled(Rect::from_min_size(o + egui::vec2(x as f32 * px, y as f32 * px), egui::vec2(px, px)), 0.0, fg);
    match kind {
        WinButton::Minimize => for x in 1..7 { dot(x, 6); dot(x, 5); },
        WinButton::Maximize => for i in 1..7 { dot(i, 1); dot(i, 2); dot(i, 6); dot(1, i); dot(6, i); },
        WinButton::Restore => {
            for i in 3..8 { dot(i, 0); dot(7, i - 3); }
            for i in 0..6 { dot(i, 2); dot(i, 3); dot(i, 7); dot(0, i + 2); dot(5, i + 2); }
        }
        WinButton::Close => for i in 0..8 { dot(i, i); dot(7 - i, i); if i < 7 { dot(i + 1, i); dot(6 - i, i); } },
    }
    resp
}

// ------------------------------------------------------------------ toasts

#[derive(Clone, Copy, PartialEq)]
pub enum ToastKind { Info, Success, Error }

pub struct Toast { pub text: String, pub kind: ToastKind, pub born: f64 }

const TOAST_LIFE: f64 = 5.0;

pub fn draw_toasts(ctx: &egui::Context, p: &Palette, toasts: &mut Vec<Toast>, anim: bool) {
    let now = ctx.input(|i| i.time);
    toasts.retain(|t| now - t.born < TOAST_LIFE + if t.kind == ToastKind::Error { 4.0 } else { 0.0 });
    let screen = ctx.screen_rect();
    let mut y = screen.bottom() - 16.0;
    let mut dismiss = None;
    for (i, t) in toasts.iter().enumerate().rev().take(5) {
        let age = (now - t.born) as f32;
        let life = TOAST_LIFE as f32 + if t.kind == ToastKind::Error { 4.0 } else { 0.0 };
        let enter = if anim { (age / 0.22).clamp(0.0, 1.0) } else { 1.0 };
        let exit = if anim { ((life - age) / 0.3).clamp(0.0, 1.0) } else { 1.0 };
        let ease = 1.0 - (1.0 - enter).powi(3);
        let w = 340.0;
        let galley = ctx.fonts(|f| f.layout(t.text.clone(), egui::FontId::proportional(14.0), p.text, w - 44.0));
        let h = galley.size().y + 22.0;
        let x = screen.right() - 16.0 - w + (1.0 - ease) * 60.0;
        let rect = Rect::from_min_size(egui::pos2(x, y - h), egui::vec2(w, h));
        let layer = egui::LayerId::new(egui::Order::Tooltip, Id::new(("toast", t.born.to_bits())));
        let painter = ctx.layer_painter(layer);
        let alpha = (ease.min(exit) * 255.0) as u8;
        let fill = Color32::from_rgba_unmultiplied(p.panel.r(), p.panel.g(), p.panel.b(), alpha);
        painter.rect(rect, 8.0, fill, Stroke::new(1.0f32, p.border.gamma_multiply(ease.min(exit))));
        let accent = match t.kind { ToastKind::Info => p.secondary, ToastKind::Success => p.ok, ToastKind::Error => p.danger };
        painter.rect_filled(Rect::from_min_size(rect.min, egui::vec2(4.0, h)), egui::Rounding { nw: 8.0, sw: 8.0, ne: 0.0, se: 0.0 }, accent.gamma_multiply(ease.min(exit)));
        painter.galley(rect.min + egui::vec2(16.0, 11.0), galley, p.text.gamma_multiply(ease.min(exit)));
        let clicked = ctx.input(|inp| inp.pointer.primary_clicked() && inp.pointer.interact_pos().map_or(false, |p| rect.contains(p)));
        if clicked { dismiss = Some(i); }
        y -= h + 8.0;
    }
    if let Some(i) = dismiss { toasts.remove(i); }
    if !toasts.is_empty() { ctx.request_repaint_after(std::time::Duration::from_millis(if anim { 16 } else { 500 })); }
}

// ------------------------------------------------------------------ remote images

pub enum ImgState { Loading, Ready(TextureHandle), Failed }

/// Cache of downloaded images (mod icons, avatars, Library banners), decoded off the UI thread.
#[derive(Default)]
pub struct Images { map: HashMap<String, ImgState> }

impl Images {
    /// Returns the texture if ready; `true` in the second value means "start fetching it now".
    pub fn get(&mut self, key: &str) -> (Option<TextureHandle>, bool) {
        match self.map.get(key) {
            Some(ImgState::Ready(t)) => (Some(t.clone()), false),
            Some(_) => (None, false),
            None => { self.map.insert(key.to_string(), ImgState::Loading); (None, true) }
        }
    }
    pub fn loading(&self, key: &str) -> bool { matches!(self.map.get(key), Some(ImgState::Loading)) }
    pub fn put(&mut self, ctx: &egui::Context, key: String, img: Option<ColorImage>) {
        let st = match img { Some(i) => ImgState::Ready(ctx.load_texture(key.clone(), i, egui::TextureOptions::LINEAR)), None => ImgState::Failed };
        self.map.insert(key, st);
    }
    pub fn forget(&mut self, key: &str) { self.map.remove(key); }
}

/// Decodes and downsizes an image (runs on a worker thread).
pub fn decode_image(bytes: &[u8], max: u32) -> Option<ColorImage> {
    let mut img = image::load_from_memory(bytes).ok()?;
    if img.width() > max || img.height() > max { img = img.resize(max, max, image::imageops::FilterType::Triangle); }
    let rgba = img.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
}

/// A card or frame that can be clicked (and right-clicked) as a whole. Its click area sits *behind*
/// the widgets inside it, so buttons in the card still get their own clicks.
/// (`frame.show(..).response.interact(click)` would put the click area on top and swallow them.)
pub fn click_frame<R>(ui: &mut egui::Ui, frame: egui::Frame, add: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    ui.scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| frame.show(ui, add).inner)
}

/// Tests: remembers where a widget was drawn so a test can click it like a user would.
#[cfg(test)]
pub fn test_hook(ui: &egui::Ui, key: &str, r: &egui::Response) {
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new(("test-hook", key)), (r.rect, r.id)));
}
#[cfg(not(test))]
#[inline(always)]
pub fn test_hook(_ui: &egui::Ui, _key: &str, _r: &egui::Response) {}
