//! First page on first start: the Terms of Service and Privacy Policy must be accepted before anything else.
//! Shown again when TERMS_VERSION changes (set it to the "Last updated" date of the website pages).
use crate::{art, widgets, App};
use eframe::egui::{self, RichText};

pub const TERMS_VERSION: &str = "2026-12-06";
pub const TOS_URL: &str = "https://stclient.run.place/tos/";
pub const PP_URL: &str = "https://stclient.run.place/pp/";

pub fn needed(app: &App) -> bool { app.settings.terms_accepted != TERMS_VERSION }

pub fn show(app: &mut App, ctx: &egui::Context) {
    let p = app.p;
    let id = egui::Id::new("terms_checks");
    let (mut tos, mut pp) = ctx.data(|d| d.get_temp::<(bool, bool)>(id)).unwrap_or((false, false));
    egui::CentralPanel::default().frame(egui::Frame::none().fill(p.bg)).show(ctx, |ui| {
        let rect = ui.max_rect();
        crate::wizard::paint_setup_background(app, ui, rect);
        let w = 520.0f32.min(rect.width() - 40.0);
        let card_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(w, 380.0f32.min(rect.height() - 40.0)));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(card_rect));
        widgets::card(&p).shadow(ctx.style().visuals.window_shadow).inner_margin(26.0).show(&mut child, |ui| {
            ui.set_width(w - 52.0);
            ui.vertical_centered(|ui| art::pixel_heading(ui, "STCLIENT", 4.0, p.primary));
            ui.add_space(14.0);
            ui.label(RichText::new("Before you start").size(22.0).strong());
            ui.label(RichText::new("Please read and accept the Terms of Service and the Privacy Policy to use STClient.").color(p.weak));
            ui.add_space(14.0);
            for (checked, label, url) in [(&mut tos, "Terms of Service", TOS_URL), (&mut pp, "Privacy Policy", PP_URL)] {
                ui.horizontal(|ui| {
                    ui.checkbox(checked, "I have read and agree to the");
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if ui.link(RichText::new(label).strong()).on_hover_text(url).clicked() { super::open_url(url); }
                });
                ui.add_space(4.0);
            }
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                if widgets::primary_if(ui, &p, "Continue", tos && pp).on_disabled_hover_text("Tick both boxes to continue").clicked() {
                    app.settings.terms_accepted = TERMS_VERSION.into();
                    app.save_settings();
                }
                if ui.button("Quit").clicked() { ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
            });
        });
    });
    ctx.data_mut(|d| d.insert_temp(id, (tos, pp)));
}
