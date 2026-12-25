//! Frame coordination and automatic update preparation. Each feature owns
//! its persistence/recovery policy; the shell only orchestrates them.
use super::{Module, TodoApp};
use chrono::Local;
use eframe::egui::{self, Color32, Context, Frame};
use std::time::Instant;
impl TodoApp {
    pub(crate) fn prepare_update_restart(&mut self) -> Result<(), String> {
        self.todo.prepare_update_restart()?;
        if !self.notes.flush() {
            return Err("笔记保存失败，请检查本地存储后重试".into());
        }
        if !self.project.prepare_update_restart() {
            return Err("项目数据或草稿保存失败，请检查本地存储后重试".into());
        }
        if !self.right.prepare_update_restart() {
            return Err("通用设置草稿保存失败，请检查本地存储后重试".into());
        }
        if !self.chat.prepare_update_restart() {
            return Err("AI 会话或草稿保存失败，请检查本地存储后重试".into());
        }
        Ok(())
    }
}
impl eframe::App for TodoApp {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if self.updates.installing {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(30));
        let now = Local::now();
        if !self.right.settings_is_open()
            && ctx.input(|i| i.key_pressed(egui::Key::N) && i.modifiers.ctrl)
        {
            match self.module {
                Module::Todo => self.todo.new_task(),
                Module::Note => self.notes.new_note(),
                Module::Project => self.project.new_project(),
            }
        }
        if !self.right.settings_is_open()
            && ctx.input(|i| i.key_pressed(egui::Key::S) && i.modifiers.ctrl)
        {
            match self.module {
                Module::Todo => {
                    self.todo.save_draft();
                }
                Module::Note => {
                    self.notes.flush();
                }
                Module::Project => {
                    self.project.flush();
                }
            }
        }
        self.chat.poll();
        self.navigation(ctx);
        self.right.show(ctx, &mut self.chat);
        if let Some(id) = self.chat.take_open_task() {
            if self.todo.contains(id) {
                self.switch_module(Module::Todo);
                if self.module == Module::Todo {
                    self.todo.open(id);
                }
            }
        }
        if self.right.settings_is_open() {
            self.right.settings_page(ctx, &mut self.chat);
        } else if self.right.is_expanded() {
            egui::CentralPanel::default().show(ctx, |_| {});
        } else {
            match self.module {
                Module::Todo => {
                    let _ = self.todo.detail(ctx);
                    self.todo.main_panel(ctx, now, &mut self.updates);
                }
                Module::Note => self.notes.show(ctx),
                Module::Project => {
                    let excerpt = egui::CentralPanel::default()
                        .frame(Frame::new().fill(Color32::WHITE))
                        .show(ctx, |ui| self.project.show(ui))
                        .inner;
                    if let Some(excerpt) = excerpt {
                        self.right.open_ai(&mut self.chat);
                        self.chat.add_project_context(excerpt);
                        ctx.request_repaint();
                    }
                }
            }
        }
        if let Some(excerpt) = self.notes.take_ai_excerpt() {
            self.right.open_ai(&mut self.chat);
            self.chat.add_note_context(excerpt);
            ctx.request_repaint();
        }
        if let Some(command) = self.notes.take_bash_command() {
            self.right.run_selection(command, &mut self.chat, ctx);
        }
        if let Some(delay) = self.todo.auto_save_at(Instant::now()) {
            if delay.is_zero() {
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(delay);
            }
        }
        self.notes.auto_save(ctx, Instant::now());
        self.project.auto_save(ctx, Instant::now());
        self.updates.receive(ctx);
        let restart_requested = self.updates.take_restart_request();
        let update_pending = self.updates.has_pending();
        if update_pending || restart_requested {
            let prepared = self.prepare_update_restart();
            if prepared.is_ok() {
                self.right.stop_for_update();
            }
            // If a verified update has already arrived, one restart can apply
            // it. Otherwise do not wait for a background network check.
            let closing = if update_pending {
                self.updates.install_pending(ctx, prepared)
            } else {
                self.updates.restart_now(ctx, prepared)
            };
            if closing {
                return;
            }
            self.todo.cancel_update_restart();
            self.right.cancel_update_restart();
            self.project.cancel_update_restart();
            self.chat.cancel_update_restart();
        }

        for request in self.chat.take_ready() {
            // A panic in a local service must not crash the GUI or cause a
            // possibly already-completed operation to be replayed.
            let dir = self.chat.diagnostic_dir().to_path_buf();
            let key = self.chat.diagnostic_key().to_owned();
            let result =
                crate::diagnostics::guard_tool(&dir, &key, || self.agent_tool(request.op.clone()));
            request.finish(result);
        }
        if ctx.input(|i| i.viewport().close_requested())
            && !(self.todo.can_switch()
                && self.notes.flush()
                && self.project.can_leave()
                && self.chat.request_close())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        self.todo.deletion_dialog(ctx);
    }
}
