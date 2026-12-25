//! Native egui presentation: panel layout, widgets and Markdown rendering.
mod composer_view;
mod input;
mod markdown;
mod markdown_text;
mod panel;
mod transcript;
mod widgets;
#[cfg(test)]
pub(super) use input::chat_input;
#[cfg(test)]
pub(super) use markdown::{markdown_blocks, render_code_block, MarkdownBlock};
#[cfg(test)]
pub(super) use widgets::user_bubble;

// Use the right workspace's existing panel padding and all of its usable width.
// Both the transcript and composer share this exact layout.
fn chat_column<R>(ui: &mut eframe::egui::Ui, f: impl FnOnce(&mut eframe::egui::Ui) -> R) -> R {
    use eframe::egui::{Align, Layout, Vec2};
    let width = ui.available_width().max(1.);
    ui.allocate_ui_with_layout(Vec2::new(width, 0.), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        f(ui)
    })
    .inner
}
