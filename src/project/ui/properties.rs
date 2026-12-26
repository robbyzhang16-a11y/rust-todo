//! Key/value property table, inheritance sources, and autosaving inline editor.
use super::super::{
    model::{Effective, ProjectDb, Target},
    ProjectPanel, PropAction, PropertyDraft,
};
use crate::storage::AUTO_SAVE_DELAY;
use crate::theme::{
    action_button, heading, quiet_button, BG, BLUE, HOVER, LINE, MUTED, RED, SELECT_ROW, TEXT,
};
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
        let current = self.db.title(target);
        let wide = ui.available_width() >= 380.;
        let width = ui.available_width().max(1.);
        let status_w = if wide { 120. } else { 0. };
        let (header, _) = ui.allocate_exact_size(Vec2::new(width, 35.), Sense::hover());
        let crumb_rect = Rect::from_min_max(
            header.min,
            egui::pos2(
                (header.right() - status_w).max(header.left()),
                header.bottom(),
            ),
        );
        let parent = self.db.node(target).and_then(|n| n.parent).map(|id| {
            self.db.path(Target {
                area: target.area,
                id,
            })
        });
        let current_font = heading(17.);
        let current_galley =
            ui.painter()
                .layout_no_wrap(current.to_owned(), current_font.clone(), TEXT);
        let current_w = (current_galley.rect.width() + 4.).min(crumb_rect.width());
        let parent_w = parent.as_ref().map_or(0., |parent| {
            let full = ui
                .painter()
                .layout_no_wrap(format!("{parent}  ›"), FontId::proportional(13.), MUTED)
                .rect
                .width()
                + 4.;
            full.min((crumb_rect.width() - current_w).max(0.))
                .min(crumb_rect.width() * 0.55)
        });
        if let Some(parent) = parent.filter(|_| parent_w > 35.) {
            let parent_rect =
                Rect::from_min_size(crumb_rect.min, Vec2::new(parent_w, crumb_rect.height()));
            clipped_text(
                ui,
                parent_rect,
                &format!("{parent}  ›"),
                MUTED,
                FontId::proportional(13.),
            );
        }
        let current_left = if parent_w > 35. {
            crumb_rect.left() + parent_w + 4.
        } else {
            crumb_rect.left()
        };
        clipped_text(
            ui,
            Rect::from_min_max(
                egui::pos2(current_left.min(crumb_rect.right()), crumb_rect.top()),
                crumb_rect.max,
            ),
            current,
            TEXT,
            current_font,
        );
        ui.interact(
            crumb_rect,
            ui.id().with("project-breadcrumb"),
            Sense::hover(),
        )
        .on_hover_text(title);
        if wide && self.error.is_none() {
            clipped_text(
                ui,
                Rect::from_min_max(
                    egui::pos2(header.right() - status_w, header.top()),
                    header.max,
                ),
                if self.dirty || self.draft.as_ref().is_some_and(PropertyDraft::dirty) {
                    "自动保存中…"
                } else {
                    "✓ 已自动保存"
                },
                MUTED,
                FontId::proportional(12.),
            );
        } else {
            self.status(ui);
        }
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
                .add_enabled(!self.load_failed, action_button("＋ 新建键值").min_size(Vec2::new(104.,32.)))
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
        let _ = max_height;
        let table_height =
            (ui.available_height() - 48. - if editor_open { 190. } else { 0. }).max(35.);
        let visible_count = props.len();
        if let Some(a) = property_table(
            ui,
            &self.db,
            target,
            &props,
            table_height,
            self.load_failed,
            &mut self.property_columns,
            &mut self.selected_property,
        ) {
            self.prop_action(target, a);
        }
        if self.draft.as_ref().is_some_and(|d| d.target == target) {
            self.draw_draft(ui, target);
        }
        ui.add_space(7.);
        ui.horizontal_wrapped(|ui| {
            let summary = if ProjectDb::is_global(target) {
                format!("{visible_count} 个公共键值 · 手动引用")
            } else if self.show_inherited {
                format!("{visible_count} 个键值 · 含继承属性")
            } else {
                format!("{visible_count} 个当前节点键值 · 继承属性已隐藏")
            };
            ui.label(RichText::new(summary).size(12.).color(MUTED));
            if ui.available_width() >= 190. {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new("拖动列边界调整宽度  ·  双击编辑")
                            .size(11.)
                            .color(MUTED),
                    );
                });
            }
        });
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

