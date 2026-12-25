//! Wrapped Note tab bar, inline naming and tab navigation.
use super::super::{
    model::{valid_note_title, NOTE_TITLE_ERROR},
    NoteWorkspace,
};
use crate::theme::{action_button, heading, BG, BLUE, HOVER, MUTED, RED, SELECT_ROW, TEXT};
use eframe::egui::{
    self, Align, Align2, Context, FontId, Frame, Layout, Rect, RichText, Sense, Stroke, TextEdit,
    Vec2,
};

impl NoteWorkspace {
    pub(super) fn tabs(&mut self, ctx: &Context) {
        let mut select = None::<Option<u64>>;
        let mut close = None;
        let mut create = false;
        let mut rename = None;
        let mut rename_done = false;
        let mut rename_cancelled = false;
        egui::TopBottomPanel::top("note-tabs")
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ctx, |ui| {
                // Wrap the complete tab set into as many rows as needed. Reserve
                // a fixed action column on the right (new note remains accessible).
                // On a very narrow workspace the action joins the wrapping items.
                let content_width = ui.available_width();
                let action_column = content_width >= 270.;
                let tabs_width = if action_column {
                    content_width - 116.
                } else {
                    content_width
                };
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    ui.allocate_ui_with_layout(
                        Vec2::new(tabs_width, 32.),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(tabs_width);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(4., 4.);
                                if tab(
                                    ui,
                                    "全部笔记",
                                    self.db.active.is_none(),
                                    106_f32.min(tabs_width),
                                    false,
                                )
                                .0
                                .clicked()
                                {
                                    select = Some(None);
                                }
                                let tab_width = 168_f32.min(tabs_width);
                                for id in self.db.tabs.iter().copied() {
                                    if let Some(n) = self.db.notes.iter().find(|n| n.id == id) {
                                        let active = self.db.active == Some(id);
                                        // Each ID scope is a child Ui. Wrap it explicitly before
                                        // constructing the scope, so it starts at the full row's
                                        // left origin instead of overflowing its remaining width.
                                        if ui.available_size_before_wrap().x + 0.5 < tab_width {
                                            ui.end_row();
                                        }
                                        ui.push_id(id, |ui| {
                                            if self.rename_tab == Some(id) {
                                                // Capture the keys before TextEdit handles them.
                                                let enter =
                                                    ui.input(|i| i.key_pressed(egui::Key::Enter));
                                                let escape =
                                                    ui.input(|i| i.key_pressed(egui::Key::Escape));
                                                let response = ui.add_sized(
                                                    [tab_width, 32.],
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
                                                // Keep the original persisted title unchanged until
                                                // the rename succeeds. Invalid text is local to this
                                                // editor; Escape or clicking elsewhere abandons it.
                                                if escape {
                                                    rename_cancelled = true;
                                                } else if enter
                                                    && !valid_note_title(&self.rename_text)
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
                                if !action_column {
                                    create = ui
                                        .add_enabled(
                                            !self.load_failed,
                                            action_button("＋ 新建笔记")
                                                .min_size(Vec2::new(108_f32.min(tabs_width), 32.)),
                                        )
                                        .clicked();
                                }
                            });
                        },
                    );
                    if action_column {
                        create = ui
                            .add_enabled(
                                !self.load_failed,
                                action_button("＋ 新建笔记").min_size(Vec2::new(108., 32.)),
                            )
                            .clicked();
                    }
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
    let (r, _) = ui.allocate_exact_size(Vec2::new(width, 32.), Sense::hover());
    let close_width = if closable { 29. } else { 0. };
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
        p.rect_filled(r, 5., if active { SELECT_ROW } else { HOVER });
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
    let clip = title_rect.shrink2(Vec2::new(9., 0.));
    p.with_clip_rect(clip).text(
        clip.left_center(),
        Align2::LEFT_CENTER,
        title,
        if active {
            heading(13.)
        } else {
            FontId::proportional(13.)
        },
        if active { BLUE } else { TEXT },
    );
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
