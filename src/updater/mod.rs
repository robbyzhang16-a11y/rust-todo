//! Public release updater. It never reads or transmits the user's task file.
#![cfg_attr(not(windows), allow(dead_code))]

mod install;
mod release;
#[cfg(test)]
mod tests;

pub use install::handle_command_line;
use install::{is_installed, launch_helper, read_result};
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
