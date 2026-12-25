//! Native egui presentation: panel layout, widgets and Markdown rendering.
mod input;
mod markdown;
mod panel;
mod widgets;
#[cfg(test)]
pub(super) use input::chat_input;
#[cfg(test)]
pub(super) use markdown::{markdown_blocks, render_code_block, MarkdownBlock};
#[cfg(test)]
pub(super) use widgets::user_bubble;
