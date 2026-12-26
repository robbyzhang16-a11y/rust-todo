//! UI sends messages to Codex. No model requests or agent loop in Rust Todo.
use super::{
    bridge::{Bridge, WorkerEvent},
    codex,
    worker::build_user_prompt,
};
use crate::chat::{
    history::{merge_queued_drafts, now_seconds, ChatLine, SessionDraft},
    ChatPanel,
};
use eframe::egui::Context;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

impl ChatPanel {
    pub(in crate::chat) fn send(&mut self, ctx: &Context) {
        if self.history_selection_loading() {
            self.message = "正在加载历史会话，输入已保留。".into();
            return;
        }
        self.recall.reset();
        self.editing = None;
        self.startup_send = None;
        if self.input.trim().is_empty() && self.references.is_empty() {
            return;
        }
        if !self.poll_startup() {
            self.queue_startup_send();
            ctx.request_repaint();
            return;
        }
        if self.log_error {
            self.message = "会话文件无法读取，请先备份修复。".into();
            return;
        }
        if self.busy() {
            self.enqueue_steering();
            return;
        }
        if !self.can_start_parallel() {
            self.message = format!(
                "最多同时运行 {} 个会话，请等待其中一个结束。",
                crate::chat::parallel::MAX_CONCURRENT
            );
            return;
        }
        if self.log.is_legacy() {
            self.message =
                "这是旧 AgentAI 会话，仅保留供查看。请新建 Codex 对话，旧记录不会自动发送给模型。"
                    .into();
            return;
        }
        if let Err(e) = self
            .settings
            .validate()
            .and_then(|_| self.settings.executable().map(|_| ()))
        {
            self.message = e;
            self.settings_request = true;
            return;
        }
        let message = std::mem::take(&mut self.input);
        let references = std::mem::take(&mut self.references);
        let prompt = build_user_prompt(&message, &references);
        let prior_activity = self.last_activity;
        self.log.lines.push(ChatLine {
            role: "user".into(),
            text: message,
            references,
            trace: None,
        });
        self.last_activity = now_seconds();
        self.log.in_flight = true;
        if !self.save_log() {
            let line = self.log.lines.pop().unwrap();
            self.input = line.text;
            self.references = line.references;
            self.last_activity = prior_activity;
            self.log.in_flight = false;
            return;
        }
        self.start_worker(ctx, prompt);
    }
    fn enqueue_steering(&mut self) {
        if self.stopping {
            self.message = "正在停止，请等待结束后发送。".into();
            return;
        }
        let Some(tx) = self.steer_tx.as_ref().cloned() else {
            self.message = "Codex 未就绪，输入已保留。".into();
            return;
        };
        let draft = SessionDraft {
            input: std::mem::take(&mut self.input),
            references: std::mem::take(&mut self.references),
        };
        let prompt = build_user_prompt(&draft.input, &draft.references);
        self.log.queued.push(draft);
        if !self.save_log() || tx.send(prompt).is_err() {
            let draft = self.log.queued.pop().unwrap();
            self.input = draft.input;
            self.references = draft.references;
            self.save_log();
            return;
        }
        self.status = "正在向 Codex 插入消息…".into();
    }
    pub(super) fn return_queued_to_draft(&mut self) {
        if self.log.queued.is_empty() {
            return;
        }
        self.recall.restore(&mut self.input);
        let mut draft = SessionDraft {
            input: std::mem::take(&mut self.input),
            references: std::mem::take(&mut self.references),
        };
        merge_queued_drafts(&mut draft, std::mem::take(&mut self.log.queued));
        self.input = draft.input;
        self.references = draft.references;
        self.focus_input = true;
    }
    pub(in crate::chat) fn start_worker(&mut self, ctx: &Context, prompt: String) {
        let (tx, rx) = mpsc::channel();
        let (cancel, stop) = oneshot::channel();
        let (steer_tx, steer) = mpsc::channel();
        let settings = self.settings.clone();
        let thread = self.log.native_thread.clone();
        let fork = self.log.fork_before.clone();
        let dir = self.dir.clone();
        let bridge = Bridge {
            tx: tx.clone(),
            ctx: ctx.clone(),
        };
        self.run_diagnostics = Default::default();
        self.run_full_access = Some(settings.full_access);
        self.rx = Some(rx);
        self.cancel = Some(cancel);
        self.steer_tx = Some(steer_tx);
        self.run_ctx = Some(ctx.clone());
        self.next_checkpoint = Instant::now() + Duration::from_secs(1);
        self.stopping = false;
        self.streaming.clear();
        self.status = "正在启动 Codex…".into();
        self.message.clear();
        let job = codex::RunJob {
            settings,
            dir,
            thread,
            fork_before: fork,
            prompt,
            bridge,
            stop,
            steer,
        };
        if let Err(e) = self.submit_native(job) {
            let _ = tx.send(WorkerEvent::Done(Some(e)));
            ctx.request_repaint();
        }
    }
    fn submit_native(&mut self, job: codex::RunJob) -> Result<(), String> {
        if self.codex_service.is_none() {
            self.codex_service = Some(codex::CodexService::spawn()?);
        }
        match self.codex_service.as_ref().unwrap().submit(job) {
            Ok(()) => Ok(()),
            Err(e) => {
                // A failed Sender means the job was never accepted. Creating
                // a new service here cannot replay any user operation.
                self.codex_service = Some(codex::CodexService::spawn()?);
                self.codex_service
                    .as_ref()
                    .unwrap()
                    .submit(e.0)
                    .map_err(|_| "Codex 服务已关闭".into())
            }
        }
    }
    pub(in crate::chat) fn codex_connected(&self) -> bool {
        self.codex_service
            .as_ref()
            .is_some_and(codex::CodexService::connected)
    }
    pub(in crate::chat) fn cancel_run(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            let _ = cancel.send(());
        }
        self.stopping = true;
        self.status = "正在停止 Codex…".into();
        self.steer_tx = None;
        for req in self.pending.drain(..).chain(self.ready.drain(..)) {
            req.finish(Err("用户取消".into()));
        }
        // The queued steering RPC may have been accepted but not yet acked.
        // Preserve drafts (never automatically replay) and let the worker
        // report its final acknowledged messages before ending.
        self.save_log();
    }
}
