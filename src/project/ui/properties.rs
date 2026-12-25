//! Key/value property table, inheritance sources, and autosaving inline editor.
use super::super::{
    model::{Effective, ProjectDb, Target},
    ProjectPanel, PropAction, PropertyDraft,
};
use crate::storage::AUTO_SAVE_DELAY;
use crate::theme::{action_button, heading, quiet_button, BG, BLUE, HOVER, LINE, MUTED, RED, TEXT};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Frame, Layout, Rect, RichText, Sense, Stroke, TextEdit,
    Vec2,
};
use std::time::Instant;

impl ProjectPanel {
    fn status(&self, ui: &mut egui::Ui) {
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).size(12.).color(RED));
        } else {
            ui.label(
                RichText::new(
                    if self.dirty || self.draft.as_ref().is_some_and(PropertyDraft::dirty) {
                        "自动保存中…"
                    } else {
                        "已自动保存"
                    },
                )
                .size(12.)
                .color(MUTED),
            );
        }
    }
    pub(super) fn details_ui(&mut self, ui: &mut egui::Ui, target: Target, max_height: f32) {
        if !self.db.exists(target) {
            ui.label("请选择项目节点");
            return;
        }
        let title = self.db.path(target);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(title).font(heading(16.)).color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.status(ui));
        });
        ui.separator();
        ui.add_space(5.);
        let mut add = false;
        let direct_public = self
            .db
            .direct_public_keys(target)
            .cloned()
            .unwrap_or_default();
        let inherited_public = self.db.inherited_public_keys(target);
        let public_keys: Vec<_> = if ProjectDb::is_global(target) {
            vec![]
        } else {
            self.db.global.keys().cloned().collect()
        };
        let mut reference_changes = Vec::new();
        ui.horizontal_wrapped(|ui| {
            add = ui
                .add_enabled(!self.load_failed, action_button("＋ 新建键值"))
                .clicked();
            if !ProjectDb::is_global(target) {
                ui.checkbox(&mut self.show_inherited, "显示继承属性");
                ui.add_enabled_ui(!self.load_failed, |ui| {
                    ui.menu_button(
                        format!("引用公共配置 ({})", direct_public.len()),
                        |ui| {
                            ui.set_min_width(220.);
                            ui.label(RichText::new("勾选要引用的公共键值，后续修改实时生效。").color(MUTED).size(12.));
                            ui.label(RichText::new("本地及上级本地值优先。").color(MUTED).size(12.));
                            ui.separator();
                            if public_keys.is_empty() {
                                ui.label(RichText::new("暂无公共键值，请先在公共配置中新建。").color(MUTED));
                            } else {
                                egui::ScrollArea::vertical().max_height(280.).show(ui, |ui| {
                                    for key in &public_keys {
                                        ui.horizontal(|ui| {
                                            let mut selected = direct_public.contains(key);
                                            if ui.checkbox(&mut selected, key).changed() {
                                                reference_changes.push((key.clone(), selected));
                                            }
                                            if inherited_public.contains(key) {
                                                ui.label(RichText::new("上级已引用").color(MUTED).size(11.))
                                                    .on_hover_text("即使取消当前节点的勾选，也会继续继承上级的引用。");
                                            }
                                        });
                                    }
                                });
                            }
                        },
                    );
                });
            }
            if self.error.is_some() && ui.add(quiet_button("重试保存")).clicked() {
                self.flush();
            }
        });
        if add {
            self.prop_action(target, PropAction::Add);
        }
        for (key, selected) in reference_changes {
            self.prop_action(target, PropAction::PublicReference(key, selected));
        }
        ui.add_space(7.);
        let props = self.db.effective(target, self.show_inherited);
        let editor_open = self.draft.as_ref().is_some_and(|d| d.target == target);
        let table_height =
            (max_height - 95. - if editor_open { 185. } else { 0. }).clamp(70., 900.);
        if let Some(a) =
            property_table(ui, &self.db, target, &props, table_height, self.load_failed)
        {
            self.prop_action(target, a);
        }
        if self.draft.as_ref().is_some_and(|d| d.target == target) {
            self.draw_draft(ui, target);
        }
        ui.add_space(7.);
        ui.label(
            RichText::new(if ProjectDb::is_global(target) {
                "公共配置 · 项目手动选择引用，不自动继承"
            } else {
                "当前节点 > 最近上级 > 已引用的公共配置"
            })
            .size(12.)
            .color(MUTED),
        );
    }
    fn draw_draft(&mut self, ui: &mut egui::Ui, target: Target) {
        let mut changed = false;
        let mut finish = false;
        let mut discard = false;
        let Some(d) = self.draft.as_mut().filter(|d| d.target == target) else {
            return;
        };
        Frame::new()
            .fill(BG)
            .stroke(Stroke::new(1_f32, LINE))
            .corner_radius(5)
            .inner_margin(egui::Margin::same(9))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(if d.saved_key.is_some() {
                            "编辑键值"
                        } else {
                            "新建键值"
                        })
                        .font(heading(13.)),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        finish = ui.add(quiet_button("完成")).clicked();
                        if d.dirty() {
                            discard = ui.add(quiet_button("放弃未保存修改")).clicked();
                        }
                    });
                });
                ui.label(RichText::new("名称").size(12.).color(MUTED));
                let response = ui.add(
                    TextEdit::singleline(&mut d.key)
                        .id_salt(("project-property-key", target))
                        .desired_width(f32::INFINITY)
                        .hint_text("键名"),
                );
                if d.focus {
                    if d.saved_key.is_none() {
                        response.request_focus();
                    }
                    let mut state = TextEdit::load_state(ui.ctx(), response.id).unwrap_or_default();
                    let c = egui::text::CCursor::new(d.key.chars().count());
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::two(c, c)));
                    state.store(ui.ctx(), response.id);
                }
                changed |= response.changed();
                ui.label(RichText::new("值").size(12.).color(MUTED));
                let value = ui.add(
                    TextEdit::multiline(&mut d.value)
                        .id_salt(("project-property-value", target))
                        .desired_width(f32::INFINITY)
                        .desired_rows(2)
                        .hint_text("值"),
                );
                if d.focus && d.saved_key.is_some() {
                    value.request_focus();
                }
                d.focus = false;
                changed |= value.changed();
            });
        if changed {
            self.observe_draft();
        }
        if discard {
            self.draft = None;
            if self.dirty {
                self.next_save = Some(Instant::now() + AUTO_SAVE_DELAY);
            } else {
                self.next_save = None;
            }
            self.error = None;
            if self.recovery_active {
                self.sync_recovery();
            }
        } else if finish && self.flush() {
            self.draft = None;
            if self.recovery_active {
                self.sync_recovery();
            }
        }
    }
}

