//! Wrapped Note tab bar, inline naming and tab navigation.
use super::super::{
    model::{valid_note_title, NOTE_TITLE_ERROR},
    NoteWorkspace,
};
use crate::theme::{heading, quiet_button, BG, BLUE, HOVER, LINE, MUTED, RED, TEXT};
use eframe::egui::{
    self, Align2, Context, FontId, Frame, Rect, RichText, Sense, Stroke, TextEdit, Vec2,
};

impl NoteWorkspace {
    pub(super) fn tabs(&mut self, ctx: &Context) {
        let mut select = None::<Option<u64>>;
        let mut close = None;
        let mut create = false;
        let mut rename = None;
        let mut rename_done = false;
        let mut rename_cancelled = false;
        // Compute the wrapped bar height at the current actual workspace
        // width. A ScrollArea otherwise inherits yesterday's small panel
        // rectangle and may clip additional rows after opening more tabs.
        let content_width = (ctx.available_rect().width() - 20.).max(1.);
        let line_width = |name: &str| {
            (ctx.fonts(|f| {
                f.layout_no_wrap(name.to_owned(), FontId::proportional(13.), TEXT)
                    .size()
                    .x
            }) + 54.)
                .clamp(136., 184.)
                .min(content_width)
        };
        let widths: Vec<_> = std::iter::once(110_f32.min(content_width))
            .chain(self.db.tabs.iter().filter_map(|id| {
                self.db
                    .notes
                    .iter()
                    .find(|n| n.id == *id)
                    .map(|n| line_width(n.name()))
            }))
            .chain(std::iter::once(40_f32.min(content_width)))
            .collect();
        let pack = |available: f32| {
            let mut rows = 1usize;
            let mut used = 0.;
            for &w in &widths {
                let w = w.min(available);
                if used > 0. && used + 4. + w > available {
                    rows += 1;
                    used = 0.;
                }
                used += if used == 0. { w } else { 4. + w };
            }
            rows
        };
        let cap = (ctx.available_rect().height() * 0.40).max(80.);
        let validation_height = if self.rename_tab.is_some() && !valid_note_title(&self.rename_text)
        {
            if content_width > 320. {
                24.
            } else {
                44.
            }
        } else {
            0.
        };
        let mut rows = pack(content_width);
        if rows as f32 * 33. + 14. + validation_height > cap {
            rows = pack((content_width - 14.).max(1.));
        }
        let bar_height = (rows as f32 * 33. + 14. + validation_height).min(cap);
        egui::TopBottomPanel::top("note-tabs")
            .exact_height(bar_height)
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(10, 5)),
            )
            .show(ctx, |ui| {
                // Keep all open tabs in natural reading order, wrapping
                // complete tab controls so neither names nor close buttons
                // are obscured. The plus follows the tabs like editor tabs.
                let tabs_width = ui.available_width().max(1.);
                let max_tabs_height = (bar_height - 10. - validation_height).max(30.);
                egui::ScrollArea::vertical()
                    .id_salt("note-tab-overflow")
                    .max_height(max_tabs_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(4., 3.);
                            let available = tabs_width.min(ui.available_width()).max(1.);
                            if tab(
                                ui,
                                "全部笔记",
                                self.db.active.is_none(),
                                110_f32.min(available),
                                false,
                            )
                            .0
                            .clicked()
                            {
                                select = Some(None);
                            }
                            for id in self.db.tabs.iter().copied() {
                                if let Some(n) = self.db.notes.iter().find(|n| n.id == id) {
                                    let active = self.db.active == Some(id);
                                    let text_width = ui
                                        .painter()
                                        .layout_no_wrap(
                                            n.name().to_owned(),
                                            FontId::proportional(13.),
                                            TEXT,
                                        )
                                        .size()
                                        .x;
                                    let tab_width =
                                        (text_width + 54.).clamp(136., 184.).min(available);
                                    if ui.available_size_before_wrap().x + 0.5 < tab_width {
                                        ui.end_row();
                                    }
                                    ui.push_id(id, |ui| {
                                        if self.rename_tab == Some(id) {
                                            let enter =
                                                ui.input(|i| i.key_pressed(egui::Key::Enter));
                                            let escape =
                                                ui.input(|i| i.key_pressed(egui::Key::Escape));
                                            let response = ui.add_sized(
                                                [tab_width, 30.],
                                                TextEdit::singleline(&mut self.rename_text)
                                                    .id_salt(("rename", id))
                                                    .hint_text("笔记名称"),
                                            );
                                            if self.rename_focus {
                                                response.request_focus();
                                                self.rename_focus = false;
                                                if let Some(mut state) =
                                                    TextEdit::load_state(ui.ctx(), response.id)
                                                {
                                                    let end = egui::text::CCursor::new(
                                                        self.rename_text.chars().count(),
                                                    );
                                                    state.cursor.set_char_range(Some(
                                                        egui::text::CCursorRange::two(end, end),
                                                    ));
                                                    state.store(ui.ctx(), response.id);
                                                }
                                            }
                                            if escape {
                                                rename_cancelled = true;
                                            } else if enter && !valid_note_title(&self.rename_text)
                                            {
                                                response.request_focus();
                                            } else if response.lost_focus() || enter {
                                                rename_done = true;
                                            }
                                        } else {
                                            let (response, x) =
                                                tab(ui, n.name(), active, tab_width, true);
                                            if response.double_clicked() {
                                                rename = Some(id);
                                            } else if response.clicked() {
                                                select = Some(Some(id));
                                            }
                                            response.context_menu(|ui| {
                                                if ui.button("重命名").clicked() {
                                                    rename = Some(id);
                                                    ui.close_menu();
                                                }
                                            });
                                            if x.is_some_and(|r| r.clicked()) {
                                                close = Some(id);
                                            }
                                        }
                                    });
                                }
                            }
                            create = ui
                                .add_enabled(
                                    !self.load_failed,
                                    quiet_button("＋").min_size(Vec2::new(30., 30.)),
                                )
                                .on_hover_text("新建笔记")
                                .clicked();
                        });
                    });
                if self.rename_tab.is_some()
                    && !valid_note_title(&self.rename_text)
                    && !rename_cancelled
                    && !rename_done
                {
                    ui.label(RichText::new(NOTE_TITLE_ERROR).size(12.).color(RED));
                }
            });
        if rename_cancelled {
            self.cancel_rename();
        } else if rename_done {
            self.flush();
        }
        if let Some(id) = rename {
            self.begin_rename(id);
            ctx.request_repaint();
        }
        if create {
            self.new_note();
        } else if let Some(id) = close {
            self.close_tab(id);
        } else if let Some(id) = select {
            self.navigate(id);
        }
    }
}

