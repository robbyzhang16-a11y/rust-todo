//! User turns, steering and isolated worker creation/cancellation.
use super::bridge::{Bridge, WorkerEvent};
use super::worker::{build_user_prompt, run_agent_outcome};
use crate::chat::{
    history::{merge_queued_drafts, now_seconds, ChatLine, SessionDraft},
    ChatPanel,
};
use agentai::Message;
use eframe::egui::Context;
use futures_util::FutureExt;
use std::{
    panic::AssertUnwindSafe,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

impl ChatPanel {
    pub(in crate::chat) fn send(&mut self, ctx: &Context) {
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
            self.message = "会话文件无法读取，请备份或移走 ai-chat.json 后重启。".into();
            return;
        }
        if self.busy() {
            self.enqueue_steering();
            return;
        }
        let endpoint = match self.settings.endpoint() {
            Ok(u) => u,
            Err(e) => {
                self.message = e;
                self.settings_request = true;
                return;
            }
        };
        // Never silently send a previous provider's history to a different endpoint/model.
        if !self.log.conversation.messages.is_empty()
            && (self.log.endpoint != endpoint || self.log.model != self.settings.model.trim())
        {
            self.message = "端点或模型已更改，请先新建对话再发送。".into();
            return;
        }
        let message = std::mem::take(&mut self.input);
        let references = std::mem::take(&mut self.references);
        let prompt = build_user_prompt(&message, &references);
        let prior_endpoint = std::mem::replace(&mut self.log.endpoint, endpoint);
        let prior_model = std::mem::replace(&mut self.log.model, self.settings.model.trim().into());
        let prior_activity = self.last_activity;
        let prior_failed = self.log_save_failed;
        self.log.lines.push(ChatLine {
            role: "user".into(),
            text: message,
            references,
            trace: None,
        });
        self.last_activity = now_seconds();
        self.log.in_flight = true;
        if !self.save_log() {
            let line = self.log.lines.pop().expect("new user message");
            self.input = line.text;
            self.references = line.references;
            self.log.endpoint = prior_endpoint;
            self.log.model = prior_model;
            self.last_activity = prior_activity;
            self.log_save_failed = prior_failed;
            self.log.in_flight = false;
            return;
        }
        self.start_worker(ctx, prompt);
    }
    /// Insert a user turn while generating. Persist before cancelling so a
    /// crash cannot lose the instruction. Queued turns are never auto-replayed on startup.
    fn enqueue_steering(&mut self) {
        // A deliberate Stop cancels the queued continuation. A new send while
        // stop is still draining is an explicit instruction to resume.
        let draft = SessionDraft {
            input: std::mem::take(&mut self.input),
            references: std::mem::take(&mut self.references),
        };
        self.log.queued.push(draft);
        if !self.save_log() {
            let draft = self.log.queued.pop().unwrap();
            self.input = draft.input;
            self.references = draft.references;
            return;
        }
        self.steering = true;
        self.signal_stop("正在插入新消息…");
    }
    pub(super) fn return_queued_to_draft(&mut self) {
        if self.log.queued.is_empty() {
            return;
        }
        self.recall.restore(&mut self.input);
        let mut current = SessionDraft {
            input: std::mem::take(&mut self.input),
            references: std::mem::take(&mut self.references),
        };
        merge_queued_drafts(&mut current, std::mem::take(&mut self.log.queued));
        self.input = current.input;
        self.references = current.references;
        self.focus_input = true;
    }
    pub(super) fn resume_steering(&mut self) {
        let Some(ctx) = self.run_ctx.clone() else {
            self.return_queued_to_draft();
            self.save_log();
            return;
        };
        if self.log.queued.is_empty() {
            return;
        }
        // Keep each user message distinct in both display and protocol. All
        // but the final one become prefix messages; the last is the new run.
        let original = self.log.clone();
        let original_activity = self.last_activity;
        let queue = std::mem::take(&mut self.log.queued);
        let count = queue.len();
        let mut prompt = String::new();
        for (index, draft) in queue.into_iter().enumerate() {
            prompt = build_user_prompt(&draft.input, &draft.references);
            if index + 1 < count {
                self.log
                    .conversation
                    .messages
                    .push(Message::user(prompt.clone()));
            }
            self.log.lines.push(ChatLine {
                role: "user".into(),
                text: draft.input,
                references: draft.references,
                trace: None,
            });
        }
        self.log.in_flight = true;
        self.last_activity = now_seconds();
        if !self.save_log() {
            self.log = original;
            self.last_activity = original_activity;
            self.return_queued_to_draft();
            self.save_log();
            return;
        }
        self.start_worker(&ctx, prompt);
    }
    pub(in crate::chat) fn start_worker(&mut self, ctx: &Context, prompt: String) {
        let (tx, rx) = mpsc::channel();
        let (stop, stop_rx) = oneshot::channel();
        let settings = self.settings.clone();
        let history = self.log.conversation.clone();
        let dir = self.dir.clone();
        let worker_ctx = ctx.clone();
        let thread_tx = tx.clone();
        self.rx = Some(rx);
        self.cancel = Some(stop);
        self.run_progress = None;
        self.run_ctx = Some(ctx.clone());
        self.next_checkpoint = Instant::now() + Duration::from_secs(1);
        self.stopping = false;
        self.steering = false;
        self.streaming.clear();
        self.status = "正在连接模型…".into();
        self.message.clear();
        let launch = std::thread::Builder::new()
            .name("todo-ai".into())
            .spawn(move || {
                let initial_history = history.clone();
                let key = settings.api_key.clone();
                // Catch panics across runtime creation, config loading and the
                // streamed worker. A disconnected receiver still recovers progress.
                let result =
                    std::panic::catch_unwind(AssertUnwindSafe(|| -> Result<(), String> {
                        let runtime = tokio::runtime::Builder::new_multi_thread()
                            .worker_threads(2)
                            .enable_all()
                            .build()
                            .map_err(|e| e.to_string())?;
                        let bridge = Bridge {
                            tx: thread_tx.clone(),
                            ctx: worker_ctx.clone(),
                            extensions: Arc::new(tokio::sync::Mutex::new(
                                crate::extensions::ExtensionRuntime::load(
                                    &dir,
                                    settings.full_access,
                                ),
                            )),
                        };
                        runtime.block_on(async {
                            let extensions = bridge.extensions.clone();
                            let run = AssertUnwindSafe(run_agent_outcome(
                                settings,
                                history,
                                prompt,
                                bridge.clone(),
                                stop_rx,
                            ))
                            .catch_unwind()
                            .await;
                            // Run may be interrupted while holding a server lock; its
                            // future is dropped before shutdown starts.
                            let _ = tokio::time::timeout(
                                Duration::from_secs(5),
                                AssertUnwindSafe(async {
                                    extensions.lock().await.shutdown().await
                                })
                                .catch_unwind(),
                            )
                            .await;
                            match run {
                                Ok(outcome) => {
                                    bridge.emit(outcome);
                                    Ok(())
                                }
                                Err(_) => Err("AI 工作线程发生异常".to_owned()),
                            }
                        })
                    }));
                let error = match result {
                    Ok(Ok(())) => return,
                    Ok(Err(e)) => e,
                    Err(_) => "AI 工作线程发生异常".into(),
                };
                crate::diagnostics::record_error(&dir, "AI 工作线程", &error, &[&key]);
                let _ = thread_tx.send(WorkerEvent::Done(initial_history, None, Some(error)));
                worker_ctx.request_repaint();
            });
        if launch.is_err() {
            let _ = tx.send(WorkerEvent::Done(
                self.log.conversation.clone(),
                None,
                Some("无法启动 AI 工作线程".into()),
            ));
            ctx.request_repaint();
        }
    }
    fn signal_stop(&mut self, status: &str) {
        if let Some(cancel) = self.cancel.take() {
            let _ = cancel.send(());
        }
        self.stopping = true;
        self.status = status.into();
        for req in self.pending.drain(..).chain(self.ready.drain(..)) {
            req.finish(Err("当前生成已取消".into()));
        }
    }
    pub(in crate::chat) fn cancel_run(&mut self) {
        self.steering = false;
        self.return_queued_to_draft();
        self.signal_stop("正在停止…");
        self.save_log();
    }
}
