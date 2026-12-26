//! Task detail panel.
use super::super::{model::*, TodoWorkspace};
use super::calendar::calendar_picker;
use super::row_text;
use crate::theme::*;
use eframe::egui::{
    self, Align, Align2, Color32, Context, Frame, Layout, Rect, RichText, Stroke, TextEdit, Vec2,
};
impl TodoWorkspace {
    pub(crate) fn detail(&mut self, ctx: &Context) -> Option<Rect> {
        if self.draft.is_none() {
            return None;
        }
        let mut close = false;
        let mut retry = false;
        let mut discard = false;
        let mut delete = false;
        let (initial, min_width, max_width) = detail_widths(ctx.available_rect().width());
        let panel = egui::SidePanel::right("details")
            .default_width(initial)
            .min_width(min_width)
            .max_width(max_width)
            .resizable(true)
            .show_separator_line(true)
            .frame(
                Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(egui::Margin::symmetric(22, 12)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    row_text(ui, "任务详情", 78., 34., heading(14.), TEXT);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(quiet_button("×").min_size(Vec2::new(26., 25.)))
                            .clicked()
                        {
                            close = true
                        }
                        if ui.available_width() > 92. {
                            let d = self.draft.as_ref().expect("draft");
                            let (label, c) = if d.save_failed() {
                                ("未保存", RED)
                            } else if d.dirty() {
                                ("自动保存中…", MUTED)
                            } else if d.task.id == 0 {
                                ("填写名称后自动保存", MUTED)
                            } else {
                                ("已自动保存", MUTED)
                            };
                            ui.add(
                                egui::Label::new(RichText::new(label).size(12.).color(c))
                                    .truncate(),
                            )
                            .on_hover_text(&self.message);
                        }
                    });
                });
                ui.separator();
                ui.add_space(8.);
                let d = self.draft.as_mut().unwrap();
                let body_height = (ui.available_height() - 54.).max(60.);
                egui::ScrollArea::vertical()
                    .id_salt("detail-body")
                    .auto_shrink([false, false])
                    .max_height(body_height)
                    .show(ui, |ui| {
                        ui.add_space(10.);
                        ui.add(
                            TextEdit::singleline(&mut d.task.title)
                                .desired_width(f32::INFINITY)
                                .font(heading(25.))
                                .margin(egui::Margin::ZERO)
                                .frame(false)
                                .hint_text("未命名任务"),
                        );
                        ui.add_space(10.);
                        label(ui, "负责人");
                        ui.add_space(3.);
                        ui.add(
                            TextEdit::singleline(&mut d.task.assignee)
                                .desired_width(f32::INFINITY)
                                .hint_text("填写负责人（可选）")
                                .margin(egui::Margin::symmetric(8, 6)),
                        );
                        ui.add_space(12.);
                        label(ui, "状态");
                        ui.add_space(3.);
                        let width = ui.available_width();
                        let per_row = if width >= 254. { 4 } else { 2 };
                        for row in Status::ALL.chunks(per_row) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 7.;
                                let each = ((ui.available_width() - 7. * (row.len() - 1) as f32)
                                    / row.len() as f32)
                                    .max(20.);
                                for &s in row {
                                    if chip(ui, s.label(), each, d.task.status == s, 34.).clicked()
                                    {
                                        d.task.status = s;
                                    }
                                }
                            });
                        }
                        ui.add_space(12.);
                        label(ui, "优先级");
                        ui.add_space(3.);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.;
                            let each = ((ui.available_width() - 14.) / 3.).max(20.);
                            for p in Priority::ALL {
                                if chip(ui, p.label(), each, d.task.priority == p, 34.).clicked() {
                                    d.task.priority = p
                                }
                            }
                        });
                        ui.add_space(12.);
                        label(ui, "截止时间");
                        ui.add_space(3.);
                        calendar_picker(ui, &mut d.due, &mut d.calendar_month);
                        ui.add_space(12.);
                        ui.separator();
                        ui.add_space(4.);
                        ui.horizontal(|ui| {
                            row_text(ui, "描述", 45., 28., heading(15.), TEXT);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if chip(ui, "预览", 50., self.preview, 26.).clicked() {
                                    self.preview = true;
                                }
                                if chip(ui, "编辑", 50., !self.preview, 26.).clicked() {
                                    self.preview = false;
                                }
                            });
                        });
                        Frame::new()
                            .fill(Color32::WHITE)
                            .stroke(Stroke::new(1_f32, LINE))
                            .corner_radius(6.)
                            .inner_margin(12)
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.set_min_height(160.);
                                if self.preview {
                                    markdown(ui, &d.task.description);
                                } else {
                                    ui.add(
                                        TextEdit::multiline(&mut d.task.description)
                                            .frame(false)
                                            .margin(egui::Margin::ZERO)
                                            .desired_width(f32::INFINITY)
                                            .desired_rows(8)
                                            .hint_text("输入描述，支持 Markdown…"),
                                    );
                                }
                            });
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    if d.save_failed() {
                        retry = ui
                            .add(quiet_button("重试"))
                            .on_hover_text("重试自动保存")
                            .clicked();
                        discard = ui
                            .add(quiet_button("放弃"))
                            .on_hover_text("仅放弃未保存修改")
                            .clicked();
                    } else if d.task.id != 0 && ui.available_width() > 180. {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "最后编辑 {}",
                                    d.task
                                        .updated_at
                                        .with_timezone(&chrono::Local)
                                        .format("%H:%M")
                                ))
                                .size(11.5)
                                .color(MUTED),
                            )
                            .truncate(),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if d.task.id != 0 {
                            delete = ui
                                .add_enabled(
                                    !self.load_failed,
                                    egui::Button::new(
                                        RichText::new("删除任务").size(12.5).color(RED),
                                    )
                                    .frame(false)
                                    .min_size(Vec2::new(72., 32.)),
                                )
                                .clicked();
                        }
                        if d.save_failed() {
                            ui.label(RichText::new("未保存").size(12.).color(RED))
                                .on_hover_text(&self.message);
                        }
                    });
                });
            });
        if retry {
            self.save_draft();
        }
        if discard {
            self.draft = None;
            self.confirm_delete = false;
            self.okay("未保存的修改已放弃")
        }
        if close && self.can_switch() {
            self.draft = None
        }
        if delete {
            self.confirm_delete = true
        }
        Some(panel.response.rect)
    }
    pub(crate) fn deletion_dialog(&mut self, ctx: &Context) {
        if self.confirm_delete {
            egui::Window::new("确认删除")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label("确定删除此任务？此操作不能撤销。");
                    ui.horizontal(|ui| {
                        if ui.button("取消").clicked() {
                            self.confirm_delete = false
                        }
                        if ui.button(RichText::new("删除").color(RED)).clicked() {
                            self.delete()
                        }
                    });
                });
        }
    }
}
// A 60/40 initial split. Keep enough space for four status chips and
// for the table columns when dragging or resizing the outer window.
pub(in crate::todo) fn detail_widths(window: f32) -> (f32, f32, f32) {
    let min = 340_f32.min(window * 0.4);
    let max = (window - 560.).max(min);
    ((window * 0.4).clamp(min, max), min, max)
}