fn tab(
    ui: &mut egui::Ui,
    title: &str,
    active: bool,
    width: f32,
    closable: bool,
) -> (egui::Response, Option<egui::Response>) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(width, 30.), Sense::hover());
    let close_width = if closable {
        24_f32.min(width * 0.28)
    } else {
        0.
    };
    let title_rect = Rect::from_min_max(r.min, r.max - Vec2::new(close_width, 0.));
    let response = ui.interact(title_rect, ui.id().with(("tab", title)), Sense::click());
    let close = closable.then(|| {
        ui.interact(
            Rect::from_min_max(title_rect.right_top(), r.max),
            ui.id().with("close-tab"),
            Sense::click(),
        )
    });
    let p = ui.painter();
    if active || response.hovered() || close.as_ref().is_some_and(|r| r.hovered()) {
        p.rect_filled(r, 5., if active { egui::Color32::WHITE } else { HOVER });
        if active {
            p.rect_stroke(r, 5., Stroke::new(1_f32, LINE), egui::StrokeKind::Inside);
        }
    }
    if active {
        p.line_segment(
            [
                r.left_top() + Vec2::new(5., 1.),
                r.right_top() + Vec2::new(-5., 1.),
            ],
            Stroke::new(2_f32, BLUE),
        );
    }
    let icon = title_rect.left_center() + Vec2::new(12., 0.);
    let icon_color = if active { BLUE } else { MUTED };
    let icon_painter = p.with_clip_rect(title_rect);
    icon_painter.rect_stroke(
        Rect::from_center_size(icon, Vec2::new(10., 13.)),
        1.,
        Stroke::new(1_f32, icon_color),
        egui::StrokeKind::Inside,
    );
    for y in [-2., 1., 4.] {
        icon_painter.line_segment(
            [icon + Vec2::new(-2., y), icon + Vec2::new(2., y)],
            Stroke::new(0.8_f32, icon_color),
        );
    }
    let clip = Rect::from_min_max(
        title_rect.min + Vec2::new(23., 0.),
        title_rect.max - Vec2::new(3., 0.),
    );
    if clip.is_positive() {
        p.with_clip_rect(clip).text(
            clip.left_center(),
            Align2::LEFT_CENTER,
            title,
            if active {
                heading(13.)
            } else {
                FontId::proportional(13.)
            },
            if active { BLUE } else { MUTED },
        );
    }
    if let Some(c) = &close {
        let center = c.rect.center();
        let stroke = Stroke::new(1.2_f32, if c.hovered() { TEXT } else { MUTED });
        p.line_segment(
            [center + Vec2::new(-3., -3.), center + Vec2::new(3., 3.)],
            stroke,
        );
        p.line_segment(
            [center + Vec2::new(-3., 3.), center + Vec2::new(3., -3.)],
            stroke,
        );
    }
    (
        response.on_hover_text(title),
        close.map(|r| r.on_hover_text("关闭标签页")),
    )
}
