//! Responsive project view and focus-aware keyboard routing.
mod dialog;
mod properties;
mod tree;

use super::{
    context::excerpt,
    model::{Area, GLOBAL},
    ProjectExcerpt, ProjectPanel,
};
use crate::theme::BG;
use eframe::egui::{self, Color32, Frame};
use tree::row_id;

impl ProjectPanel {
    pub fn show(&mut self, ui: &mut egui::Ui) -> Option<ProjectExcerpt> {
        let mut attached = None;
        let total = ui.available_size();
        let width = total.x;
        let height = total.y;
        if width >= 470. {
            let max = (width - 270.).min(440.).max(166.);
            egui::SidePanel::left("project-inner-tree")
                .default_width((width * 0.22).clamp(190., 255.).min(max))
                .min_width(166.)
                .max_width(max)
                .resizable(true)
                .frame(
                    Frame::new()
                        .fill(BG)
                        .inner_margin(egui::Margin::symmetric(10, 9)),
                )
                .show_separator_line(true)
                .show_inside(ui, |ui| {
                    attached = self.project_tree_ui(ui, ui.available_height());
                });
            Frame::new()
                .fill(Color32::WHITE)
                .inner_margin(egui::Margin::symmetric(18, 12))
                .show(ui, |ui| {
                    let t = self.selected(Area::Projects);
                    self.details_ui(ui, t, ui.available_height());
                });
        } else {
            Frame::new()
                .fill(BG)
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    attached = self.project_tree_ui(ui, (height * 0.32).clamp(110., 190.));
                });
            ui.separator();
            let t = self.selected(Area::Projects);
            self.details_ui(ui, t, ui.available_height());
        }
        // Shortcuts belong only to the focused tree row, never a chat composer,
        // property TextEdit, another module, or settings dialog.
        let t = self.selected(Area::Projects);
        let focus = ui.ctx().memory(|m| m.focused());
        // egui-winit returns early on clipboard shortcut presses. Ctrl+V
        // with an empty OS clipboard emits no Paste event, but releases still
        // arrive as Key events. Use that release as fallback, and suppress it
        // if the corresponding press/Paste was already handled.
        let focused = attached.is_none() && self.dialog.is_none() && focus == Some(row_id(t));
        let mut seen = self.paste_press_seen;
        let (attach, copy, paste) = ui.input_mut(|i| {
            let mut attach = false;
            let mut copy = false;
            let mut paste = false;
            i.events.retain(|ev| {
                if let egui::Event::Key {
                    key: egui::Key::V,
                    pressed: false,
                    modifiers,
                    ..
                } = ev
                {
                    if focused && modifiers.matches_exact(egui::Modifiers::CTRL) && !seen {
                        paste = true;
                    }
                    seen = false;
                    return !focused;
                }
                if !focused {
                    return true;
                }
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    modifiers,
                    ..
                } = ev
                {
                    if modifiers.matches_exact(egui::Modifiers::CTRL) {
                        match key {
                            egui::Key::Q => {
                                attach |= !*repeat;
                                return false;
                            }
                            egui::Key::C => {
                                copy |= !*repeat;
                                return false;
                            }
                            egui::Key::V => {
                                paste |= !*repeat;
                                seen = true;
                                return false;
                            }
                            _ => {}
                        }
                    }
                }
                match ev {
                    egui::Event::Copy => {
                        copy = true;
                        false
                    }
                    egui::Event::Paste(_) => {
                        paste = true;
                        seen = true;
                        false
                    }
                    _ => true,
                }
            });
            (attach, copy, paste)
        });
        self.paste_press_seen = seen;
        if attach && self.flush() {
            attached = excerpt(&self.db, t.id);
        }
        if copy {
            self.copy_node(t);
        }
        if paste {
            self.paste_node((t.id != GLOBAL).then_some(t.id));
        }
        self.show_dialog(ui.ctx());
        attached
    }
}