// Paint truncation with an actual ellipsis, rather than clipping a partial
// glyph at the column boundary. Full key/value is revealed only on intentional
// hover or copy of the displayed row.
pub(super) fn clipped_text(ui: &egui::Ui, r: Rect, text: &str, color: Color32, font: FontId) {
    if r.width() <= 0. || r.height() <= 0. {
        return;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap.max_width = r.width();
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    let galley = ui.fonts(|fonts| fonts.layout_job(job));
    ui.painter().with_clip_rect(r).galley(
        egui::pos2(r.left(), r.center().y - galley.rect.height() * 0.5),
        galley,
        color,
    );
}

const TABLE_MIN: f32 = 420.;
const MIN_KEY: f32 = 78.;
const MIN_VALUE: f32 = 116.;
const MIN_SOURCE: f32 = 150.;

fn boundaries(width: f32, columns: [f32; 2]) -> [f32; 2] {
    let key = (width * columns[0]).clamp(MIN_KEY, (width - MIN_SOURCE - MIN_VALUE).max(MIN_KEY));
    let source =
        (width * columns[1]).clamp(key + MIN_VALUE, (width - MIN_SOURCE).max(key + MIN_VALUE));
    [key, source]
}

fn resize_columns(ui: &mut egui::Ui, r: Rect, columns: &mut [f32; 2]) -> [f32; 2] {
    let mut ends = boundaries(r.width(), *columns);
    for index in 0..2 {
        let x = r.left() + ends[index];
        let handle =
            Rect::from_center_size(egui::pos2(x, r.center().y), Vec2::new(12., r.height()));
        let drag = ui
            .interact(
                handle,
                ui.id().with(("project-property-resize", index)),
                Sense::drag(),
            )
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
            .on_hover_text("拖动调整列宽");
        if drag.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            if let Some(pos) = ui.ctx().pointer_interact_pos() {
                let pos = pos.x - r.left();
                ends[index] = if index == 0 {
                    pos.clamp(MIN_KEY, ends[1] - MIN_VALUE)
                } else {
                    pos.clamp(ends[0] + MIN_VALUE, r.width() - MIN_SOURCE)
                };
                *columns = [ends[0] / r.width(), ends[1] / r.width()];
            }
        }
        let x = r.left() + ends[index];
        ui.painter().line_segment(
            [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())],
            Stroke::new(1_f32, LINE),
        );
        for dy in [-4., 0., 4.] {
            ui.painter().circle_filled(
                egui::pos2(x - 6., r.center().y + dy),
                1.,
                if drag.hovered() || drag.dragged() {
                    BLUE
                } else {
                    MUTED
                },
            );
        }
    }
    ends
}

