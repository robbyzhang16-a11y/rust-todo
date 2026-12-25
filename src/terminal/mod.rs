//! User-operated native PTY for Bash. Intentionally independent of the AI agent:
//! it exposes no tool to the model and launches nothing until a user acts.
mod pty;
mod shell;
#[cfg(test)]
mod tests;
mod ui;

use eframe::egui::Context;
use portable_pty::PtySize;
use pty::{Control, Session};
pub use shell::detect_bash;
use shell::{executable, manual_payload, selected_payload};
use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub struct TerminalPanel {
    session: Option<Session>,
    size: PtySize,
    output: String,
    generation: u64,
    sent_prompt: u64,
    pending: Option<Vec<u8>>,
    started: Option<Instant>,
    input: String,
    history: Vec<String>,
    history_pos: Option<usize>,
    notice: String,
    focus_input: bool,
    input_ime: bool,
}
impl Default for TerminalPanel {
    fn default() -> Self {
        Self {
            session: None,
            size: PtySize::default(),
            output: String::new(),
            generation: 0,
            sent_prompt: 0,
            pending: None,
            started: None,
            input: String::new(),
            history: vec![],
            history_pos: None,
            notice: String::new(),
            focus_input: false,
            input_ime: false,
        }
    }
}

impl TerminalPanel {
    pub fn is_connected(&self) -> bool {
        self.session.as_ref().is_some_and(Session::alive)
    }
    fn connect(&mut self, bash_path: &str, ctx: &Context) -> bool {
        if self.is_connected() {
            return true;
        }
        match executable(bash_path) {
            Ok(exe) => {
                self.session = Some(Session::start(exe, self.size, ctx.clone()));
                self.generation = 0;
                self.sent_prompt = 0;
                self.output.clear();
                self.started = Some(Instant::now());
                self.notice.clear();
                self.focus_input = true;
                true
            }
            Err(e) => {
                self.notice = e;
                false
            }
        }
    }
    pub fn stop_for_update(&mut self) {
        self.refresh();
        self.pending = None;
        if let Some(session) = self.session.take() {
            // Interrupt the shell immediately, not when its current command
            // finishes. Give the worker a bounded moment to terminate it.
            let _ = session.control.send(Control::Close);
            let until = Instant::now() + Duration::from_millis(200);
            while session.alive() && Instant::now() < until {
                thread::sleep(Duration::from_millis(10));
            }
        }
        self.started = None;
        self.notice = "Bash 因应用升级已中断。".into();
    }
    fn disconnect(&mut self) {
        self.refresh();
        self.pending = None;
        self.session = None;
        self.started = None;
        self.notice = "Bash 已断开。".into();
    }
    fn prompt(&self) -> u64 {
        self.session
            .as_ref()
            .and_then(|s| s.shared.lock().ok().map(|st| st.prompt))
            .unwrap_or(0)
    }
    fn ready(&self) -> bool {
        self.is_connected() && self.prompt() > self.sent_prompt
    }
    fn send_bytes(&mut self, bytes: Vec<u8>, consumes_prompt: bool) -> bool {
        let Some(session) = &self.session else {
            return false;
        };
        let prompt = self.prompt();
        match session.input.try_send(bytes) {
            Ok(()) => {
                if consumes_prompt {
                    self.sent_prompt = self.sent_prompt.max(prompt);
                }
                self.notice.clear();
                true
            }
            Err(mpsc::TrySendError::Full(_)) => {
                self.notice = "终端输入队列已满，请稍后重试。".into();
                false
            }
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.notice = "Bash 连接已关闭。".into();
                false
            }
        }
    }
    /// Called only after the user's explicit note context-menu selection.
    pub fn execute(&mut self, command: &str, bash_path: &str, ctx: &Context) {
        let payload = match selected_payload(command) {
            Ok(p) => p,
            Err(e) => {
                self.notice = e;
                return;
            }
        };
        let connected = self.is_connected();
        if connected && !self.ready() {
            if self.started.is_some() && self.prompt() == 0 && self.pending.is_none() {
                self.pending = Some(payload);
                self.notice = "等待 Bash 启动后执行所选命令…".into();
            } else {
                self.notice = "Bash 正在执行命令，请等待完成或先中断，再执行选中的命令。".into();
            }
            return;
        }
        if !self.input.is_empty() {
            self.notice = "输入框中还有未发送的命令，请清空或发送后重试。".into();
            return;
        }
        if !self.connect(bash_path, ctx) {
            return;
        }
        if self.ready() {
            let _ = self.send_bytes(payload, true);
        } else {
            self.pending = Some(payload);
            self.notice = "等待 Bash 启动后执行所选命令…".into();
        }
        self.focus_input = true;
        ctx.request_repaint();
    }
    fn interrupt(&mut self) {
        if self.pending.take().is_some() {
            self.notice = "已取消等待执行的命令。".into();
        }
        if self.is_connected() {
            let _ = self.send_bytes(vec![3], true);
        }
        self.focus_input = true;
    }
    fn refresh(&mut self) {
        if let Some(session) = &self.session {
            if let Ok(mut s) = session.shared.lock() {
                if self.generation != s.generation {
                    self.output = s.output();
                    self.generation = s.generation;
                    if s.closed {
                        self.pending = None;
                        self.started = None;
                        self.notice = s.status.clone();
                    } else if s.status.contains("失败") {
                        self.notice = s.status.clone();
                    }
                }
            }
        }
    }
    fn tick(&mut self, ctx: &Context) {
        self.refresh();
        if self.ready() {
            self.started = None;
            if let Some(payload) = self.pending.take() {
                self.send_bytes(payload, true);
            }
        } else if self
            .started
            .is_some_and(|t| t.elapsed() > Duration::from_secs(20))
        {
            self.pending = None;
            self.started = None;
            self.notice =
                "Bash 未返回预期提示符，已取消自动提交。请检查路径或通过输入框操作。".into();
        }
        if self.is_connected() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
    /// Screen geometry comes from the view; session resize is controlled here.
    fn resize_to(&mut self, next: PtySize) {
        if next.cols != self.size.cols || next.rows != self.size.rows {
            self.size = next;
            if let Some(s) = &self.session {
                let _ = s.control.send(Control::Resize(next));
            }
        }
    }
    fn submit_manual(&mut self, bash_path: &str, ctx: &Context) {
        if !self.is_connected() {
            if !self.connect(bash_path, ctx) {
                return;
            }
            if self.input.trim().is_empty() {
                return;
            }
            let cmd = self.input.clone();
            match selected_payload(&cmd) {
                Ok(payload) => {
                    self.pending = Some(payload);
                    self.remember(cmd);
                    self.input.clear();
                }
                Err(e) => {
                    self.notice = e;
                }
            }
            return;
        }
        if self.pending.is_some() {
            self.notice = "等待 Bash 启动，请稍候。".into();
            return;
        }
        let at_prompt = self.ready();
        match manual_payload(&self.input, at_prompt) {
            Ok(bytes) => {
                if self.send_bytes(bytes, true) {
                    let cmd = std::mem::take(&mut self.input);
                    // Do not record input fed to interactive programs (e.g. a
                    // password prompt) as local command history.
                    if at_prompt {
                        self.remember(cmd);
                    }
                }
            }
            Err(e) => self.notice = e,
        }
        self.history_pos = None;
        self.focus_input = true;
    }
    fn remember(&mut self, cmd: String) {
        if cmd.is_empty() || self.history.last() == Some(&cmd) {
            return;
        }
        if self.history.len() >= 100 {
            self.history.remove(0);
        }
        self.history.push(cmd);
        self.history_pos = None;
    }
}
