//! GUI-side conversation lifecycle, tool trace bookkeeping, and interruption.
use super::bridge::{ToolRequest, WorkerEvent};
use super::worker::{build_user_prompt, safe_error};
use crate::chat::{
    abbrev,
    history::{append_marker, now_seconds, ChatLine, ChatLog, TaskCard, ToolTrace},
    ChatPanel,
};
use agentai::{Conversation, Message};
use serde_json::Value;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};
const STEERING_INTERRUPTED: &str = "【收到新的用户消息，之前的生成已中断。已执行的操作不会撤销，继续前请核实当前状态，避免重复操作。】";
const WORKER_INTERRUPTED: &str = "【AI 本次回复异常中断。外部操作可能已完成，继续前请核实。】";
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
fn tool_failure_cause(result: &str) -> String {
    let parsed = serde_json::from_str::<Value>(result);
    let text = match parsed.as_ref() {
        Ok(Value::Object(fields)) => ["error", "exception", "message", "detail"]
            .into_iter()
            .find_map(|k| {
                let v = fields.get(k)?;
                v.as_str()
                    .or_else(|| v.get("message").and_then(Value::as_str))
            }),
        Ok(Value::String(text)) => Some(text.as_str()),
        Ok(_) => None,
        Err(_) => Some(result),
    };
    let Some(line) = text.and_then(|s| s.lines().find(|l| !l.trim().is_empty())) else {
        return "未提供结构化错误原因；完整结果见会话。".into();
    };
    // If a tool embeds a result document in its error, keep only the
    // diagnostic prefix rather than the document itself.
    let line = line.split(['{', '[']).next().unwrap_or("").trim();
    if line.is_empty() {
        return "错误内容为数据结构，未复制到诊断日志。".into();
    }
    // Do not truncate a credential before redaction: the logger redacts the
    // complete extracted first line and applies its own bounded byte limit.
    line.to_owned()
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
    pub(crate) fn diagnostic_dir(&self) -> &std::path::Path {
        &self.dir
    }
    pub(crate) fn diagnostic_key(&self) -> &str {
        &self.settings.api_key
    }
    pub fn queued_message_count(&self) -> usize {
        self.log.queued.len()
    }
    pub fn has_pending_approval(&self) -> bool {
        !self.pending.is_empty()
    }
    /// Snapshot only already-produced data, never execute recovered tools.
    pub(in crate::chat) fn active_checkpoint(&self) -> ChatLog {
        let mut log = self.log.clone();
        if let Some(progress) = &self.run_progress {
            log.conversation.append_interrupted(progress);
        }
        if log.conversation.messages.len() == self.log.conversation.messages.len() {
            if let Some(line) = log.lines.iter().rev().find(|l| l.role == "user") {
                log.conversation
                    .messages
                    .push(Message::user(build_user_prompt(
                        &line.text,
                        &line.references,
                    )));
            }
            if !self.streaming.is_empty() {
                log.conversation
                    .messages
                    .push(Message::assistant(self.streaming.clone()));
            }
        }
        let visible = self
            .run_progress
            .as_ref()
            .map(|p| {
                p.new_messages()
                    .iter()
                    .filter(|m| m.role == agentai::Role::Assistant)
                    .filter_map(|m| m.text())
                    .collect::<Vec<_>>()
                    .join("")
            })
            .unwrap_or_default();
        let text = if visible.len() > self.streaming.len() && visible.starts_with(&self.streaming) {
            visible
        } else {
            self.streaming.clone()
        };
        if !text.is_empty() {
            log.lines.push(ChatLine {
                role: "assistant".into(),
                text,
                references: vec![],
                trace: None,
            });
        }
        log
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
            self.log.in_flight = false;
            self.run_ctx = None;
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
        if error.is_some() && conversation.messages.len() == self.log.conversation.messages.len() {
            if let Some(progress) = &self.run_progress {
                conversation.append_interrupted(progress);
            }
        }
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
                if let Some(assistant) = self.log.lines.last().filter(|l| l.role == "assistant") {
                    conversation
                        .messages
                        .push(Message::assistant(assistant.text.clone()));
                }
            }
        }
        self.log.conversation = conversation;
        self.log.in_flight = false;
        self.rx = None;
        self.cancel = None;
        self.run_progress = None;
        self.stopping = false;
        self.pending.clear();
        self.ready.clear();
        self.status.clear();
        self.message = error
            .map(|e| safe_error(e, &self.settings.api_key))
            .unwrap_or_default();
    }
    pub fn take_ready(&mut self) -> Vec<ToolRequest> {
        std::mem::take(&mut self.ready)
    }
    pub fn poll(&mut self) {
        self.poll_startup();
        let now = now_seconds();
        if now >= self.next_cleanup_at {
            if !self.busy() && self.log_save_failed {
                self.save_log();
            }
            self.cleanup_history(now);
        }
        let mut checkpoint = false;
        for _ in 0..256 {
            let event = match self.rx.as_ref().map(|rx| rx.try_recv()) {
                Some(Ok(e)) => e,
                Some(Err(mpsc::TryRecvError::Empty)) | None => break,
                Some(Err(mpsc::TryRecvError::Disconnected)) => {
                    let history = self.log.conversation.clone();
                    self.handle_worker_end(history, None, Some("AI 工作线程连接意外结束".into()));
                    break;
                }
            };
            match event {
                WorkerEvent::Progress(progress) => {
                    self.run_progress = Some(progress);
                    checkpoint = true;
                }
                WorkerEvent::Text(t) => {
                    self.streaming.push_str(&t);
                    self.checkpoint_dirty = true;
                    if !self.stopping {
                        self.status = "正在生成…".into();
                    }
                }
                WorkerEvent::ToolStarted {
                    call_id,
                    name,
                    args,
                } => {
                    self.record_tool_start(call_id, name, args);
                    checkpoint = true;
                }
                WorkerEvent::ToolFinished {
                    call_id,
                    name,
                    result,
                    failed,
                } => {
                    self.record_tool_finish(call_id, name, result, failed);
                    checkpoint = true;
                }
                WorkerEvent::Request(req) => {
                    if self.stopping {
                        req.finish(Err("用户取消".into()));
                    } else if !self.save_log() {
                        req.finish(Err("无法保存工具执行前的会话检查点，操作已取消".into()));
                    } else if req.op.requires_approval(self.settings.full_access) {
                        self.pending.push_back(req);
                        self.status = "等待确认操作".into();
                        self.visible = true;
                    } else {
                        self.ready.push(req);
                    }
                }
                WorkerEvent::Done(conversation, answer, error) => {
                    self.handle_worker_end(conversation, answer, error);
                    break;
                }
            }
        }
        if self.busy() {
            let now = Instant::now();
            if checkpoint || now >= self.next_checkpoint {
                let draft_changed = self.checkpoint_draft.input
                    != self.recall.persisted_input(&self.input)
                    || self.checkpoint_draft.references != self.references;
                if checkpoint || self.checkpoint_dirty || draft_changed || self.log_save_failed {
                    self.save_log();
                }
                self.next_checkpoint = now + Duration::from_secs(1);
            }
            if let Some(ctx) = &self.run_ctx {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
    }
    fn handle_worker_end(
        &mut self,
        conversation: Conversation,
        answer: Option<String>,
        error: Option<String>,
    ) {
        let steering = self.steering && !self.log.queued.is_empty();
        let failed = error.is_some();
        if let Some(e) = error.as_ref().filter(|e| e.as_str() != "已停止") {
            crate::diagnostics::record_error(&self.dir, "AI 生成", e, &[&self.settings.api_key]);
        }
        self.finish_worker(conversation, answer, error);
        self.steering = false;
        if failed {
            append_marker(
                &mut self.log,
                if steering {
                    STEERING_INTERRUPTED
                } else {
                    WORKER_INTERRUPTED
                },
            );
        }
        if steering {
            // The latest explicit message is evaluated now, rather than
            // waiting until the original task completes.
            self.resume_steering();
        } else {
            self.return_queued_to_draft();
            self.run_ctx = None;
            self.save_log();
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
        if failed {
            // Only extract explicitly identified error/exception/message
            // fields or a bounded first line of an error string. Never copy
            // full result objects, rows or successful tool payloads.
            let cause = tool_failure_cause(&result);
            let detail = format!("工具 {} 返回失败：{}", tool_name(&name), cause);
            crate::diagnostics::record_error(
                &self.dir,
                "AI 工具调用",
                &detail,
                &[&self.settings.api_key],
            );
        }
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

#[cfg(test)]
#[path = "lifecycle_tests.rs"]
mod tests;
