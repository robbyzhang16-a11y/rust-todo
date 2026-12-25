//! Public release updater. It never reads or transmits the user's task file.
#![cfg_attr(not(windows), allow(dead_code))]

mod install;
mod release;
#[cfg(test)]
mod tests;

pub use install::handle_command_line;
use install::{is_installed, launch_helper, launch_restart, read_result};
use release::download_latest;
pub use release::{Event, Ready};
use std::{
    fs,
    sync::mpsc::{self, Receiver},
    time::Duration,
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub struct UpdateUi {
    receiver: Option<Receiver<Event>>,
    pending: Option<Ready>,
    restart_requested: bool,
    restart_error: Option<String>,
    pub status: String,
    pub busy: bool,
    pub error: bool,
    pub installing: bool,
}
impl Default for UpdateUi {
    fn default() -> Self {
        Self {
            receiver: None,
            pending: None,
            restart_requested: false,
            restart_error: None,
            status: "检查更新".into(),
            busy: false,
            error: false,
            installing: false,
        }
    }
}
impl UpdateUi {
    pub fn start(&mut self, ctx: &eframe::egui::Context) {
        if self.busy || self.pending.is_some() {
            return;
        }
        if !is_installed() {
            self.status = "开发环境 · 不自动更新".into();
            return;
        }
        self.busy = true;
        self.error = false;
        self.status = "正在检查更新…".into();
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = download_latest(VERSION, &tx, &ctx);
            let event = match result {
                Ok(Some(ready)) => Event::Ready(ready),
                Ok(None) => Event::Current,
                Err(e) => Event::Error(e),
            };
            let _ = tx.send(event);
            ctx.request_repaint();
        });
    }
    pub fn init(&mut self, ctx: &eframe::egui::Context) {
        if let Some(result) = read_result() {
            self.status = result.message;
            self.error = !result.ok;
            if !result.ok {
                return;
            } // Do not repeatedly retry a failed install without the user asking.
        }
        self.start(ctx);
    }
    pub fn receive(&mut self, ctx: &eframe::egui::Context) {
        if let Some(rx) = &self.receiver {
            let mut finished = false;
            loop {
                let event = match rx.try_recv() {
                    Ok(e) => e,
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        if !finished {
                            self.status = "更新服务已停止，点击重试".into();
                            self.error = true;
                            finished = true;
                        }
                        break;
                    }
                };
                match event {
                    Event::Downloading(v) => self.status = format!("正在下载 v{v}…"),
                    Event::Ready(r) => {
                        self.status = format!("v{} 下载完成，正在保存并重启", r.version);
                        self.pending = Some(r);
                        finished = true;
                    }
                    Event::Current => {
                        self.status = "已是最新版".into();
                        finished = true;
                    }
                    Event::Error(e) => {
                        self.status = format!("更新失败：{e}");
                        self.error = true;
                        finished = true;
                    }
                }
            }
            if finished {
                self.receiver = None;
                self.busy = false;
            }
        }
        if self.busy || self.pending.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }
    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }
    /// The footer and navigation rail use the same restart action. Processing
    /// it after rendering lets the application flush all editors first.
    pub fn restart_button(&mut self, ui: &mut eframe::egui::Ui) -> eframe::egui::Response {
        let label = if self.restart_error.is_some() {
            "重启失败 · 重试"
        } else {
            "重启"
        };
        let response = ui
            .add_enabled(!self.installing, crate::theme::quiet_button(label))
            .on_hover_text(
                self.restart_error
                    .as_deref()
                    .unwrap_or("保存本地数据和草稿后重启应用"),
            );
        if response.clicked() {
            self.restart_requested = true;
            self.restart_error = None;
        }
        response
    }
    pub fn take_restart_request(&mut self) -> bool {
        std::mem::take(&mut self.restart_requested)
    }
    pub fn restart_now(
        &mut self,
        ctx: &eframe::egui::Context,
        prepared: Result<(), String>,
    ) -> bool {
        self.restart_now_with(ctx, prepared, launch_restart)
    }
    fn restart_now_with(
        &mut self,
        ctx: &eframe::egui::Context,
        prepared: Result<(), String>,
        launch: impl FnOnce() -> Result<(), String>,
    ) -> bool {
        if self.installing {
            return true;
        }
        match prepared.and_then(|_| launch()) {
            Ok(()) => {
                self.installing = true;
                self.restart_error = None;
                ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Close);
                true
            }
            Err(error) => {
                self.restart_error = Some(error);
                false
            }
        }
    }
    /// A verified package already exists. Preparation is synchronous and never
    /// defers on editor focus or active sessions. A real persistence error is
    /// the only reason preparation can fail; report it and leave the app open.
    pub fn install_pending(
        &mut self,
        ctx: &eframe::egui::Context,
        prepared: Result<(), String>,
    ) -> bool {
        self.install_pending_with(ctx, prepared, launch_helper)
    }
    fn install_pending_with(
        &mut self,
        ctx: &eframe::egui::Context,
        prepared: Result<(), String>,
        launch: impl FnOnce(&Ready) -> Result<(), String>,
    ) -> bool {
        let Some(r) = self.pending.take() else {
            return false;
        };
        self.status = format!("正在升级至 v{}…", r.version);
        self.busy = true;
        match prepared.and_then(|_| launch(&r)) {
            Ok(()) => {
                self.installing = true;
                ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Close);
                true
            }
            Err(e) => {
                self.status = format!("更新失败：{e}");
                self.busy = false;
                self.error = true;
                if let Some(stage) = r.path.parent() {
                    let _ = fs::remove_dir_all(stage);
                }
                false
            }
        }
    }
    pub fn can_check(&self) -> bool {
        !self.busy && self.pending.is_none()
    }
}
