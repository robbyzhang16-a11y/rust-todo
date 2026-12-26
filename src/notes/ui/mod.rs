//! Main Note pane and shared status footer.
mod editor;
mod list;
mod tabs;

use super::NoteWorkspace;
use crate::theme::{quiet_button, MUTED, RED};
use eframe::egui::{self, Align, Align2, Color32, Context, Frame, Layout, RichText, Vec2};

impl NoteWorkspace {
    pub fn show(&mut self, ctx: &Context) {
        self.tabs(ctx);
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(if self.db.active.is_some() {
                        egui::Margin::ZERO
                    } else {
                        egui::Margin::symmetric(18, 14)
                    }),
            )
            .show(ctx, |ui| {
                if self.db.active.is_some() {
                    self.editor(ui);
                } else {
                    self.list(ui);
                }
            });
        if let Some(id) = self.confirm_delete {
            egui::Window::new("确认删除笔记")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label("确定删除这篇笔记？关闭标签页不需要删除笔记。");
                    ui.horizontal(|ui| {
                        if ui.button("取消").clicked() {
                            self.confirm_delete = None;
                        }
                        if ui.button(RichText::new("删除").color(RED)).clicked() {
                            self.delete(id);
                        }
                    });
                });
        }
    }
    fn footer(&mut self, ui: &mut egui::Ui, editing: bool) {
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.horizontal(|ui| {
                if editing {
                    if ui
                        .add_enabled(!self.load_failed, quiet_button("删除笔记"))
                        .clicked()
                    {
                        self.confirm_delete = self.db.active;
                    }
                } else {
                    ui.label(
                        RichText::new(format!("{} 篇笔记", self.db.notes.len()))
                            .size(12.)
                            .color(MUTED),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(error) = &self.error {
                        if self.dirty && ui.add(quiet_button("重试")).clicked() {
                            self.flush();
                        } else {
                            ui.label(RichText::new(error).size(12.).color(RED));
                        }
                    } else {
                        ui.label(
                            RichText::new(if self.dirty {
                                "自动保存中…"
                            } else if editing {
                                "已自动保存"
                            } else {
                                "本地存储 · 已就绪"
                            })
                            .size(12.)
                            .color(MUTED),
                        );
                    }
                });
            });
            ui.separator();
        });
    }
}
