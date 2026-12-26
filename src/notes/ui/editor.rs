//! Full-width plain-text editor with a fixed logical line gutter.
use super::super::{model::excerpt_for_selection, NoteWorkspace};
use crate::theme::{quiet_button, BLUE, LINE, MUTED, RED, TEXT};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Layout, Rect, RichText, Sense, Stroke, TextEdit, Vec2,
};
use std::time::Instant;

const FONT_SIZE: f32 = 14.0;
const ROW_HEIGHT: f32 = 23.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LogicalSelection {
    first: usize,
    last: usize,
    selected: bool,
}
fn logical_selection(text: &str, range: Option<egui::text::CCursorRange>) -> LogicalSelection {
    let Some(range) = range else {
        return LogicalSelection {
            first: 1,
            last: 1,
            selected: false,
        };
    };
    let [start, end] = range.sorted();
    // Character offsets remain valid with UTF-8, CRLF and visual wrapping.
    let mut first = 1;
    let mut last = 1;
    for (index, c) in text.chars().enumerate() {
        if index >= end.index {
            break;
        }
        if c == '\n' {
            if index < start.index {
                first += 1;
            }
            if index < start.index || index + 1 < end.index {
                last += 1;
            }
        }
    }
    LogicalSelection {
        first,
        last: last.max(first),
        selected: start.index != end.index,
    }
}
impl LogicalSelection {
    fn label(self) -> String {
        if self.selected && self.first != self.last {
            format!("第 {}–{} 行已选中", self.first, self.last)
        } else if self.selected {
            format!("第 {} 行已选中", self.first)
        } else {
            format!("第 {} 行", self.first)
        }
    }
}

