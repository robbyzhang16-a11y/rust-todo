//! All-notes search and document list with direct open/delete actions.
use super::super::{model::note_matches, NoteWorkspace};
use crate::theme::{heading, quiet_button, HOVER, LINE, MUTED, RED, TEXT};
use chrono::Local;
use eframe::egui::{
    self, Align, Align2, FontId, Layout, Rect, RichText, Sense, Stroke, TextEdit, Vec2,
};

impl NoteWorkspace {
    pub(super) fn list(&mut self, ui: &mut egui::Ui) {
        let search = |ui: &mut egui::Ui, this: &mut Self| {
            let available = ui.available_width().max(36.);
            if !this.search.is_empty() && ui.add(quiet_button("清除")).clicked() {
                this.search.clear();
            }
            ui.add(
                TextEdit::singleline(&mut this.search)
                    .id_salt("all-notes-search")
                    .desired_width(available.min(ui.available_width()).min(300.).max(36.))
                    .hint_text("搜索所有笔记标题或正文…"),
            );
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("全部笔记").font(heading(20.)).color(TEXT));
            ui.label(
                RichText::new(format!("{} 项", self.db.notes.len()))
                    .size(12.)
                    .color(MUTED),
            );
            if ui.available_width() > 260. {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| search(ui, self));
            } else {
                ui.end_row();
                search(ui, self);
            }
        });
        ui.separator();
        let mut selected = None;
        let mut deleted = None;
        let q = self.search.trim().to_lowercase();
        let mut notes: Vec<_> = self
            .db
            .notes
            .iter()
            .filter(|n| note_matches(n, &q))
            .collect();
        notes.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(b.id.cmp(&a.id)));
        if !q.is_empty() {
            ui.label(
                RichText::new(format!("找到 {} 篇笔记", notes.len()))
                    .size(12.)
                    .color(MUTED),
            );
        }
        egui::ScrollArea::vertical()
            .id_salt("all-notes")
            .auto_shrink([false, true])
            .max_height((ui.available_height() - 50.).max(60.))
            .show(ui, |ui| {
                let width = ui.available_width();
                let delete_x = (width - 58.).max(0.);
                let show_date = width >= 440.;
                let show_preview = width >= 265.;
                let date_x = if show_date { delete_x - 126. } else { delete_x };
                let title_width = if show_preview {
                    (width * 0.31).min(date_x * 0.60).max(0.)
                } else {
                    date_x
                };
                let (r, _) = ui.allocate_exact_size(Vec2::new(width, 32.), Sense::hover());
                let p = ui.painter();
                let mut columns = vec![(12., "笔记标题")];
                if show_preview {
                    columns.push((title_width, "内容摘要"));
                }
                if show_date {
                    columns.push((date_x, "最后编辑"));
                }
                for (x, label) in columns {
                    p.text(
                        r.left_center() + Vec2::new(x, 0.),
                        Align2::LEFT_CENTER,
                        label,
                        FontId::proportional(12.),
                        MUTED,
                    );
                }
                ui.separator();
                if notes.is_empty() {
                    ui.add_space(54.);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(if self.load_failed {
                                "暂时无法读取笔记"
                            } else if !q.is_empty() {
                                "未找到匹配笔记"
                            } else {
                                "还没有笔记"
                            })
                            .font(heading(17.))
                            .color(TEXT),
                        );
                        if !self.load_failed && q.is_empty() {
                            ui.label(RichText::new("点击上方新建笔记，开始记录。").color(MUTED));
                        }
                    });
                }
                for note in notes {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(width, 50.), Sense::hover());
                    let content_rect =
                        Rect::from_min_max(r.min, egui::pos2(r.left() + delete_x, r.bottom()));
                    let response = ui.interact(
                        content_rect,
                        ui.id().with(("open-note", note.id)),
                        Sense::click(),
                    );
                    let del_rect = Rect::from_min_max(
                        egui::pos2(r.left() + delete_x, r.top() + 9.),
                        r.right_bottom() - Vec2::new(5., 9.),
                    );
                    let delete_response = ui
                        .interact(
                            del_rect,
                            ui.id().with(("delete-note", note.id)),
                            Sense::click(),
                        )
                        .on_hover_text("永久删除这篇笔记");
                    let clicked = delete_response.clicked();
                    let p = ui.painter();
                    if response.hovered() {
                        p.rect_filled(content_rect, 5., HOVER);
                    }
                    if delete_response.hovered() {
                        p.rect_filled(del_rect, 5., HOVER);
                    }
                    p.text(
                        del_rect.center(),
                        Align2::CENTER_CENTER,
                        "删除",
                        FontId::proportional(12.),
                        RED,
                    );
                    p.line_segment(
                        [r.left_bottom(), r.right_bottom()],
                        Stroke::new(1_f32, LINE),
                    );
                    let title_rect = Rect::from_min_max(
                        r.min + Vec2::new(12., 0.),
                        egui::pos2(
                            (r.left() + title_width - 10.).max(r.left() + 12.),
                            r.bottom(),
                        ),
                    );
                    p.with_clip_rect(title_rect).text(
                        title_rect.left_center(),
                        Align2::LEFT_CENTER,
                        note.name(),
                        heading(14.),
                        TEXT,
                    );
                    if show_preview {
                        let preview_rect = Rect::from_min_max(
                            r.min + Vec2::new(title_width, 0.),
                            egui::pos2(
                                (r.left() + date_x - 12.).max(r.left() + title_width),
                                r.bottom(),
                            ),
                        );
                        let preview: String = note
                            .body
                            .chars()
                            .take(180)
                            .map(|c| if c.is_whitespace() { ' ' } else { c })
                            .collect();
                        p.with_clip_rect(preview_rect).text(
                            preview_rect.left_center(),
                            Align2::LEFT_CENTER,
                            preview,
                            FontId::proportional(13.),
                            MUTED,
                        );
                    }
                    if show_date {
                        let time = note
                            .updated_at
                            .with_timezone(&Local)
                            .format("%m-%d %H:%M")
                            .to_string();
                        p.text(
                            r.left_center() + Vec2::new(date_x, 0.),
                            Align2::LEFT_CENTER,
                            time,
                            FontId::proportional(12.),
                            MUTED,
                        );
                    }
                    if clicked {
                        deleted = Some(note.id);
                    } else if response.clicked() {
                        selected = Some(note.id);
                    }
                    response.on_hover_text(note.name());
                }
            });
        // A direct user click deletes the note and closes its tab atomically.
        // A failed save leaves the note and all tab metadata intact.
        if let Some(id) = deleted {
            self.delete(id);
        } else if let Some(id) = selected {
            self.navigate(Some(id));
        }
        self.footer(ui, false);
    }
}
