//! Plain-text note editor, logical line numbers and selection context menu.
use super::super::{model::excerpt_for_selection, NoteWorkspace};
use crate::theme::{MUTED, TEXT};
use eframe::egui::{self, Align, Align2, Color32, FontId, Layout, RichText, Sense, TextEdit, Vec2};
use std::time::Instant;

impl NoteWorkspace {
    pub(super) fn editor(&mut self, ui: &mut egui::Ui) {
        let id = self.db.active.unwrap();
        let Some(n) = self.db.notes.iter_mut().find(|n| n.id == id) else {
            self.db.active = None;
            return;
        };
        let width = ui.available_width().min(1040.);
        let space = ((ui.available_width() - width) * 0.5).max(0.);
        let height = (ui.available_height() - 48.).max(140.);
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.add_space(space);
            ui.allocate_ui_with_layout(
                Vec2::new(width, height),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(width);
                    let height = (ui.available_height() - 8.).max(90.);
                    egui::ScrollArea::vertical()
                        .id_salt(("note-body-scroll", id))
                        .auto_shrink([false, false])
                        .max_height(height)
                        .show(ui, |ui| {
                            ui.set_min_height(height);
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.;
                                let digits = (n.body.bytes().filter(|b| *b == b'\n').count() + 1)
                                    .to_string()
                                    .len()
                                    .max(2);
                                let gutter_width = (digits as f32 * 8. + 13.).max(32.);
                                let (gutter, _) = ui.allocate_exact_size(
                                    Vec2::new(gutter_width, 1.),
                                    Sense::hover(),
                                );
                                let edit_id = ui.make_persistent_id(("note-body", id));
                                // egui TextEdit moves its cursor on any mouse press, including right-click.
                                // Snapshot the selected character range BEFORE that press, then restore it.
                                let right_pressed = ui.input(|i| {
                                    i.pointer.button_pressed(egui::PointerButton::Secondary)
                                });
                                let shortcut = ui.ctx().memory(|m| m.has_focus(edit_id))
                                    && ui.input_mut(|i| {
                                        let mut pressed = false;
                                        i.events.retain(|event| {
                                            if let egui::Event::Key {
                                                key: egui::Key::Q,
                                                pressed: true,
                                                repeat,
                                                modifiers,
                                                ..
                                            } = event
                                            {
                                                if modifiers.matches_exact(egui::Modifiers::CTRL) {
                                                    pressed |= !*repeat;
                                                    return false;
                                                }
                                            }
                                            true
                                        });
                                        pressed
                                    });
                                let selection_before = if right_pressed || shortcut {
                                    TextEdit::load_state(ui.ctx(), edit_id)
                                        .and_then(|st| st.cursor.char_range())
                                } else {
                                    None
                                };
                                if shortcut {
                                    if let Some(excerpt) = selection_before.and_then(|r| {
                                        let [a, b] = r.sorted();
                                        excerpt_for_selection(
                                            id,
                                            n.name(),
                                            &n.body,
                                            a.index,
                                            b.index,
                                        )
                                    }) {
                                        self.ai_excerpt = Some(excerpt);
                                    }
                                }
                                let mut layouter = |ui: &egui::Ui, text: &str, wrap_width: f32| {
                                    let mut job = egui::text::LayoutJob::default();
                                    job.wrap.max_width = wrap_width;
                                    job.append(
                                        text,
                                        0.,
                                        egui::text::TextFormat {
                                            font_id: FontId::proportional(15.),
                                            color: TEXT,
                                            line_height: Some(23.),
                                            ..Default::default()
                                        },
                                    );
                                    ui.fonts(|fonts| fonts.layout_job(job))
                                };
                                let output = TextEdit::multiline(&mut n.body)
                                    .id(edit_id)
                                    .layouter(&mut layouter)
                                    .font(FontId::proportional(15.))
                                    .desired_width(ui.available_width())
                                    .desired_rows((height / 20.).max(4.) as usize)
                                    .frame(false)
                                    .margin(egui::Margin::symmetric(3, 5))
                                    .hint_text("在这里输入笔记…")
                                    .show(ui);
                                // Align numbered logical lines with the actual laid-out editor galley.
                                // Wrapped visual rows do not increment the source line number.
                                let mut line_number = 1;
                                let mut begins_line = true;
                                let clip = ui.clip_rect();
                                let p = ui.painter().with_clip_rect(clip);
                                for row in &output.galley.rows {
                                    if begins_line {
                                        let y = output.galley_pos.y + row.rect.center().y;
                                        if y >= clip.top() - 15. && y <= clip.bottom() + 15. {
                                            p.text(
                                                egui::pos2(gutter.right() - 3., y),
                                                Align2::RIGHT_CENTER,
                                                format!("{line_number:02}"),
                                                FontId::proportional(12.),
                                                Color32::from_rgb(160, 158, 151),
                                            );
                                        }
                                    }
                                    begins_line = row.ends_with_newline;
                                    if begins_line {
                                        line_number += 1;
                                    }
                                }
                                let body = output.response;
                                if self.focus_body {
                                    body.request_focus();
                                    self.focus_body = false;
                                }
                                changed |= body.changed();
                                if right_pressed && body.hovered() {
                                    self.menu_excerpt = selection_before.and_then(|r| {
                                        let [a, b] = r.sorted();
                                        excerpt_for_selection(
                                            id,
                                            n.name(),
                                            &n.body,
                                            a.index,
                                            b.index,
                                        )
                                    });
                                    if self.menu_excerpt.is_some() {
                                        if let Some(mut state) =
                                            TextEdit::load_state(ui.ctx(), body.id)
                                        {
                                            state.cursor.set_char_range(selection_before);
                                            state.store(ui.ctx(), body.id);
                                        }
                                    }
                                }
                                body.context_menu(|ui| {
                                    let excerpt = self.menu_excerpt.as_ref().filter(|r| r.id == id);
                                    if ui
                                        .add_enabled(
                                            excerpt.is_some(),
                                            egui::Button::new("添加到 AI").shortcut_text("Ctrl+Q"),
                                        )
                                        .clicked()
                                    {
                                        self.ai_excerpt = excerpt.cloned();
                                        ui.close_menu();
                                    }
                                    if ui
                                        .add_enabled(
                                            excerpt.is_some(),
                                            egui::Button::new("在 Bash 中执行"),
                                        )
                                        .clicked()
                                    {
                                        self.bash_command = excerpt.map(|e| e.text.clone());
                                        ui.close_menu();
                                    }
                                    if let Some(excerpt) = excerpt {
                                        ui.label(
                                            RichText::new(format!(
                                                "第 {}-{} 行",
                                                excerpt.start_line, excerpt.end_line
                                            ))
                                            .size(11.)
                                            .color(MUTED),
                                        );
                                    }
                                });
                            });
                        });
                },
            );
        });
        if changed {
            self.edit_changed(id, Instant::now());
        }
        self.footer(ui, true);
    }
}
