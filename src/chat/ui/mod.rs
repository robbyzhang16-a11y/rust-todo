//! Native egui presentation: panel layout, widgets and Markdown rendering.
mod composer_view;
mod input;
mod markdown;
mod panel;
mod transcript;
mod widgets;
#[cfg(test)]
pub(super) use input::chat_input;
#[cfg(test)]
pub(super) use markdown::{markdown_blocks, render_code_block, MarkdownBlock};
#[cfg(test)]
pub(super) use widgets::user_bubble;

// A wide assistant workspace keeps the text line length readable instead of
// stretching the transcript and composer across the entire application.
fn chat_column<R>(ui: &mut eframe::egui::Ui, f: impl FnOnce(&mut eframe::egui::Ui) -> R) -> R {
    use eframe::egui::{Align, Layout, Vec2};
    let available = ui.available_width();
    let width = available.min(720.).max(1.);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.;
        ui.add_space(((available - width) * 0.5).max(0.));
        ui.allocate_ui_with_layout(Vec2::new(width, 0.), Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            f(ui)
        })
        .inner
    })
    .inner
}
