//! Typed task badge colors shared by task views and AI task cards.
use super::{Priority, Status};
use crate::theme::RED;
use eframe::egui::Color32;
pub(crate) fn status_color(status: Status) -> (Color32, Color32) {
    match status {
        Status::Todo => (
            Color32::from_rgb(92, 90, 84),
            Color32::from_rgb(237, 236, 233),
        ),
        Status::Doing => (
            Color32::from_rgb(31, 100, 155),
            Color32::from_rgb(223, 236, 249),
        ),
        Status::Blocked => (
            Color32::from_rgb(158, 75, 66),
            Color32::from_rgb(252, 236, 233),
        ),
        Status::Done => (
            Color32::from_rgb(49, 113, 77),
            Color32::from_rgb(221, 237, 226),
        ),
    }
}
pub(crate) fn priority_color(p: Priority) -> (Color32, Color32) {
    match p {
        Priority::High => (RED, Color32::from_rgb(251, 228, 228)),
        Priority::Medium => (
            Color32::from_rgb(133, 104, 31),
            Color32::from_rgb(251, 243, 219),
        ),
        Priority::Low => (
            Color32::from_rgb(101, 114, 100),
            Color32::from_rgb(237, 239, 234),
        ),
    }
}
