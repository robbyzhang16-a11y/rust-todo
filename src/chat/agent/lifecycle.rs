//! GUI-side conversation lifecycle, tool trace bookkeeping, and interruption.
use super::bridge::{ToolRequest, WorkerEvent};
use super::worker::safe_error;
use crate::chat::{
    abbrev,
    history::{append_marker, now_seconds, ChatLine, TaskCard, ToolTrace},
    ChatPanel,
};
use serde_json::Value;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};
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
        ""
    }
    pub fn queued_message_count(&self) -> usize {
        self.log.queued.len()
    }
    pub fn has_pending_approval(&self) -> bool {
        self.pending.iter().any(|r| !r.reply.is_closed())
    }
    fn flush_text(&mut self, complete: Option<String>) {
        let text = match complete {
            Some(t) if !t.is_empty() => {
                self.streaming.clear();
                t
            }
            _ => std::mem::take(&mut self.streaming),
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
    }
    pub(in crate::chat) fn interrupt_for_update(&mut self) {
        if !self.busy()
            && self.streaming.is_empty()
            && self.pending.is_empty()
            && self.ready.is_empty()
        {
            return;
        }
        self.cancel_run();
        let mut completed = false;
        for _ in 0..4096 {
            let event = match self.rx.as_ref().map(|r| r.try_recv()) {
                Some(Ok(e)) => e,
                _ => break,
            };
            if let WorkerEvent::Done(error) = event {
                completed = error.is_none();
                self.finish_worker(error);
                break;
            }
            self.apply_event(event, true);
        }
        self.flush_text(None);
        self.mark_running_tools_interrupted();
        self.return_queued_to_draft();
        if !completed {
            append_marker(&mut self.log, UPDATE_INTERRUPTED);
            self.last_activity = now_seconds();
        }
        self.log.in_flight = false;
        self.rx = None;
        self.cancel = None;
        self.steer_tx = None;
        self.run_ctx = None;
        self.stopping = false;
        self.status.clear();
    }
    fn mark_running_tools_interrupted(&mut self) {
        for line in self.log.lines.iter_mut().rev() {
            if let Some(trace) = line.trace.as_mut() {
                if trace.state == "running" {
                    trace.state = "cancelled".into();
                    line.text = format!("{} · 已中断", tool_name(&trace.name));
                }
            }
        }
    }
    fn finish_worker(&mut self, error: Option<String>) {
        self.run_diagnostics.finish(error.as_deref());
        self.run_full_access = None;
        self.flush_text(None);
        self.mark_running_tools_interrupted();
        self.log.in_flight = false;
        self.rx = None;
        self.cancel = None;
        self.steer_tx = None;
        self.stopping = false;
        for req in self.pending.drain(..).chain(self.ready.drain(..)) {
            req.finish(Err("Codex 已结束本轮".into()));
        }
        self.status.clear();
        self.message = error.map(safe_error).unwrap_or_default();
        self.return_queued_to_draft();
    }
    pub fn take_ready(&mut self) -> Vec<ToolRequest> {
        let mut ready = std::mem::take(&mut self.ready);
        for run in self.background_runs.values_mut() {
            ready.append(&mut run.ready);
        }
        ready.retain(|r| !r.reply.is_closed());
        ready
    }
    fn apply_event(&mut self, event: WorkerEvent, updating: bool) -> bool {
        match event {
            WorkerEvent::RunDiagnostic(event) => {
                self.run_diagnostics.apply(event);
                false
            }
            WorkerEvent::ModelCatalog(models) => {
                if self.displayed_id_override.is_none() {
                    self.native_models = models;
                }
                false
            }
            WorkerEvent::ToolOutput { call_id, output } => {
                if let Some(trace) = self
                    .log
                    .lines
                    .iter_mut()
                    .rev()
                    .filter_map(|l| l.trace.as_mut())
                    .find(|t| t.call_id == call_id && t.state == "running")
                {
                    trace.result = abbrev(&output, 16000);
                    self.checkpoint_dirty = true;
                }
                false
            }
            WorkerEvent::Metrics(update) => {
                self.metrics
                    .apply(update, self.log.native_thread.as_deref());
                false
            }
            WorkerEvent::ThreadReady { id, model, ack } => {
                self.log.native_thread = Some(id);
                self.metrics.begin_turn(self.log.native_thread.as_deref());
                self.log.fork_before = None;
                self.log.model = model;
                let saved = self.save_log();
                let _ = ack.send(saved && !updating && !self.stopping);
                true
            }
            WorkerEvent::TurnStarted(id) => {
                if let Some(i) = self.log.lines.iter().rposition(|l| l.role == "user") {
                    self.log.turn_ids.insert(i, id);
                }
                self.status = "Codex 正在运行…".into();
                true
            }
            WorkerEvent::Steered => {
                if !self.log.queued.is_empty() {
                    let d = self.log.queued.remove(0);
                    self.log.lines.push(ChatLine {
                        role: "user".into(),
                        text: d.input,
                        references: d.references,
                        trace: None,
                    });
                    self.last_activity = now_seconds();
                }
                true
            }
            WorkerEvent::Text(t) => {
                self.streaming.push_str(&t);
                self.checkpoint_dirty = true;
                if !self.stopping {
                    self.status = "正在生成…".into();
                }
                false
            }
            WorkerEvent::TextComplete(text) => {
                self.flush_text(Some(text));
                true
            }
            WorkerEvent::ToolStarted {
                call_id,
                name,
                args,
            } => {
                self.record_tool_start(call_id, name, args);
                true
            }
            WorkerEvent::ToolFinished {
                call_id,
                name,
                result,
                failed,
            } => {
                self.record_tool_finish(call_id, name, result, failed);
                true
            }
            WorkerEvent::Request(req) => {
                if updating || self.stopping {
                    req.finish(Err("用户取消".into()));
                } else if !self.save_log() {
                    req.finish(Err("无法保存会话检查点，操作已取消".into()));
                } else if req
                    .op
                    .requires_approval(self.run_full_access.unwrap_or(self.settings.full_access))
                {
                    self.pending.push_back(req);
                    self.status = "等待确认操作".into();
                    self.visible = true;
                } else {
                    self.ready.push(req);
                }
                true
            }
            WorkerEvent::Done(error) => {
                if let Some(e) = error.as_ref().filter(|e| e.as_str() != "已停止") {
                    self.run_diagnostics.finish(Some(e));
                    crate::diagnostics::record_error(
                        &self.dir,
                        "Codex 执行",
                        &self.run_diagnostics.report(),
                        &[],
                    );
                }
                let failed = error.is_some();
                self.finish_worker(error);
                if failed {
                    append_marker(&mut self.log, WORKER_INTERRUPTED);
                }
                self.run_ctx = None;
                self.save_log();
                true
            }
        }
    }
    pub fn poll(&mut self) {
        self.poll_startup();
        let now = now_seconds();
        if now >= self.next_cleanup_at {
            if !self.any_busy() && self.log_save_failed {
                self.save_log();
            }
            self.cleanup_history(now);
        }
        self.poll_active_events();
        self.poll_background();
    }
    pub(in crate::chat) fn poll_active_events(&mut self) {
        self.pending.retain(|r| !r.reply.is_closed());
        self.ready.retain(|r| !r.reply.is_closed());
        let mut checkpoint = false;
        for _ in 0..256 {
            let event = match self.rx.as_ref().map(|r| r.try_recv()) {
                Some(Ok(e)) => e,
                Some(Err(mpsc::TryRecvError::Disconnected)) => {
                    WorkerEvent::Done(Some("Codex 工作线程连接意外结束".into()))
                }
                _ => break,
            };
            checkpoint |= self.apply_event(event, false);
            if !self.busy() {
                break;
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
            let detail = format!(
                "工具 {} 返回失败：{}",
                tool_name(&name),
                crate::chat::run_diagnostics::categorized_error(&cause)
            );
            crate::diagnostics::record_error(&self.dir, "AI 工具调用", &detail, &[]);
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
        if !result.is_empty() {
            trace.result = abbrev(&result, 16000);
        }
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