#[allow(clippy::too_many_arguments)]
fn property_table(
    ui: &mut egui::Ui,
    db: &ProjectDb,
    t: Target,
    props: &[Effective],
    max_height: f32,
    read_only: bool,
    columns: &mut [f32; 2],
    selected: &mut Option<(Target, String)>,
) -> Option<PropAction> {
    let mut action = None;
    if selected
        .as_ref()
        .is_some_and(|(target, key)| *target != t || !props.iter().any(|p| p.key == *key))
    {
        *selected = None;
    }
    Frame::new()
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(6)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            let width = ui.available_width().max(1.);
            let compact = width < TABLE_MIN;
            let [key_w, source_x] = if compact {
                [width, width]
            } else {
                let (r, _) = ui.allocate_exact_size(Vec2::new(width, 33.), Sense::hover());
                ui.painter().rect_filled(r, 4., BG);
                let ends = resize_columns(ui, r, columns);
                for (from, to, name) in [
                    (0., ends[0], "名称"),
                    (ends[0], ends[1], "值"),
                    (ends[1], width, "来源"),
                ] {
                    clipped_text(
                        ui,
                        Rect::from_min_max(
                            egui::pos2(r.left() + from + 10., r.top()),
                            egui::pos2(
                                (r.left() + to - 12.).max(r.left() + from + 10.),
                                r.bottom(),
                            ),
                        ),
                        name,
                        MUTED,
                        FontId::proportional(12.),
                    );
                }
                ends
            };
            let row_height = if compact { 72. } else { 39. };
            egui::ScrollArea::vertical()
                .id_salt(("property-table", t))
                .max_height(max_height)
                .auto_shrink([false, true])
                .show_rows(ui, row_height, props.len(), |ui, range| {
                    if props.is_empty() {
                        ui.add_space(12.);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("暂无键值，点击上方新建。")
                                    .color(MUTED)
                                    .size(13.),
                            );
                        });
                        ui.add_space(12.);
                    }
                    for prop in &props[range] {
                        let own = prop.source == t.id;
                        let source = if own {
                            "当前节点"
                        } else {
                            db.title(Target {
                                area: t.area,
                                id: prop.source,
                            })
                        };
                        let (r, _) =
                            ui.allocate_exact_size(Vec2::new(width, row_height), Sense::hover());
                        let action_w = (width / 3.).min(45.);
                        let action_top = if compact {
                            r.bottom() - 25.
                        } else {
                            r.top() + 4.
                        };
                        let right_rect = Rect::from_min_max(
                            egui::pos2(r.right() - action_w, action_top),
                            r.right_bottom(),
                        );
                        let copy_rect = right_rect.translate(Vec2::new(-action_w, 0.));
                        let main_rect = if compact {
                            Rect::from_min_max(r.min, egui::pos2(r.right(), action_top))
                        } else {
                            Rect::from_min_max(r.min, egui::pos2(copy_rect.left(), r.bottom()))
                        };
                        let id = ui.id().with((t, &prop.key, "prop"));
                        let response = ui.interact(main_rect, id, Sense::click());
                        let copy = ui.interact(copy_rect, id.with("copy"), Sense::click());
                        let change = ui.interact(
                            right_rect,
                            id.with("change"),
                            if read_only {
                                Sense::hover()
                            } else {
                                Sense::click()
                            },
                        );
                        let over = response.hovered()
                            || copy.hovered()
                            || change.hovered()
                            || ui.rect_contains_pointer(r);
                        let is_selected = selected
                            .as_ref()
                            .is_some_and(|(target, key)| *target == t && *key == prop.key);
                        let focused =
                            response.has_focus() || copy.has_focus() || change.has_focus();
                        if response.clicked() {
                            response.request_focus();
                            *selected = Some((t, prop.key.clone()));
                        }
                        if is_selected || over || focused {
                            ui.painter().rect_filled(
                                r,
                                0.,
                                if is_selected || focused {
                                    SELECT_ROW
                                } else {
                                    HOVER
                                },
                            );
                            if is_selected || focused {
                                ui.painter().rect_filled(
                                    Rect::from_min_size(r.min, Vec2::new(2., r.height())),
                                    0.,
                                    BLUE,
                                );
                            }
                        }
                        let fg = if own { TEXT } else { MUTED };
                        let value = prop.value.replace(['\r', '\n'], " ");
                        let value_font = if value.is_ascii() {
                            FontId::monospace(12.5)
                        } else {
                            FontId::proportional(13.)
                        };
                        let (key_rect, value_rect, src_rect) = if compact {
                            (
                                Rect::from_min_size(
                                    r.min + Vec2::new(8., 2.),
                                    Vec2::new((width - 16.).max(0.), 22.),
                                ),
                                Rect::from_min_size(
                                    r.min + Vec2::new(8., 24.),
                                    Vec2::new((width - 16.).max(0.), 21.),
                                ),
                                Rect::from_min_max(
                                    egui::pos2(r.left() + 8., action_top),
                                    egui::pos2(
                                        (copy_rect.left() - 3.).max(r.left() + 8.),
                                        r.bottom() - 2.,
                                    ),
                                ),
                            )
                        } else {
                            for x in [key_w, source_x] {
                                ui.painter().line_segment(
                                    [
                                        egui::pos2(r.left() + x, r.top()),
                                        egui::pos2(r.left() + x, r.bottom()),
                                    ],
                                    Stroke::new(1_f32, LINE),
                                );
                            }
                            (
                                Rect::from_min_max(
                                    r.min + Vec2::new(10., 0.),
                                    egui::pos2(r.left() + key_w - 7., r.bottom()),
                                ),
                                Rect::from_min_max(
                                    r.min + Vec2::new(key_w + 10., 0.),
                                    egui::pos2(r.left() + source_x - 7., r.bottom()),
                                ),
                                Rect::from_min_max(
                                    egui::pos2(r.left() + source_x + 5., r.top() + 8.),
                                    egui::pos2(
                                        (copy_rect.left() - 3.).max(r.left() + source_x + 5.),
                                        r.bottom() - 8.,
                                    ),
                                ),
                            )
                        };
                        clipped_text(
                            ui,
                            key_rect,
                            &prop.key,
                            fg,
                            if compact {
                                heading(13.)
                            } else {
                                FontId::proportional(13.)
                            },
                        );
                        clipped_text(ui, value_rect, &value, fg, value_font);
                        if src_rect.width() > 8. {
                            ui.painter().rect_filled(src_rect, 4., BG);
                            clipped_text(
                                ui,
                                src_rect.shrink2(Vec2::new(4., 0.)),
                                source,
                                MUTED,
                                FontId::proportional(11.),
                            );
                        }
                        // Compact rows have a dedicated action strip. Keep it visible
                        // independent of hover timing and platform font metrics.
                        if compact || over || is_selected || focused {
                            for (rect, label, color) in [
                                (copy_rect, "复制", MUTED),
                                (
                                    right_rect,
                                    if own { "删除" } else { "覆盖" },
                                    if own { RED } else { BLUE },
                                ),
                            ] {
                                if label == "复制" || !read_only {
                                    ui.painter().with_clip_rect(rect).text(
                                        rect.center(),
                                        Align2::CENTER_CENTER,
                                        label,
                                        FontId::proportional(11.),
                                        color,
                                    );
                                }
                            }
                        }
                        copy.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "复制完整值")
                        });
                        change.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                !read_only,
                                if own {
                                    "删除键值"
                                } else {
                                    "覆盖继承键值"
                                },
                            )
                        });
                        if copy.clicked() {
                            ui.ctx().copy_text(prop.value.clone());
                        }
                        if !read_only && change.clicked() {
                            action = Some(if own {
                                PropAction::Delete(prop.key.clone())
                            } else {
                                PropAction::Override(prop.key.clone())
                            });
                        }
                        let enter =
                            response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if own && !read_only && (response.double_clicked() || enter) {
                            action = Some(PropAction::Edit(prop.key.clone(), prop.value.clone()));
                        }
                        response.clone().context_menu(|ui| {
                            if ui.button("复制完整值").clicked() {
                                ui.ctx().copy_text(prop.value.clone());
                                ui.close_menu();
                            }
                            if !read_only {
                                if own && ui.button("编辑键值").clicked() {
                                    action = Some(PropAction::Edit(
                                        prop.key.clone(),
                                        prop.value.clone(),
                                    ));
                                    ui.close_menu();
                                }
                                if ui
                                    .button(if own {
                                        "删除键值"
                                    } else {
                                        "覆盖继承键值"
                                    })
                                    .clicked()
                                {
                                    action = Some(if own {
                                        PropAction::Delete(prop.key.clone())
                                    } else {
                                        PropAction::Override(prop.key.clone())
                                    });
                                    ui.close_menu();
                                }
                            }
                        });
                        // Full value only for this visible row; inherited entries
                        // still obey the existing visual toggle.
                        // Anchor below the entire row, including the compact
                        // action strip, rather than covering the copy/delete buttons.
                        let mut tooltip = response;
                        tooltip.rect = r;
                        tooltip.on_hover_ui(|ui| {
                            ui.set_max_width(640.);
                            ui.label(RichText::new(&prop.key).strong());
                            egui::ScrollArea::vertical()
                                .id_salt(("property-value-tooltip", t, &prop.key))
                                .max_height(300.)
                                .show(ui, |ui| {
                                    ui.label(&prop.value);
                                });
                            ui.label(
                                RichText::new(if own {
                                    "双击或 Enter 编辑".to_owned()
                                } else {
                                    format!(
                                        "继承自：{}",
                                        db.path(Target {
                                            area: t.area,
                                            id: prop.source
                                        })
                                    )
                                })
                                .size(11.)
                                .color(MUTED),
                            );
                        });
                        copy.on_hover_text("复制完整值");
                        if !read_only {
                            change.on_hover_text(if own {
                                "删除键值"
                            } else {
                                "覆盖继承键值"
                            });
                        }
                        ui.painter().line_segment(
                            [r.left_bottom(), r.right_bottom()],
                            Stroke::new(1_f32, LINE),
                        );
                    }
                });
        });
    action
}
