//! Task list, filters, footer and quick-add.
use super::super::{model::*, TodoWorkspace};
use super::row_text;
use crate::theme::*;
use crate::todo::presentation::{priority_color, status_color as color};
use chrono::{DateTime, Datelike, Local};
use eframe::egui::{
    self, Align, Align2, Color32, ComboBox, Context, FontId, Frame, Layout, Rect, RichText, Sense,
    Stroke, TextEdit, Vec2,
};
impl TodoWorkspace {
    fn filter_sort(&mut self, ui: &mut egui::Ui) {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().interact_size.y = 32.;
            ComboBox::from_id_salt("sort")
                .icon(chevron)
                .width(103.)
                .selected_text(self.sort.label())
                .show_ui(ui, |ui| {
                    for s in [Sort::Due, Sort::Priority, Sort::Newest] {
                        ui.selectable_value(&mut self.sort, s, s.label());
                    }
                });
            // Preserve the existing priority and quick-view filters without a permanent sidebar.
            let extra = self.view != View::All
                || self.priority_filter.is_some()
                || self.status_filter != StatusFilter::default();
            ComboBox::from_id_salt("extra-filter")
                .icon(chevron)
                .width(78.)
                .selected_text(if extra {
                    "筛选 · 已启用"
                } else {
                    "筛选"
                })
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| {
                    label(ui, "状态");
                    let _ = status_controls(ui, &mut self.status_filter);
                    ui.separator();
                    label(ui, "快捷筛选");
                    for v in [View::All, View::Today, View::Overdue, View::High] {
                        ui.selectable_value(&mut self.view, v, v.label());
                    }
                    ui.separator();
                    label(ui, "优先级");
                    ui.selectable_value(&mut self.priority_filter, None, "全部优先级");
                    for p in Priority::ALL {
                        ui.selectable_value(&mut self.priority_filter, Some(p), p.label());
                    }
                });
        });
    }
    pub(crate) fn main_panel(
        &mut self,
        ctx: &Context,
        now: DateTime<Local>,
        updates: &mut crate::updater::UpdateUi,
    ) {
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(egui::Margin::symmetric(28, 24)),
            )
            .show(ctx, |ui| {
                let mut rows: Vec<Task> = self
                    .db
                    .tasks
                    .iter()
                    .filter(|t| {
                        self.view.matches(t, now)
                            && self.status_filter.matches(t.status)
                            && self.priority_filter.is_none_or(|p| t.priority == p)
                    })
                    .cloned()
                    .collect();
                rows.sort_by(|a, b| {
                    let done = (a.status == Status::Done).cmp(&(b.status == Status::Done));
                    if done != std::cmp::Ordering::Equal {
                        return done;
                    }
                    match self.sort {
                        Sort::Due => a
                            .due
                            .as_deref()
                            .unwrap_or("9999")
                            .cmp(b.due.as_deref().unwrap_or("9999"))
                            .then(a.priority.cmp(&b.priority)),
                        Sort::Priority => a.priority.cmp(&b.priority).then(
                            a.due
                                .as_deref()
                                .unwrap_or("9999")
                                .cmp(b.due.as_deref().unwrap_or("9999")),
                        ),
                        Sort::Newest => b.created_at.cmp(&a.created_at),
                    }
                    .then(a.id.cmp(&b.id))
                });
                let compact = ui.available_width() < 485.;
                ui.horizontal(|ui| {
                    row_text(ui, "任务列表", 77., 32., heading(18.), TEXT);
                    row_text(
                        ui,
                        &format!("{} 项", rows.len()),
                        52.,
                        32.,
                        FontId::proportional(12.),
                        MUTED,
                    );
                    if ui
                        .add_enabled(
                            !self.load_failed,
                            action_button("＋ 新建任务").min_size(Vec2::new(108., 32.)),
                        )
                        .clicked()
                    {
                        self.new_task()
                    }
                    if !compact {
                        self.filter_sort(ui);
                    }
                });
                if compact {
                    ui.horizontal(|ui| self.filter_sort(ui));
                }
                ui.separator();
                let w = ui.available_width();
                let widths = columns(w);
                let (r, _) = ui.allocate_exact_size(Vec2::new(w, 31.), Sense::hover());
                let p = ui.painter();
                p.line_segment(
                    [r.left_bottom(), r.right_bottom()],
                    Stroke::new(1_f32, LINE),
                );
                for (offset, label) in [
                    (32., "任务名称"),
                    (widths.0, "负责人"),
                    (widths.1, "状态"),
                    (widths.2, "优先级"),
                    (widths.3, "截止时间"),
                ] {
                    p.text(
                        r.left_center() + Vec2::new(offset, 0.),
                        Align2::LEFT_CENTER,
                        label,
                        FontId::proportional(12.),
                        MUTED,
                    );
                }
                let mut selected = None;
                let mut toggle = None;
                egui::ScrollArea::vertical()
                    .id_salt("tasks")
                    .auto_shrink([false, true])
                    .max_height((ui.available_height() - 62.).max(100.))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.;
                        if rows.is_empty() {
                            ui.add_space(52.);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new(if self.db.tasks.is_empty() {
                                        "还没有任务"
                                    } else {
                                        "没有符合条件的任务"
                                    })
                                    .font(heading(17.))
                                    .color(TEXT),
                                );
                                ui.add_space(5.);
                                if self.db.tasks.is_empty() {
                                    ui.label(
                                        RichText::new("创建一个任务，记录今天要做的事。")
                                            .size(13.)
                                            .color(MUTED),
                                    );
                                }
                            });
                        }
                        for task in &rows {
                            let width = ui.available_width();
                            let cols = widths;
                            let (r, response) =
                                ui.allocate_exact_size(Vec2::new(width, 52.), Sense::click());
                            let active = self.draft.as_ref().is_some_and(|d| d.task.id == task.id);
                            let p = ui.painter();
                            if active || response.hovered() {
                                p.rect_filled(r, 5., if active { SELECT_ROW } else { HOVER });
                            }
                            if active {
                                p.rect_filled(
                                    Rect::from_min_size(
                                        r.min + Vec2::new(0., 6.),
                                        Vec2::new(3., r.height() - 12.),
                                    ),
                                    1.,
                                    BLUE,
                                );
                            }

                            let cx = r.left_center() + Vec2::new(16., 0.);
                            let checkbox = Rect::from_center_size(cx, Vec2::splat(14.));
                            if task.status == Status::Done {
                                p.rect_filled(checkbox, 3., color(Status::Done).0);
                                p.line_segment(
                                    [cx + Vec2::new(-3., 0.), cx + Vec2::new(-1., 3.)],
                                    Stroke::new(1.5_f32, Color32::WHITE),
                                );
                                p.line_segment(
                                    [cx + Vec2::new(-1., 3.), cx + Vec2::new(4., -3.)],
                                    Stroke::new(1.5_f32, Color32::WHITE),
                                );
                            } else {
                                p.rect_stroke(
                                    checkbox,
                                    3.,
                                    Stroke::new(1.2_f32, Color32::from_rgb(176, 175, 170)),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            let title_rect = Rect::from_min_max(
                                r.min + Vec2::new(32., 0.),
                                egui::pos2(r.left() + cols.0 - 8., r.bottom()),
                            );
                            let tp = p.with_clip_rect(title_rect);
                            tp.text(
                                title_rect.left_center(),
                                Align2::LEFT_CENTER,
                                &task.title,
                                if active {
                                    heading(14.)
                                } else {
                                    FontId::proportional(14.)
                                },
                                if task.status == Status::Done {
                                    MUTED
                                } else {
                                    TEXT
                                },
                            );
                            let owner_rect = Rect::from_min_max(
                                egui::pos2(r.left() + cols.0, r.top()),
                                egui::pos2(r.left() + cols.1 - 8., r.bottom()),
                            );
                            p.with_clip_rect(owner_rect).text(
                                owner_rect.left_center(),
                                Align2::LEFT_CENTER,
                                if task.assignee.is_empty() {
                                    "—"
                                } else {
                                    &task.assignee
                                },
                                FontId::proportional(13.),
                                if task.assignee.is_empty() {
                                    MUTED
                                } else {
                                    TEXT
                                },
                            );
                            let (fg, bg) = color(task.status);
                            let badge = Rect::from_min_size(
                                egui::pos2(r.left() + cols.1, r.center().y - 12.),
                                Vec2::new(
                                    (if task.status == Status::Doing || task.status == Status::Done
                                    {
                                        75_f32
                                    } else {
                                        58_f32
                                    })
                                    .min((cols.2 - cols.1 - 4.).max(40.)),
                                    24.,
                                ),
                            );
                            p.rect_filled(badge, 4., bg);
                            p.text(
                                badge.center(),
                                Align2::CENTER_CENTER,
                                task.status.label(),
                                FontId::proportional(12.),
                                fg,
                            );
                            let (fg, bg) = priority_color(task.priority);
                            let tag = Rect::from_min_size(
                                egui::pos2(r.left() + cols.2, r.center().y - 12.),
                                Vec2::new(38., 24.),
                            );
                            p.rect_filled(tag, 4., bg);
                            p.text(
                                tag.center(),
                                Align2::CENTER_CENTER,
                                task.priority.label(),
                                FontId::proportional(12.),
                                fg,
                            );
                            let date_rect =
                                Rect::from_min_max(egui::pos2(r.left() + cols.3, r.top()), r.max);
                            p.with_clip_rect(date_rect).text(
                                date_rect.left_center(),
                                Align2::LEFT_CENTER,
                                display_due(task),
                                FontId::proportional(12.),
                                if task.overdue(now) || task.due_today(now) {
                                    RED
                                } else {
                                    MUTED
                                },
                            );
                            p.line_segment(
                                [r.left_bottom(), r.right_bottom()],
                                Stroke::new(1_f32, LINE),
                            );
                            if response.clicked() {
                                if response
                                    .interact_pointer_pos()
                                    .is_some_and(|pos| (pos - cx).length() < 13.)
                                {
                                    toggle = Some(task.id)
                                } else {
                                    selected = Some(task.id)
                                }
                            }
                            response.on_hover_text(if task.assignee.is_empty() {
                                task.title.clone()
                            } else {
                                format!("{}\n负责人：{}", task.title, task.assignee)
                            });
                        }
                    });
                if let Some(id) = toggle {
                    self.toggle(id)
                } else if let Some(id) = selected {
                    self.open(id)
                }
                if !self.load_failed {
                    if self.quick_open {
                        let mut add = false;
                        ui.horizontal(|ui| {
                            let response = ui.add(
                                TextEdit::singleline(&mut self.quick_add)
                                    .hint_text("输入任务名称，按 Enter 添加")
                                    .desired_width((ui.available_width() - 104.).max(100.)),
                            );
                            if response.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            {
                                add = true
                            }
                            if ui.button("添加").clicked() {
                                add = true
                            }
                            if ui.button("×").clicked() {
                                self.quick_open = false;
                            }
                        });
                        if add {
                            self.add_quick()
                        }
                    } else {
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(RichText::new("＋ 新建任务").color(MUTED))
                                        .frame(false),
                                )
                                .clicked()
                            {
                                self.quick_open = true
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new("Ctrl + N").size(11.).color(MUTED));
                            });
                        });
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("显示 {} 项任务", rows.len()))
                                .size(12.)
                                .color(MUTED),
                        );
                        let update_label = if updates.error {
                            "更新失败 · 重试".into()
                        } else if updates.busy {
                            "更新中…".into()
                        } else if !updates.can_check() {
                            "正在重启升级".into()
                        } else if updates.status == "已是最新版" {
                            "检查更新".into()
                        } else {
                            updates.status.clone()
                        };
                        ui.label(
                            RichText::new(format!("v{}", crate::updater::VERSION))
                                .size(11.)
                                .color(MUTED),
                        );
                        if ui
                            .add_enabled(updates.can_check(), quiet_button(&update_label))
                            .on_hover_text(&updates.status)
                            .clicked()
                        {
                            updates.start(ctx);
                        }
                        let _ = updates.restart_button(ui);

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(&self.message)
                                    .size(12.)
                                    .color(if self.is_error { RED } else { MUTED }),
                            );
                            if !self.font_ok {
                                ui.label(RichText::new("中文字体未找到").size(12.).color(RED));
                            }
                        });
                    });
                    ui.separator();
                });
            });
    }
}
pub(super) fn columns(w: f32) -> (f32, f32, f32, f32) {
    if w < 450. {
        // Compact table when both the editor and the global AI panel are open.
        let due = w - (w * 0.23).clamp(67., 95.);
        let priority = due - (w * 0.13).clamp(39., 56.);
        let status = priority - (w * 0.18).clamp(53., 80.);
        let owner = (status - (w * 0.16).clamp(45., 70.)).max(66.);
        return (
            owner,
            status.max(owner + 42.),
            priority.max(status + 35.),
            due,
        );
    }
    // Right-aligned minimum column widths keep the extra field readable even at the narrowest split.
    let due = w - (w * 0.20).clamp(100., 160.);
    let priority = due - (w * 0.09).clamp(58., 96.);
    let status = priority - (w * 0.13).clamp(82., 120.);
    let owner = status - (w * 0.18).clamp(80., 180.);
    (owner, status, priority, due)
}
// Compact status choices appear only when the Filters menu is opened.
pub(in crate::todo) fn status_controls(ui: &mut egui::Ui, filter: &mut StatusFilter) -> Vec<Rect> {
    let mut controls = Vec::with_capacity(5);
    let all = chip(ui, "全部", 132., filter.all(), 32.).on_hover_text("查看所有状态");
    controls.push(all.rect);
    if all.clicked() {
        filter.set_all(true);
    }
    for status in Status::ALL {
        let selected = filter.matches(status);
        let r = chip(ui, status.label(), 132., selected, 32.);
        controls.push(r.rect);
        if r.clicked() {
            *filter.selected_mut(status) = !selected;
        }
    }
    controls
}
pub(super) fn display_due(task: &Task) -> String {
    if let Some(due) = &task.due {
        if let Some(date) = due_date(due) {
            return format!(
                "{} 月 {} 日{}",
                date.month(),
                date.day(),
                due.get(10..).unwrap_or("")
            );
        }
        return due.clone();
    }
    "无截止日期".into()
}
