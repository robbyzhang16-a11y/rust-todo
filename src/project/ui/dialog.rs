//! Create, rename and explicit deletion-confirmation dialogs.
use super::super::{Dialog, ProjectPanel};
use crate::theme::{action_button, MUTED, RED};
use eframe::egui::{self, Align, Align2, Context, Layout, RichText, TextEdit, Vec2};

impl ProjectPanel {
    pub(super) fn show_dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let title = match &dialog {
            Dialog::CreateProject { .. } => "新建项目",
            Dialog::AddNode { .. } => "新建子节点",
            Dialog::Rename { .. } => "重命名节点",
            Dialog::Delete { .. } => "删除节点",
        };
        let mut open = true;
        let mut cancel = false;
        let mut submit = false;
        egui::Window::new(title)
            .id(egui::Id::new("project-dialog"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(400.)
            .show(ctx, |ui| {
                ui.set_min_width(360.);
                match &mut dialog {
                    Dialog::CreateProject { name } => {
                        ui.label("项目名称");
                        ui.add(
                            TextEdit::singleline(name)
                                .desired_width(360.)
                                .hint_text("例如：订单服务"),
                        );
                    }
                    Dialog::AddNode { parent, name } => {
                        ui.label(
                            RichText::new(format!("上级：{}", self.db.path(*parent)))
                                .size(12.)
                                .color(MUTED),
                        );
                        ui.label("节点名称");
                        ui.add(TextEdit::singleline(name).desired_width(360.));
                    }
                    Dialog::Rename { name, .. } => {
                        ui.label("名称");
                        ui.add(TextEdit::singleline(name).desired_width(360.));
                    }
                    Dialog::Delete { target } => {
                        ui.label(format!("永久删除「{}」？", self.db.path(*target)));
                        ui.label(
                            RichText::new(format!(
                                "将删除该节点及全部 {} 个节点（含子节点）和本地键值。",
                                self.db.descendants(*target).len()
                            ))
                            .color(MUTED),
                        );
                    }
                }
                if !self.dialog_error.is_empty() {
                    ui.label(RichText::new(&self.dialog_error).color(RED));
                }
                ui.add_space(10.);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    submit = ui
                        .add(action_button(match &dialog {
                            Dialog::CreateProject { .. } => "创建项目",
                            Dialog::Delete { .. } => "确认删除",
                            Dialog::Rename { .. } => "确定",
                            Dialog::AddNode { .. } => "创建节点",
                        }))
                        .clicked();
                    cancel = ui.button("取消").clicked();
                });
            });
        if submit && !self.load_failed {
            // Keep dialog visible to the recovery lifecycle until submission succeeds.
            self.dialog = Some(dialog.clone());
            match self.apply_dialog(&dialog) {
                Ok(()) => {
                    self.dialog = None;
                    self.dialog_error.clear();
                    if self.recovery_active {
                        self.sync_recovery();
                    }
                    return;
                }
                Err(e) => self.dialog_error = e,
            }
        }
        if open && !cancel {
            self.dialog = Some(dialog);
        } else {
            self.dialog = None;
            self.dialog_error.clear();
            if self.recovery_active {
                self.sync_recovery();
            }
        }
    }
}