fn clipped_text(ui: &egui::Ui, r: Rect, text: &str, color: Color32, font: FontId) {
    if r.width() > 0. {
        ui.painter().with_clip_rect(r).text(
            r.left_center(),
            Align2::LEFT_CENTER,
            text,
            font,
            color,
        );
    }
}
fn property_table(
    ui: &mut egui::Ui,
    db: &ProjectDb,
    t: Target,
    props: &[Effective],
    max_height: f32,
    read_only: bool,
) -> Option<PropAction> {
    let mut action = None;
    Frame::new()
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(5)
        .show(ui, |ui| {
            let width = ui.available_width().max(70.);
            let compact = width < 320.;
            let key_w = (width * 0.28).max(60.);
            let value_w = (width * 0.42).max(74.);
            let source_x = (key_w + value_w).min(width - 55.);
            if !compact {
                let (r, _) = ui.allocate_exact_size(Vec2::new(width, 30.), Sense::hover());
                let p = ui.painter();
                p.rect_filled(r, 3., BG);
                for (x, name) in [(8., "名称"), (key_w + 6., "值"), (source_x + 4., "来源")] {
                    p.text(
                        r.left_center() + Vec2::new(x, 0.),
                        Align2::LEFT_CENTER,
                        name,
                        heading(12.),
                        TEXT,
                    );
                }
            }
            egui::ScrollArea::vertical()
                .id_salt(("property-table", t))
                .max_height(max_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if props.is_empty() {
                        ui.add_space(16.);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("暂无键值，点击上方新建。")
                                    .color(MUTED)
                                    .size(13.),
                            );
                        });
                        ui.add_space(16.);
                    }
                    for prop in props {
                        let own = prop.source == t.id;
                        let source = if own {
                            "当前节点"
                        } else {
                            db.title(Target {
                                area: t.area,
                                id: prop.source,
                            })
                        };
                        let row_height = if compact { 65. } else { 38. };
                        let (r, _) =
                            ui.allocate_exact_size(Vec2::new(width, row_height), Sense::hover());
                        let act_rect = if compact {
                            Rect::from_min_max(
                                egui::pos2(r.right() - 48., r.bottom() - 27.),
                                r.right_bottom() - Vec2::new(3., 3.),
                            )
                        } else {
                            Rect::from_min_max(
                                egui::pos2(r.right() - 43., r.top() + 4.),
                                r.right_bottom() - Vec2::new(3., 4.),
                            )
                        };
                        let main_rect = Rect::from_min_max(
                            r.min,
                            egui::pos2(
                                if compact { r.right() } else { act_rect.left() },
                                if compact { act_rect.top() } else { r.bottom() },
                            ),
                        );
                        let response = ui.interact(
                            main_rect,
                            ui.id().with((t, &prop.key, "prop")),
                            if own && !read_only {
                                Sense::click()
                            } else {
                                Sense::hover()
                            },
                        );
                        let action_button_response = ui.interact(
                            act_rect,
                            ui.id().with((t, &prop.key, "prop-action")),
                            if read_only {
                                Sense::hover()
                            } else {
                                Sense::click()
                            },
                        );
                        let p = ui.painter();
                        if response.hovered() || action_button_response.hovered() {
                            p.rect_filled(r, 0., HOVER);
                        }
                        let key_color = if own { TEXT } else { MUTED };
                        let value_color = if own { TEXT } else { MUTED };
                        let display_value = prop.value.replace(['\r', '\n'], " ");
                        let font = FontId::proportional(13.);
                        if compact {
                            let top = Rect::from_min_size(
                                r.min + Vec2::new(8., 4.),
                                Vec2::new(width - 16., 20.),
                            );
                            clipped_text(ui, top, &prop.key, key_color, heading(13.));
                            clipped_text(
                                ui,
                                top.translate(Vec2::new(0., 20.)),
                                &display_value,
                                value_color,
                                font.clone(),
                            );
                            let src = Rect::from_min_max(
                                egui::pos2(r.left() + 8., r.bottom() - 24.),
                                egui::pos2(act_rect.left() - 5., r.bottom() - 3.),
                            );
                            clipped_text(ui, src, source, MUTED, FontId::proportional(11.));
                        } else {
                            clipped_text(
                                ui,
                                Rect::from_min_max(
                                    r.min + Vec2::new(8., 0.),
                                    egui::pos2(r.left() + key_w - 5., r.bottom()),
                                ),
                                &prop.key,
                                key_color,
                                font.clone(),
                            );
                            clipped_text(
                                ui,
                                Rect::from_min_max(
                                    r.min + Vec2::new(key_w + 6., 0.),
                                    egui::pos2(r.left() + source_x - 5., r.bottom()),
                                ),
                                &display_value,
                                value_color,
                                font.clone(),
                            );
                            let src = Rect::from_min_max(
                                egui::pos2(r.left() + source_x + 4., r.top() + 9.),
                                egui::pos2(act_rect.left() - 3., r.bottom() - 9.),
                            );
                            if src.width() > 15. {
                                p.rect_filled(src, 4., BG);
                                clipped_text(
                                    ui,
                                    src.shrink2(Vec2::new(3., 0.)),
                                    source,
                                    MUTED,
                                    FontId::proportional(11.),
                                );
                            }
                            p.line_segment(
                                [
                                    r.left_top() + Vec2::new(key_w, 0.),
                                    r.left_bottom() + Vec2::new(key_w, 0.),
                                ],
                                Stroke::new(1_f32, LINE),
                            );
                            p.line_segment(
                                [
                                    r.left_top() + Vec2::new(source_x, 0.),
                                    r.left_bottom() + Vec2::new(source_x, 0.),
                                ],
                                Stroke::new(1_f32, LINE),
                            );
                        }
                        if !read_only {
                            p.text(
                                act_rect.center(),
                                Align2::CENTER_CENTER,
                                if own { "删除" } else { "覆盖" },
                                FontId::proportional(12.),
                                if own { RED } else { BLUE },
                            );
                            if action_button_response.clicked() {
                                action = Some(if own {
                                    PropAction::Delete(prop.key.clone())
                                } else {
                                    PropAction::Override(prop.key.clone())
                                });
                            } else if own && response.clicked() {
                                action =
                                    Some(PropAction::Edit(prop.key.clone(), prop.value.clone()));
                            }
                        }
                        let hint = if own {
                            "点击编辑本地键值".to_owned()
                        } else {
                            format!(
                                "继承自：{}；点击覆盖创建本地键值。",
                                db.path(Target {
                                    area: t.area,
                                    id: prop.source
                                })
                            )
                        };
                        response.on_hover_text(hint);
                        p.line_segment(
                            [r.left_bottom(), r.right_bottom()],
                            Stroke::new(1_f32, LINE),
                        );
                    }
                });
        });
    action
}
