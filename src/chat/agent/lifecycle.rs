//! GUI-side conversation lifecycle, tool trace bookkeeping, and interruption.
use super::bridge::{Bridge, ToolRequest, WorkerEvent};
use super::worker::{build_user_prompt, run_agent};
use crate::chat::{
    abbrev,
    history::{now_seconds, ChatLine, TaskCard, ToolTrace},
    ChatPanel,
};
use agentai::{Conversation, Message};
use eframe::egui::Context;
use serde_json::Value;
use std::sync::{mpsc, Arc};
use tokio::sync::oneshot;
pub(in crate::chat) const UPDATE_INTERRUPTED: &str =
    "【自动更新：本次 AI 回复已中断。外部操作可能已完成，继续前请核实。】";
fn tool_subject(args: &str) -> String {
    let Ok(v) = serde_json::from_str::<Value>(args) else {
        return String::new();
    };
    if let Some(server) = v.get("server").and_then(Value::as_str) {
        return match v.get("tool").and_then(Value::as_str) {
            Some(tool) => format!("{server} / {tool}"),
            None => server.to_owned(),
        };
    }
    v.get("title")
        .or_else(|| v.get("query"))
        .or_else(|| v.get("name"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            v.get("id")
                .and_then(Value::as_u64)
                .map(|id| format!("#{id}"))
        })
        .unwrap_or_default()
}
pub(in crate::chat) fn tool_name(name: &str) -> &str {
    match name {
        "list_tasks" => "查询任务",
        "read_task" => "读取任务",
        "create_task" => "新建任务",
        "update_task" => "修改任务",
        "list_notes" => "查询笔记",
        "read_note" => "读取笔记",
        "write_note" => "写入笔记",
        "list_projects" => "查询项目",
        "read_project" => "读取项目",
        "write_project" => "写入项目",
        "list_mcp_tools" => "查询 MCP 工具",
        "call_mcp_tool" => "调用 MCP 工具",
        "list_skills" => "查询技能",
        "load_skill" => "读取技能",
        _ => name,
    }
}
impl ChatPanel {
    pub fn busy(&self) -> bool {
        self.rx.is_some()
    }
    pub fn has_pending_approval(&self) -> bool {
        !self.pending.is_empty()
    }
    pub(in crate::chat) fn send(&mut self, ctx: &Context) {
        self.recall.reset();
        self.editing = None;
        if self.busy() || (self.input.trim().is_empty() && self.references.is_empty()) {
            return;
        }
        if self.log_error {
            self.message = "会话文件无法读取，请备份或移走 ai-chat.json 后重启。".into();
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
        if !self.save_log() {
            let line = self.log.lines.pop().expect("new user message");
            self.input = line.text;
            self.references = line.references;
            self.log.endpoint = prior_endpoint;
            self.log.model = prior_model;
            self.last_activity = prior_activity;
            self.log_save_failed = prior_failed;
            return;
        }
        self.start_worker(ctx, prompt);
    }
    pub(in crate::chat) fn start_worker(&mut self, ctx: &Context, prompt: String) {
        let (tx, rx) = mpsc::channel();
        let (stop, stop_rx) = oneshot::channel();
        let bridge = Bridge {
            tx,
            ctx: ctx.clone(),
            extensions: Arc::new(tokio::sync::Mutex::new(
                crate::extensions::ExtensionRuntime::load(&self.dir, self.settings.full_access),
            )),
        };
        let settings = self.settings.clone();
        let history = self.log.conversation.clone();
        self.rx = Some(rx);
        self.cancel = Some(stop);
        self.run_progress = None;
        self.stopping = false;
        self.streaming.clear();
        self.status = "正在连接模型…".into();
        self.message.clear();
        std::thread::spawn(move || {
            match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(rt) => rt.block_on(async {
                    let extensions = bridge.extensions.clone();
                    run_agent(settings, history, prompt, bridge, stop_rx).await;
                    extensions.lock().await.shutdown().await;
                }),
                Err(e) => bridge.emit(WorkerEvent::Done(
                    history,
                    None,
                    Some(format!("启动 AI 失败：{e}")),
                )),
            }
        });
    }
    pub(in crate::chat) fn cancel_run(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            let _ = cancel.send(());
        }
        self.stopping = true;
        self.status = "正在停止…".into();
        for req in self.pending.drain(..).chain(self.ready.drain(..)) {
            req.finish(Err("用户取消".into()));
        }
    }
    /// Stop active requests immediately and snapshot only the progress received.
    pub(in crate::chat) fn interrupt_for_update(&mut self) {
        if self.busy()
            || self.run_progress.is_some()
            || !self.streaming.is_empty()
            || !self.pending.is_empty()
            || !self.ready.is_empty()
        {
            let before = self.log.conversation.messages.len();
            self.cancel_run();
            let mut completed = false;
            let mut done = false;
            // The worker has already been asked to stop. Process what is
            // available, never block on the network or unbounded producer.
            for _ in 0..4096 {
                let event = match self.rx.as_ref().map(|rx| rx.try_recv()) {
                    Some(Ok(event)) => event,
                    _ => break,
                };
                match event {
                    WorkerEvent::Progress(progress) => self.run_progress = Some(progress),
                    WorkerEvent::Text(text) => self.streaming.push_str(&text),
                    WorkerEvent::ToolStarted {
                        call_id,
                        name,
                        args,
                    } => self.record_tool_start(call_id, name, args),
                    WorkerEvent::ToolFinished {
                        call_id,
                        name,
                        result,
                        failed,
                    } => self.record_tool_finish(call_id, name, result, failed),
                    WorkerEvent::Request(req) => req.finish(Err("自动更新取消本次操作".into())),
                    WorkerEvent::Done(conversation, answer, error) => {
                        completed = error.is_none();
                        done = true;
                        self.finish_worker(conversation, answer, error);
                        break;
                    }
                }
            }
            // No worker owns the saved files. Drop the old receive channel so
            // pending/future tool requests can no longer reach the GUI.
            self.rx = None;
            self.cancel = None;
            for req in self.pending.drain(..).chain(self.ready.drain(..)) {
                req.finish(Err("自动更新取消本次操作".into()));
            }
            if !completed {
                if !done {
                    let mut visible = std::mem::take(&mut self.streaming);
                    if let Some(progress) = self.run_progress.take() {
                        let recovered = progress
                            .new_messages()
                            .into_iter()
                            .filter(|m| m.role == agentai::Role::Assistant)
                            .filter_map(|m| m.text())
                            .collect::<Vec<_>>()
                            .join("");
                        if recovered.len() > visible.len() && recovered.starts_with(&visible) {
                            visible = recovered;
                        }
                        self.log.conversation.append_interrupted(&progress);
                    }
                    if !visible.is_empty() {
                        self.log.lines.push(ChatLine {
                            role: "assistant".into(),
                            text: visible,
                            references: vec![],
                            trace: None,
                        });
                    }
                    self.mark_running_tools_interrupted();
                }
                // The initial network connection may be cancelled before a
                // RunProgress exists. Recover the user prompt and visible text
                // as text-only messages rather than fabricating tool calls.
                if self.log.conversation.messages.len() == before {
                    if let Some(line) = self.log.lines.iter().rev().find(|l| l.role == "user") {
                        self.log
                            .conversation
                            .messages
                            .push(Message::user(build_user_prompt(
                                &line.text,
                                &line.references,
                            )));
                    }
                    if self.log.lines.last().is_some_and(|l| l.role == "assistant") {
                        self.log.conversation.messages.push(Message::assistant(
                            self.log.lines.last().unwrap().text.clone(),
                        ));
                    }
                }
                self.log.lines.push(ChatLine {
                    role: "assistant".into(),
                    text: UPDATE_INTERRUPTED.into(),
                    references: vec![],
                    trace: None,
                });
                self.log
                    .conversation
                    .messages
                    .push(Message::assistant(UPDATE_INTERRUPTED));
                self.last_activity = now_seconds();
            }
            self.run_progress = None;
            self.stopping = false;
            self.status.clear();
            self.streaming.clear();
        }
    }
    fn mark_running_tools_interrupted(&mut self) {
        for line in self
            .log
            .lines
            .iter_mut()
            .rev()
            .take_while(|line| line.role != "user")
        {
            if let Some(trace) = line.trace.as_mut() {
                if trace.state == "running" {
                    trace.state = "cancelled".into();
                    line.text = format!("{} · 已中断", tool_name(&trace.name));
                }
            }
        }
    }
    fn finish_worker(
        &mut self,
        mut conversation: Conversation,
        answer: Option<String>,
        error: Option<String>,
    ) {
        let text = if self.streaming.is_empty() {
            answer.unwrap_or_default()
        } else {
            std::mem::take(&mut self.streaming)
        };
        if !text.is_empty() {
            self.log.lines.push(ChatLine {
                role: "assistant".into(),
                text,
                references: vec![],
                trace: None,
            });
            self.last_activity = now_seconds();
        }
        self.mark_running_tools_interrupted();
        // A failure or cancellation before streaming establishes progress
        // may otherwise leave a visible user turn absent from the transcript.
        if conversation.messages.len() == self.log.conversation.messages.len() {
            if let Some(line) = self.log.lines.iter().rev().find(|l| l.role == "user") {
                conversation.messages.push(Message::user(build_user_prompt(
                    &line.text,
                    &line.references,
                )));
            }
        }
        self.log.conversation = conversation;
        self.rx = None;
        self.cancel = None;
        self.run_progress = None;
        self.stopping = false;
        self.pending.clear();
        self.ready.clear();
        self.status.clear();
        self.message = error.unwrap_or_default();
    }
    pub fn take_ready(&mut self) -> Vec<ToolRequest> {
        std::mem::take(&mut self.ready)
    }
    pub fn poll(&mut self) {
        let now = now_seconds();
        if now >= self.next_cleanup_at {
            if !self.busy() && self.log_save_failed {
                self.save_log();
            }
            self.cleanup_history(now);
        }
        loop {
            let event = match self.rx.as_ref().map(|rx| rx.try_recv()) {
                Some(Ok(e)) => e,
                Some(Err(mpsc::TryRecvError::Empty)) | None => break,
                Some(Err(mpsc::TryRecvError::Disconnected)) => {
                    self.rx = None;
                    self.cancel = None;
                    self.message = "AI 连接已结束".into();
                    break;
                }
            };
            match event {
                WorkerEvent::Progress(progress) => self.run_progress = Some(progress),
                WorkerEvent::Text(t) => {
                    self.streaming.push_str(&t);
                    self.status = "正在生成…".into();
                }
                WorkerEvent::ToolStarted {
                    call_id,
                    name,
                    args,
                } => self.record_tool_start(call_id, name, args),
                WorkerEvent::ToolFinished {
                    call_id,
                    name,
                    result,
                    failed,
                } => self.record_tool_finish(call_id, name, result, failed),
                WorkerEvent::Request(req) => {
                    if self.stopping {
                        req.finish(Err("用户取消".into()));
                    } else if req.op.requires_approval(self.settings.full_access) {
                        self.pending.push_back(req);
                        self.status = "等待确认操作".into();
                        self.visible = true;
                    } else {
                        self.ready.push(req);
                    }
                }
                WorkerEvent::Done(conversation, answer, error) => {
                    self.finish_worker(conversation, answer, error);
                    self.save_log();
                    break;
                }
            }
        }
    }
    pub fn take_open_task(&mut self) -> Option<u64> {
        self.open_task.take()
    }
    pub(in crate::chat) fn record_tool_start(
        &mut self,
        call_id: String,
        name: String,
        args: String,
    ) {
        let subject = tool_subject(&args);
        self.status = format!("{} · 执行中", tool_name(&name));
        let trace = ToolTrace {
            call_id,
            name,
            subject,
            args: abbrev(&args, 8000),
            result: String::new(),
            state: "running".into(),
            task: None,
        };
        self.log.lines.push(ChatLine {
            role: "tool".into(),
            text: self.status.clone(),
            references: vec![],
            trace: Some(trace),
        });
    }
    pub(in crate::chat) fn record_tool_finish(
        &mut self,
        call_id: String,
        name: String,
        result: String,
        failed: bool,
    ) {
        let ending = if failed { "未完成" } else { "已完成" };
        self.status = format!("{} · {ending}", tool_name(&name));
        let parsed: Option<Value> = serde_json::from_str(&result).ok();
        let pos = self.log.lines.iter().rposition(|l| {
            l.trace
                .as_ref()
                .is_some_and(|t| t.call_id == call_id && t.state == "running")
        });
        let idx = if let Some(i) = pos {
            i
        } else {
            self.log.lines.push(ChatLine {
                role: "tool".into(),
                text: self.status.clone(),
                references: vec![],
                trace: Some(ToolTrace {
                    call_id,
                    name: name.clone(),
                    subject: String::new(),
                    args: String::new(),
                    result: String::new(),
                    state: "running".into(),
                    task: None,
                }),
            });
            self.log.lines.len() - 1
        };
        let line = &mut self.log.lines[idx];
        line.text = self.status.clone();
        let trace = line.trace.as_mut().unwrap();
        trace.result = abbrev(&result, 10000);
        trace.state = if failed {
            "failed".into()
        } else {
            "completed".into()
        };
        if let Some(value) = parsed {
            if let Some(title) = value.get("title").and_then(Value::as_str) {
                trace.subject = title.to_owned();
            }
            if !failed
                && name == "create_task"
                && value.get("saved").and_then(Value::as_bool) == Some(true)
            {
                if let (Some(id), Some(title)) = (value["id"].as_u64(), value["title"].as_str()) {
                    trace.task = Some(TaskCard {
                        id,
                        title: title.to_owned(),
                        status: value["status"].as_str().unwrap_or("待办").to_owned(),
                    });
                }
            }
        }
    }
}
