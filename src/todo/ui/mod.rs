//! Task-list and detail presentation. Business mutations go through TodoWorkspace.
mod calendar;
mod detail;
mod list;
#[cfg(test)]
pub(super) use detail::detail_widths;
#[cfg(test)]
pub(super) use list::status_controls;

use eframe::egui::{self, Align2, Color32, FontId, Sense, Vec2};
pub(super) fn row_text(
    ui: &mut egui::Ui,
    text: &str,
    width: f32,
    height: f32,
    font: FontId,
    color: Color32,
) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    ui.painter()
        .text(r.left_center(), Align2::LEFT_CENTER, text, font, color);
}
