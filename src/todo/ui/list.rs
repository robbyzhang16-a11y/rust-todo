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
            ui.spacing_mut().interact_size.y = 34.;
            let half = ((ui.available_width() - 42.) / 2.).clamp(30., 103.);
            ComboBox::from_id_salt("sort")
                .icon(chevron)
                .width(half)
                .truncate()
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
                .width(half.min(90.))
                .truncate()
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
        _updates: &mut crate::updater::UpdateUi,
    ) {
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(egui::Margin::symmetric(22, 12)),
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
                let compact = ui.available_width() < 540.;
                ui.horizontal_wrapped(|ui| {
                    row_text(ui, "任务列表", 82., 34., heading(20.), TEXT);
                    row_text(
                        ui,
                        &format!("{} 项", rows.len()),
                        38.,
                        34.,
                        FontId::proportional(12.),
                        MUTED,
                    );
                    if ui
                        .add_enabled(
                            !self.load_failed,
                            action_button("＋ 新建任务").min_size(Vec2::new(108., 34.)),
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
                let widths = columns((w - 10.).max(20.));
                let (r, _) = ui.allocate_exact_size(Vec2::new(w, 31.), Sense::hover());
                let p = ui.painter();
                p.line_segment(
                    [r.left_bottom(), r.right_bottom()],
                    Stroke::new(1_f32, LINE),
                );
                for (offset, label) in widths.headers() {
                    p.with_clip_rect(r).text(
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
                    .max_height((ui.available_height() - 42.).max(40.))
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
                            let (r, response) = ui.allocate_exact_size(
                                Vec2::new(width, if cols.stacked { 56. } else { 44. }),
                                Sense::click(),
                            );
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
                            let title_rect = if cols.stacked {
                                Rect::from_min_max(
                                    r.min + Vec2::new(32., 1.),
                                    egui::pos2(r.left() + cols.width - 2., r.top() + 29.),
                                )
                            } else {
                                Rect::from_min_max(
                                    r.min + Vec2::new(32., 0.),
                                    egui::pos2(r.left() + cols.title_end - 7., r.bottom()),
                                )
                            };
                            paint_cell(
                                p,
                                title_rect,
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
                            if let Some((start, end)) = cols.owner {
                                let owner_rect = Rect::from_min_max(
                                    egui::pos2(r.left() + start, r.top()),
                                    egui::pos2(r.left() + end - 7., r.bottom()),
                                );
                                paint_cell(
                                    p,
                                    owner_rect,
                                    if task.assignee.is_empty() {
                                        "—"
                                    } else {
                                        &task.assignee
                                    },
                                    FontId::proportional(13.),
                                    MUTED,
                                );
                            }
                            let (fg, bg) = color(task.status);
                            let badge = if cols.stacked {
                                Rect::from_min_size(
                                    egui::pos2(r.left() + 32., r.top() + 30.),
                                    Vec2::new((cols.width - 35.).clamp(1., 68.), 22.),
                                )
                            } else {
                                Rect::from_min_size(
                                    egui::pos2(r.left() + cols.status.0, r.center().y - 12.),
                                    Vec2::new(
                                        (cols.status.1 - cols.status.0 - 5.).clamp(1., 68.),
                                        24.,
                                    ),
                                )
                            };
                            p.with_clip_rect(r).rect_filled(badge, 4., bg);
                            p.with_clip_rect(badge.intersect(r)).text(
                                badge.center(),
                                Align2::CENTER_CENTER,
                                task.status.label(),
                                FontId::proportional(12.),
                                fg,
                            );
                            if let Some((start, end)) = cols.priority {
                                let (fg, bg) = priority_color(task.priority);
                                let tag = Rect::from_min_size(
                                    egui::pos2(r.left() + start, r.center().y - 12.),
                                    Vec2::new((end - start - 4.).clamp(1., 38.), 24.),
                                );
                                p.rect_filled(tag, 4., bg);
                                p.text(
                                    tag.center(),
                                    Align2::CENTER_CENTER,
                                    task.priority.label(),
                                    FontId::proportional(12.),
                                    fg,
                                );
                            }
                            if let Some((start, end)) = cols.due {
                                let date_rect = Rect::from_min_max(
                                    egui::pos2(r.left() + start, r.top()),
                                    egui::pos2(r.left() + end, r.bottom()),
                                );
                                paint_cell(
                                    p,
                                    date_rect,
                                    &display_due(task),
                                    FontId::proportional(12.),
                                    if task.overdue(now) || task.due_today(now) {
                                        RED
                                    } else {
                                        MUTED
                                    },
                                );
                            }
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
                            response.on_hover_text(format!(
                                "{}\n负责人：{}\n状态：{} · 优先级：{}\n{}",
                                task.title,
                                if task.assignee.is_empty() {
                                    "—"
                                } else {
                                    &task.assignee
                                },
                                task.status.label(),
                                task.priority.label(),
                                display_due(task)
                            ));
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
                                    .desired_width((ui.available_width() - 104.).max(40.)),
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
            });
    }
}
#[derive(Clone, Copy, Debug)]
struct TableColumns {
    width: f32,
    title_end: f32,
    owner: Option<(f32, f32)>,
    status: (f32, f32),
    priority: Option<(f32, f32)>,
    due: Option<(f32, f32)>,
    stacked: bool,
}
impl TableColumns {
    fn headers(self) -> Vec<(f32, &'static str)> {
        let mut h = vec![(32., "任务名称")];
        if let Some((x, _)) = self.owner {
            h.push((x, "负责人"));
        }
        if !self.stacked {
            h.push((self.status.0, "状态"));
        }
        if let Some((x, _)) = self.priority {
            h.push((x, "优先级"));
        }
        if let Some((x, _)) = self.due {
            h.push((x, "截止时间"));
        }
        h
    }
}
fn columns(w: f32) -> TableColumns {
    let width = w.max(20.);
    if width < 235. {
        return TableColumns {
            width,
            title_end: width,
            owner: None,
            status: (32., width),
            priority: None,
            due: None,
            stacked: true,
        };
    }
    let mut end = width;
    let due = (width >= 372.).then(|| {
        let old = end;
        end -= (width * 0.19).clamp(95., 160.);
        (end, old)
    });
    let priority = (width >= 432.).then(|| {
        let old = end;
        end -= (width * 0.10).clamp(51., 85.);
        (end, old)
    });
    let status_end = end;
    end -= (width * 0.14).clamp(78., 110.);
    let status = (end, status_end);
    let owner = (width >= 485.).then(|| {
        let old = end;
        end -= (width * 0.15).clamp(76., 150.);
        (end, old)
    });
    TableColumns {
        width,
        title_end: end,
        owner,
        status,
        priority,
        due,
        stacked: false,
    }
}
fn paint_cell(p: &egui::Painter, rect: Rect, text: &str, font: FontId, color: Color32) {
    if rect.width() < 3. {
        return;
    }
    let mut galley = p.layout_no_wrap(text.to_owned(), font.clone(), color);
    if galley.size().x > rect.width() {
        let chars = text.chars().collect::<Vec<_>>();
        let (mut lo, mut hi) = (0, chars.len());
        while lo < hi {
            let mid = (lo + hi + 1) / 2;
            let candidate = format!("{}…", chars[..mid].iter().collect::<String>());
            if p.layout_no_wrap(candidate, font.clone(), color).size().x <= rect.width() {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        galley = p.layout_no_wrap(
            format!("{}…", chars[..lo].iter().collect::<String>()),
            font,
            color,
        );
    }
    p.with_clip_rect(rect).galley(
        egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.),
        galley,
        color,
    );
}
impl TodoWorkspace {
    pub(crate) fn footer_status(&self, now: DateTime<Local>) -> (String, bool) {
        let count = self
            .db
            .tasks
            .iter()
            .filter(|t| {
                self.view.matches(t, now)
                    && self.status_filter.matches(t.status)
                    && self.priority_filter.is_none_or(|p| t.priority == p)
            })
            .count();
        let detail = if !self.font_ok {
            "中文字体未找到"
        } else if self.message.trim().is_empty() {
            "本地存储 · 已就绪"
        } else {
            &self.message
        };
        (
            format!("显示 {count} 项任务   |   {detail}"),
            self.is_error || !self.font_ok,
        )
    }
}
#[cfg(test)]
mod adaptive_table_tests {
    use super::*;
    #[test]
    fn optional_columns_never_overlap_or_overflow() {
        for w in [
            80., 150., 234., 240., 300., 372., 432., 485., 550., 800., 1400.,
        ] {
            let c = columns(w);
            let starts = c.headers().iter().map(|h| h.0).collect::<Vec<_>>();
            assert!(starts.windows(2).all(|v| v[1] > v[0]), "{w:?}: {c:?}");
            if !c.stacked {
                assert!(c.title_end >= 110., "{w:?}: {c:?}");
                assert!(c.status.1 <= w);
            }
            assert!(c.owner.is_none() || w >= 485.);
            assert!(c.due.is_none() || w >= 372.);
        }
    }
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