impl NoteWorkspace {
    pub(super) fn editor(&mut self, ui: &mut egui::Ui) {
        let Some(id) = self.db.active else {
            return;
        };
        if !self.db.notes.iter().any(|n| n.id == id) {
            self.db.active = None;
            return;
        }

        self.editor_toolbar(ui);
        let width = ui.available_width().min(ui.clip_rect().width());
        // A compact, wrapping status strip never competes with text for width.
        let footer_reserve = if width >= 464. {
            50.
        } else if width >= 260. {
            70.
        } else {
            94.
        };
        let height = (ui.available_height() - footer_reserve).max(48.);
        let wrap = self.wrap_text;
        let mut changed = false;
        let mut selection = logical_selection("", None);
        let n = self.db.notes.iter_mut().find(|n| n.id == id).unwrap();
        let edit_id = egui::Id::new(("note-body", id));
        // Capture the selected character range before the context menu's right
        // mouse-down moves the egui caret.
        let right_pressed = ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Secondary));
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
            TextEdit::load_state(ui.ctx(), edit_id).and_then(|st| st.cursor.char_range())
        } else {
            None
        };
        if shortcut {
            if let Some(excerpt) = selection_before.and_then(|r| {
                let [a, b] = r.sorted();
                excerpt_for_selection(id, n.name(), &n.body, a.index, b.index)
            }) {
                self.ai_excerpt = Some(excerpt);
            }
        }
        let line_count = n.body.bytes().filter(|b| *b == b'\n').count() + 1;
        egui::ScrollArea::vertical()
            .id_salt(("note-body-scroll", id))
            .auto_shrink([false, false])
            .max_height(height)
            .show(ui, |ui| {
                ui.set_min_height(height);
                ui.set_min_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.;
                    let digits = line_count.to_string().len().max(2);
                    let gutter_width = (digits as f32 * 8. + 22.).min((width * 0.35).max(32.));
                    let (gutter, _) =
                        ui.allocate_exact_size(Vec2::new(gutter_width, height), Sense::hover());
                    let clip = ui.clip_rect();
                    let gutter_painter = ui.painter().with_clip_rect(clip);
                    // The horizontal scroll area contains only the text, not the
                    // gutter. Logical line numbers stay frozen when panning.
                    let body_width = ui.available_width().max(32.);
                    let mut edit = |ui: &mut egui::Ui| {
                        let mut layouter = |ui: &egui::Ui, text: &str, wrap_width: f32| {
                            let mut job = egui::text::LayoutJob::default();
                            job.wrap.max_width = if wrap { wrap_width } else { f32::INFINITY };
                            job.append(
                                text,
                                0.,
                                egui::text::TextFormat {
                                    font_id: FontId::monospace(FONT_SIZE),
                                    color: TEXT,
                                    line_height: Some(ROW_HEIGHT),
                                    ..Default::default()
                                },
                            );
                            ui.fonts(|fonts| fonts.layout_job(job))
                        };
                        // Reserve a shape before the TextEdit so subdued
                        // selected-line backgrounds stay behind real selection.
                        let underlay = ui.painter().add(egui::Shape::Noop);
                        let output = TextEdit::multiline(&mut n.body)
                            .id(edit_id)
                            .layouter(&mut layouter)
                            .font(FontId::monospace(FONT_SIZE))
                            .desired_width(body_width)
                            .desired_rows(1)
                            .min_size(Vec2::new(body_width, height - if wrap { 1. } else { 15. }))
                            .frame(false)
                            .margin(egui::Margin::symmetric(13, 9))
                            .hint_text("在这里输入笔记…")
                            .show(ui);
                        let body = output.response;
                        if self.focus_body {
                            body.request_focus();
                            self.focus_body = false;
                        }
                        changed |= body.changed();
                        if right_pressed && body.hovered() {
                            self.menu_excerpt = selection_before.and_then(|r| {
                                let [a, b] = r.sorted();
                                excerpt_for_selection(id, n.name(), &n.body, a.index, b.index)
                            });
                            if self.menu_excerpt.is_some() {
                                if let Some(mut state) = TextEdit::load_state(ui.ctx(), body.id) {
                                    state.cursor.set_char_range(selection_before);
                                    state.store(ui.ctx(), body.id);
                                }
                            }
                        }
                        let range = if right_pressed
                            && self.menu_excerpt.as_ref().is_some_and(|e| e.id == id)
                        {
                            selection_before
                        } else {
                            output.state.cursor.char_range()
                        };
                        selection = logical_selection(&n.body, range);
                        let mut line_number = 1;
                        let mut begins_line = true;
                        let mut highlights = Vec::new();
                        for row in &output.galley.rows {
                            let y = output.galley_pos.y + row.rect.center().y;
                            let selected_line = selection.selected
                                && line_number >= selection.first
                                && line_number <= selection.last;
                            if y >= clip.top() - ROW_HEIGHT && y <= clip.bottom() + ROW_HEIGHT {
                                if begins_line {
                                    gutter_painter.text(
                                        egui::pos2(gutter.right() - 10., y),
                                        Align2::RIGHT_CENTER,
                                        format!("{line_number:02}"),
                                        FontId::monospace(11.),
                                        if selected_line { BLUE } else { MUTED },
                                    );
                                }
                                if selected_line {
                                    let y0 = output.galley_pos.y + row.rect.top();
                                    let y1 = output.galley_pos.y + row.rect.bottom();
                                    let r = Rect::from_min_max(
                                        egui::pos2(output.text_clip_rect.left(), y0),
                                        egui::pos2(output.text_clip_rect.right(), y1),
                                    )
                                    .intersect(output.text_clip_rect);
                                    if r.is_positive() {
                                        highlights.push(egui::Shape::rect_filled(
                                            r,
                                            0.,
                                            Color32::from_rgb(243, 247, 252),
                                        ));
                                    }
                                    gutter_painter.line_segment(
                                        [
                                            egui::pos2(gutter.right() - 1., y0),
                                            egui::pos2(gutter.right() - 1., y1),
                                        ],
                                        Stroke::new(2_f32, BLUE),
                                    );
                                }
                            }
                            begins_line = row.ends_with_newline;
                            if begins_line {
                                line_number += 1;
                            }
                        }
                        ui.painter().set(underlay, egui::Shape::Vec(highlights));
                        gutter_painter.line_segment(
                            [
                                gutter.right_top(),
                                egui::pos2(gutter.right(), body.rect.bottom().max(gutter.bottom())),
                            ],
                            Stroke::new(1_f32, LINE),
                        );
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
                                .add_enabled(excerpt.is_some(), egui::Button::new("在 Bash 中执行"))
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
                    };
                    if wrap {
                        edit(ui);
                    } else {
                        egui::ScrollArea::horizontal()
                            .id_salt(("note-horizontal", id))
                            .max_width(body_width)
                            .auto_shrink([false, true])
                            .show(ui, &mut edit);
                    }
                });
            });
        let final_lines = n.body.bytes().filter(|b| *b == b'\n').count() + 1;
        if changed {
            self.edit_changed(id, Instant::now());
        }
        self.editor_footer(ui, selection, final_lines);
    }

    fn editor_toolbar(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(12, 3))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    let toggle = ui
                        .selectable_label(self.wrap_text, RichText::new("自动换行").size(12.))
                        .on_hover_text(if self.wrap_text {
                            "关闭自动换行，横向滚动查看长行"
                        } else {
                            "开启自动换行"
                        });
                    if toggle.clicked() {
                        self.wrap_text = !self.wrap_text;
                        self.focus_body = true;
                    }
                    ui.separator();
                    ui.label(RichText::new("纯文本").size(12.).color(MUTED));
                    let status = |ui: &mut egui::Ui, this: &mut Self| {
                        ui.menu_button("···", |ui| {
                            if ui
                                .add_enabled(!this.load_failed, egui::Button::new("删除笔记"))
                                .clicked()
                            {
                                this.confirm_delete = this.db.active;
                                ui.close_menu();
                            }
                        })
                        .response
                        .on_hover_text("笔记操作");
                        if let Some(error) = &this.error {
                            ui.label(RichText::new("保存失败").size(12.).color(RED))
                                .on_hover_text(error);
                            if this.dirty && ui.add(quiet_button("重试")).clicked() {
                                this.flush();
                            }
                        } else {
                            ui.label(
                                RichText::new(if this.dirty {
                                    "自动保存中…"
                                } else {
                                    "已自动保存"
                                })
                                .size(12.)
                                .color(MUTED),
                            );
                        }
                    };
                    if ui.available_width() > 180. {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| status(ui, self));
                    } else {
                        status(ui, self);
                    }
                });
            });
        ui.separator();
    }

    fn editor_footer(&self, ui: &mut egui::Ui, selection: LogicalSelection, line_count: usize) {
        ui.separator();
        // The clip rect is the real viewport. A wide inner scroll content
        // can grow Ui::min_rect, so don't derive footer alignment from it.
        let chrome_width = (ui.clip_rect().width() - 24.).max(1.);
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(12, 2))
            .show(ui, |ui| {
                ui.set_max_width(chrome_width);
                ui.set_min_width(chrome_width);
                let details = |ui: &mut egui::Ui| {
                    ui.label(
                        RichText::new(format!("{line_count} 行"))
                            .size(11.)
                            .color(MUTED),
                    );
                    ui.label(RichText::new("UTF-8").size(11.).color(MUTED));
                    ui.separator();
                    ui.label(RichText::new("Ctrl+Q 添加到 AI").size(11.).color(MUTED));
                };
                if chrome_width < 440. {
                    // On a narrow workspace the status and encodings occupy
                    // two real rows rather than a right-aligned sibling that
                    // may be placed beyond the viewport by a wrapping layout.
                    ui.label(RichText::new(selection.label()).size(11.).color(MUTED));
                    ui.horizontal_wrapped(details);
                } else {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(selection.label()).size(11.).color(MUTED));
                        ui.spacing_mut().item_spacing.x = 8.;
                        let content = [
                            format!("{line_count} 行"),
                            "UTF-8".to_owned(),
                            "Ctrl+Q 添加到 AI".to_owned(),
                        ];
                        let label_width: f32 = content
                            .iter()
                            .map(|s| {
                                ui.painter()
                                    .layout_no_wrap(s.clone(), FontId::proportional(11.), MUTED)
                                    .size()
                                    .x
                            })
                            .sum();
                        // Align the controls to the right using a measured
                        // spacer within the actual clip; never expand the
                        // sibling Ui beyond the viewport.
                        let cluster_width = label_width + 4. * ui.spacing().item_spacing.x + 16.;
                        let target_x = ui.clip_rect().right() - 12. - cluster_width;
                        ui.add_space((target_x - ui.cursor().min.x).max(0.));
                        details(ui);
                    });
                }
            });
    }
}
