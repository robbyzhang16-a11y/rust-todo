//! Local, per-turn timing from native Codex app-server events.
//!
//! An observed first-text delay includes queueing, orchestration, reasoning and
//! tools. The protocol does not expose model-server inference duration here.
//! MCP durations prefer native durationMs; otherwise observe each item independently (overlap is possible).
//! Never retain prompts, arguments, result bodies, or raw exception strings.
use eframe::egui::{self, RichText};
use serde_json::Value;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const MAX_CALLS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cause {
    Stopped,
    TimedOut,
    Authentication,
    RateLimit,
    Connection,
    InvalidInput,
    Scope,
    Budget,
    Context,
    Rejected,
    ToolFailed,
    Provider,
    Unknown,
}
impl Cause {
    fn label(self) -> &'static str {
        match self {
            Self::Stopped => "已中断",
            Self::TimedOut => "超时",
            Self::Authentication => "认证失败",
            Self::RateLimit => "服务限流",
            Self::Connection => "连接或通信失败",
            Self::InvalidInput => "参数校验失败",
            Self::Scope => "查询范围超出限制",
            Self::Budget => "使用额度或预算限制",
            Self::Context => "上下文超出限制",
            Self::Rejected => "权限拒绝",
            Self::ToolFailed => "MCP 返回失败",
            Self::Provider => "模型服务错误",
            Self::Unknown => "原因未报告或无法判断",
        }
    }
    // Only return a fixed category, not a snippet. Messages can embed arbitrary
    // arguments, identifiers, credentials, HTTP response bodies and file paths.
    fn classify(text: &str) -> Self {
        let text = text.to_ascii_lowercase();
        let has = |patterns: &[&str]| patterns.iter().any(|p| text.contains(p));
        if has(&["已停止", "interrupted", "cancelled", "canceled", "aborted"]) {
            Self::Stopped
        } else if has(&["budgetexceeded", "usagelimitexceeded", "spendlimitexceeded"]) {
            Self::Budget
        } else if has(&["contextwindowexceeded", "context window exceeded"]) {
            Self::Context
        } else if has(&[
            "rate_limit",
            "ratelimit",
            "rate limit",
            "too many requests",
            "限流",
            "http 429",
        ]) {
            Self::RateLimit
        } else if has(&[
            "invalid token",
            "unauthorized",
            "authentication",
            "invalid api key",
            "invalidapikey",
            "http 401",
            "认证失败",
            "token expired",
        ]) {
            Self::Authentication
        } else if has(&["timeout", "timed out", "超时"]) {
            Self::TimedOut
        } else if has(&["scope exceeds", "range exceeds", "查询范围"]) {
            Self::Scope
        } else if has(&[
            "input validation",
            "invalid argument",
            "invalidparams",
            "badrequest",
            "too short",
            "参数校验",
        ]) {
            Self::InvalidInput
        } else if has(&[
            "permission denied",
            "forbidden",
            "http 403",
            "权限拒绝",
            "declined",
        ]) {
            Self::Rejected
        } else if has(&[
            "connection",
            "connecting",
            "transport",
            "communication",
            "error sending request",
            "web stream",
            "stream disconnected",
            "streamdisconnected",
            "连接",
            "通信",
            "broken pipe",
            "eof",
        ]) {
            Self::Connection
        } else if has(&[
            "provider",
            "model service",
            "servererror",
            "internalservererror",
            "model overloaded",
            "serveroverloaded",
            "modelnotfound",
            "internal server error",
            "model request",
            "llm request",
            "模型服务",
        ]) {
            Self::Provider
        } else {
            Self::Unknown
        }
    }
}

pub(in crate::chat) fn categorized_error(text: &str) -> &'static str {
    Cause::classify(text).label()
}

fn safe_name(v: &Value) -> String {
    // Server and tool names are labels, not payload. Permit identifier syntax
    // only and bound it. Known credential patterns are redacted too.
    let Some(s) = v.as_str() else {
        return "未报告".into();
    };
    if s.is_empty()
        || s.chars().count() > 80
        || !s
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
    {
        return "未报告".into();
    }
    crate::diagnostics::redact(s, &[])
}

fn error_cause(error: &Value) -> Cause {
    if let Some(info) = error["codexErrorInfo"].as_str() {
        let cause = Cause::classify(info);
        if cause != Cause::Unknown {
            return cause;
        }
    }
    if let Some(info) = error["codexErrorInfo"].as_object() {
        for kind in info.keys() {
            let cause = Cause::classify(kind);
            if cause != Cause::Unknown {
                return cause;
            }
        }
    }
    error
        .as_str()
        .or_else(|| error["message"].as_str())
        .map(Cause::classify)
        .unwrap_or(Cause::Unknown)
}

#[derive(Clone, Debug)]
enum Observation {
    Submitted,
    Text,
    McpStarted {
        id: String,
        label: String,
    },
    McpEnded {
        id: String,
        label: String,
        failure: Option<Cause>,
        native_duration: Option<Duration>,
    },
    Retry(Cause),
    Finished(Option<Cause>),
}

#[derive(Clone, Debug)]
pub(in crate::chat) struct RunDiagnosticEvent {
    at: Instant,
    observation: Observation,
}
impl RunDiagnosticEvent {
    fn new(observation: Observation) -> Self {
        Self {
            at: Instant::now(),
            observation,
        }
    }
    pub(in crate::chat) fn submitted() -> Self {
        Self::new(Observation::Submitted)
    }
    pub(in crate::chat) fn finished(error: Option<&str>) -> Self {
        Self::new(Observation::Finished(error.map(Cause::classify)))
    }
    /// Only call on notifications already matched to this active native turn.
    pub(in crate::chat) fn from_notification(method: &str, p: &Value) -> Option<Self> {
        let item = &p["item"];
        let observation = match method {
            "item/agentMessage/delta" if p["delta"].as_str().is_some_and(|s| !s.is_empty()) => {
                Observation::Text
            }
            "item/completed"
                if item["type"] == "agentMessage"
                    && item["text"].as_str().is_some_and(|s| !s.is_empty()) =>
            {
                Observation::Text
            }
            "item/started" | "item/completed" if item["type"] == "mcpToolCall" => {
                let id = item["id"].as_str()?.to_owned();
                if id.is_empty() || id.len() > 512 {
                    return None;
                }
                let label = format!(
                    "{} / {}",
                    safe_name(&item["server"]),
                    safe_name(&item["tool"])
                );
                if method == "item/started" {
                    Observation::McpStarted { id, label }
                } else {
                    let failure = match item["status"].as_str() {
                        Some("interrupted") => Some(Cause::Stopped),
                        Some("declined") => Some(Cause::Rejected),
                        _ if !item["error"].is_null() => Some(error_cause(&item["error"])),
                        _ if item["result"]["isError"].as_bool() == Some(true)
                            || item["status"] == "failed" =>
                        {
                            Some(Cause::ToolFailed)
                        }
                        _ => None,
                    };
                    Observation::McpEnded {
                        id,
                        label,
                        failure,
                        native_duration: item["durationMs"].as_u64().map(Duration::from_millis),
                    }
                }
            }
            "error" if p["willRetry"].as_bool() == Some(true) => {
                Observation::Retry(error_cause(&p["error"]))
            }
            "error" => Observation::Finished(Some(error_cause(&p["error"]))),
            "turn/completed" => Observation::Finished(match p["turn"]["status"].as_str() {
                Some("completed") => None,
                Some("interrupted") => Some(Cause::Stopped),
                _ => Some(error_cause(&p["turn"]["error"])),
            }),
            _ => return None,
        };
        Some(Self::new(observation))
    }
}

#[derive(Clone, Debug)]
struct McpCall {
    label: String,
    start: Option<Instant>,
    duration: Option<Duration>,
    native_duration: bool,
    ended: bool,
    failure: Option<Cause>,
}

#[derive(Clone, Debug, Default)]
pub(in crate::chat) struct RunDiagnostics {
    submitted: Option<Instant>,
    first_text: Option<Duration>,
    ended: Option<Instant>,
    failure: Option<Cause>,
    calls: Vec<McpCall>,
    ids: HashMap<String, usize>,
    retries: u32,
    last_retry: Option<Cause>,
    omitted: bool,
}
impl RunDiagnostics {
    pub(in crate::chat) fn apply(&mut self, event: RunDiagnosticEvent) {
        let at = event.at;
        if matches!(event.observation, Observation::Submitted) {
            *self = Self {
                submitted: Some(at),
                ..Self::default()
            };
            return;
        }
        if self.ended.is_some() {
            return;
        }
        match event.observation {
            Observation::Submitted => unreachable!(),
            Observation::Text => {
                if self.first_text.is_none() {
                    self.first_text = self
                        .submitted
                        .and_then(|start| at.checked_duration_since(start));
                }
            }
            Observation::McpStarted { id, label } => {
                if self.ids.contains_key(&id) {
                    return;
                }
                if let Some(i) = self.insert(id, label) {
                    self.calls[i].start = Some(at);
                }
            }
            Observation::McpEnded {
                id,
                label,
                failure,
                native_duration,
            } => {
                let i = self
                    .ids
                    .get(&id)
                    .copied()
                    .or_else(|| self.insert(id, label));
                if let Some(i) = i {
                    let call = &mut self.calls[i];
                    if !call.ended {
                        call.duration = native_duration.or_else(|| {
                            call.start
                                .and_then(|start| at.checked_duration_since(start))
                        });
                        call.native_duration = native_duration.is_some();
                        call.ended = true;
                        call.failure = failure;
                    }
                }
            }
            Observation::Retry(cause) => {
                self.retries = self.retries.saturating_add(1);
                self.last_retry = Some(cause);
            }
            Observation::Finished(failure) => {
                self.ended = Some(at);
                self.failure = failure;
                for call in &mut self.calls {
                    if !call.ended {
                        // No terminal native event: do not pretend the call's
                        // exact elapsed duration or outcome is known.
                        call.ended = true;
                        call.failure = Some(Cause::Unknown);
                    }
                }
            }
        }
    }
    fn insert(&mut self, id: String, label: String) -> Option<usize> {
        if self.calls.len() >= MAX_CALLS {
            self.omitted = true;
            return None;
        }
        let i = self.calls.len();
        self.ids.insert(id, i);
        self.calls.push(McpCall {
            label,
            start: None,
            duration: None,
            native_duration: false,
            ended: false,
            failure: None,
        });
        Some(i)
    }
    pub(in crate::chat) fn finish(&mut self, error: Option<&str>) {
        self.apply(RunDiagnosticEvent::finished(error));
    }
    /// A compact, observed time display. No inferred model-server duration.
    pub(in crate::chat) fn compact_timing(&self) -> (String, String) {
        let elapsed = self.submitted.and_then(|s| {
            self.ended
                .unwrap_or_else(Instant::now)
                .checked_duration_since(s)
        });
        (
            format!(
                "首响 {}",
                self.first_text
                    .map(format_duration)
                    .unwrap_or_else(|| "—".into())
            ),
            format!(
                "{} {}",
                if self.ended.is_some() {
                    "总耗时"
                } else {
                    "耗时"
                },
                elapsed.map(format_duration).unwrap_or_else(|| "—".into())
            ),
        )
    }
    /// Only durations from this diagnostic turn, keyed by exact native call id.
    pub(in crate::chat) fn call_duration(&self, id: &str) -> Option<String> {
        let call = self.calls.get(*self.ids.get(id)?)?;
        let duration = if call.ended {
            call.duration?
        } else {
            Instant::now().checked_duration_since(call.start?)?
        };
        Some(format_duration(duration))
    }
    pub(in crate::chat) fn report(&self) -> String {
        self.report_at(Instant::now())
    }
    fn report_at(&self, now: Instant) -> String {
        let elapsed = self
            .submitted
            .and_then(|s| self.ended.unwrap_or(now).checked_duration_since(s));
        let status = if self.ended.is_none() {
            if self.submitted.is_some() {
                "执行中"
            } else {
                "暂无运行"
            }
        } else {
            self.failure.map(Cause::label).unwrap_or("已完成")
        };
        let first = self
            .first_text
            .map(format_duration)
            .unwrap_or_else(|| "未收到文本或未报告".into());
        let mut text = format!("本轮运行：{status}\n提交 → 当前/结束：{}\n提交 → 首次文本：{first}\n首文本耗时包含 Codex 调度、推理和工具时间，不等于模型服务器推理耗时。\n模型服务器耗时：未报告\n", elapsed.map(format_duration).unwrap_or_else(|| "未报告".into()));
        if self.retries > 0 {
            text.push_str(&format!(
                "Codex 重试通知：{} 次；最近原因：{}\n",
                self.retries,
                self.last_retry.map(Cause::label).unwrap_or("未知")
            ));
        }
        text.push_str(&format!(
            "MCP 调用：{}{} 次（调用可并行，不可直接合计为本轮耗时）\n",
            self.calls.len(),
            if self.omitted { "+" } else { "" }
        ));
        for call in &self.calls {
            let elapsed = if call.ended {
                call.duration
                    .map(format_duration)
                    .unwrap_or_else(|| "未报告".into())
            } else {
                call.start
                    .and_then(|s| now.checked_duration_since(s))
                    .map(format_duration)
                    .unwrap_or_else(|| "未报告".into())
            };
            let state = if !call.ended {
                "执行中"
            } else {
                call.failure.map(Cause::label).unwrap_or("已完成")
            };
            let timing_source = if call.native_duration {
                "Codex 原生"
            } else if call.duration.is_some() || !call.ended {
                "事件观察"
            } else {
                "不可测"
            };
            text.push_str(&format!(
                "{} · {} · {} · {}\n",
                call.label, elapsed, state, timing_source
            ));
        }
        if self.omitted {
            text.push_str("仅保留本轮前 256 个不同调用。\n");
        }
        text.push_str("仅本地诊断；不包含请求、参数、返回内容或原始错误。");
        text
    }
}
fn format_duration(d: Duration) -> String {
    if d.as_secs() == 0 {
        format!("{} ms", d.as_millis())
    } else {
        format!("{:.2} s", d.as_secs_f64())
    }
}

pub(in crate::chat) fn render(ui: &mut egui::Ui, diagnostics: &RunDiagnostics) {
    ui.menu_button(
        RichText::new("运行诊断")
            .size(11.)
            .color(crate::theme::MUTED),
        |ui| {
            let report = diagnostics.report();
            if ui.button("复制运行诊断").clicked() {
                ui.ctx().copy_text(report.clone());
                ui.close_menu();
            }
            egui::ScrollArea::vertical()
                .id_salt("chat-run-diagnostics")
                .max_height(360.)
                .show(ui, |ui| {
                    ui.set_max_width(390.);
                    ui.label(report);
                });
        },
    )
    .response
    .on_hover_text("查看首文本延迟、MCP 耗时和错误原因（仅本轮）");
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn observe(d: &mut RunDiagnostics, base: Instant, ms: u64, method: &str, p: Value) {
        let mut event = RunDiagnosticEvent::from_notification(method, &p).unwrap();
        event.at = base + Duration::from_millis(ms);
        d.apply(event);
    }
    fn start(d: &mut RunDiagnostics, base: Instant) {
        d.apply(RunDiagnosticEvent {
            at: base,
            observation: Observation::Submitted,
        });
    }
    fn mcp(id: &str, tool: &str, status: &str) -> Value {
        json!({"item":{"type":"mcpToolCall", "id": id, "server":"dbx","tool":tool,"status":status}})
    }
    #[test]
    fn first_text_and_concurrent_tool_durations_are_distinct_and_native_preferred() {
        let mut d = RunDiagnostics::default();
        let base = Instant::now();
        start(&mut d, base);
        observe(
            &mut d,
            base,
            100,
            "item/started",
            mcp("one", "list", "inProgress"),
        );
        observe(
            &mut d,
            base,
            200,
            "item/started",
            mcp("two", "query", "inProgress"),
        );
        observe(
            &mut d,
            base,
            300,
            "item/started",
            mcp("one", "list", "inProgress"),
        ); // duplicate
        let mut completed = mcp("two", "query", "completed");
        completed["item"]["durationMs"] = json!(12);
        observe(&mut d, base, 500, "item/completed", completed.clone());
        observe(
            &mut d,
            base,
            800,
            "item/completed",
            mcp("one", "list", "completed"),
        );
        observe(&mut d, base, 900, "item/completed", completed); // duplicate
        observe(
            &mut d,
            base,
            1000,
            "item/agentMessage/delta",
            json!({"delta":"private answer"}),
        );
        observe(
            &mut d,
            base,
            1200,
            "item/completed",
            json!({"item":{"type":"agentMessage","text":"private answer"}}),
        );
        observe(
            &mut d,
            base,
            1300,
            "turn/completed",
            json!({"turn":{"status":"completed"}}),
        );
        assert_eq!(d.calls.len(), 2);
        assert_eq!(d.calls[0].duration, Some(Duration::from_millis(700)));
        assert_eq!(d.calls[1].duration, Some(Duration::from_millis(12)));
        assert_eq!(d.call_duration("one").as_deref(), Some("700 ms"));
        assert_eq!(d.call_duration("two").as_deref(), Some("12 ms"));
        assert!(d.call_duration("unknown").is_none());
        assert_eq!(
            d.compact_timing(),
            ("首响 1.00 s".into(), "总耗时 1.30 s".into())
        );
        assert_eq!(
            RunDiagnostics::default().compact_timing(),
            ("首响 —".into(), "耗时 —".into())
        );
        let text = d.report_at(base + Duration::from_secs(2));
        assert!(text.contains("首次文本：1.00 s"));
        assert!(text.contains("dbx / list · 700 ms · 已完成 · 事件观察"));
        assert!(text.contains("dbx / query · 12 ms · 已完成 · Codex 原生"));
        assert!(text.contains("当前/结束：1.30 s"));
        assert!(text.contains("模型服务器耗时：未报告"));
        assert!(!text.contains("private answer"));
    }
    #[test]
    fn missing_start_missing_end_retry_and_error_are_safe_and_accurate() {
        let mut d = RunDiagnostics::default();
        let base = Instant::now();
        start(&mut d, base);
        let mut failed = mcp("no-start", "query", "failed");
        failed["item"]["error"] = json!({"message":"Invalid token: THIS_IS_SECRET"});
        failed["item"]["arguments"] = json!({"query":"SELECT PRIVATE_DATA"});
        failed["item"]["result"] = json!({"content":"secret result"});
        observe(&mut d, base, 50, "item/completed", failed);
        observe(
            &mut d,
            base,
            100,
            "item/started",
            mcp("missing-end", "list", "inProgress"),
        );
        observe(
            &mut d,
            base,
            200,
            "error",
            json!({"willRetry":true,"error":{"codexErrorInfo":"rateLimitExceeded","message":"another-secret"}}),
        );
        observe(
            &mut d,
            base,
            500,
            "turn/completed",
            json!({"turn":{"status":"failed","error":{"codexErrorInfo":{"responseStreamDisconnected":{"httpStatusCode":502}},"message":"http://private-host/secret"}}}),
        );
        d.finish(Some("later raw error"));
        let text = d.report_at(base + Duration::from_millis(600));
        assert!(text.contains("本轮运行：连接或通信失败"));
        assert!(text.contains("dbx / query · 未报告 · 认证失败"));
        assert!(text.contains("dbx / list · 未报告 · 原因未报告"));
        assert!(text.contains("最近原因：服务限流"));
        for secret in [
            "THIS_IS_SECRET",
            "PRIVATE_DATA",
            "secret result",
            "another-secret",
            "private-host",
            "later raw error",
        ] {
            assert!(!text.contains(secret));
        }
    }
    #[test]
    fn separate_turn_and_session_state_no_fabricated_measurements() {
        let base = Instant::now();
        let mut a = RunDiagnostics::default();
        let mut b = RunDiagnostics::default();
        start(&mut a, base);
        start(&mut b, base);
        observe(
            &mut a,
            base,
            100,
            "item/started",
            mcp("shared-id", "a", "inProgress"),
        );
        observe(
            &mut b,
            base,
            200,
            "item/started",
            mcp("shared-id", "b", "inProgress"),
        );
        observe(
            &mut a,
            base,
            300,
            "item/completed",
            mcp("shared-id", "a", "completed"),
        );
        assert_eq!(a.calls[0].duration, Some(Duration::from_millis(200)));
        assert!(!b.calls[0].ended);
        start(&mut a, base + Duration::from_secs(1));
        assert!(a.calls.is_empty());
        assert_eq!(b.calls.len(), 1);
        assert!(a.report().contains("模型服务器耗时：未报告"));
    }
    #[test]
    fn malformed_unmatched_and_excessive_diagnostics_are_bounded() {
        let base = Instant::now();
        let mut d = RunDiagnostics::default();
        start(&mut d, base);
        assert!(RunDiagnosticEvent::from_notification(
            "item/started",
            &json!({
                "item":{"type":"mcpToolCall","tool":"private result","arguments":{"secret":123}}
            })
        )
        .is_none());
        for i in 0..MAX_CALLS + 3 {
            let id = format!("call-{i}");
            observe(
                &mut d,
                base,
                1,
                "item/started",
                mcp(&id, "query", "inProgress"),
            );
        }
        assert!(d.omitted);
        assert_eq!(d.calls.len(), MAX_CALLS);
        assert_eq!(d.ids.len(), MAX_CALLS);
        assert!(d.report_at(base).contains("仅保留本轮前 256"));
    }

    #[test]
    fn diagnostics_button_is_rendered_and_report_is_copyable() {
        let ctx = egui::Context::default();
        let d = RunDiagnostics::default();
        crate::theme::configure(&ctx);
        let frame = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::Vec2::new(900., 700.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        render(ui, &d);
                    });
                },
            )
        };
        fn text_position(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.pos + t.galley.rect.size() * 0.5)
                }
                egui::Shape::Vec(v) => v.iter().find_map(|s| text_position(s, label)),
                _ => None,
            }
        }
        let locate = |out: &egui::FullOutput, label| {
            out.shapes
                .iter()
                .find_map(|s| text_position(&s.shape, label))
        };
        let click = |pos, pressed| {
            frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ])
        };
        frame(vec![]);
        let out = frame(vec![]);
        let pos = locate(&out, "运行诊断").expect("diagnostics menu");
        click(pos, true);
        click(pos, false);
        let out = frame(vec![]);
        let pos = locate(&out, "复制运行诊断").expect("copy report button");
        let mut copied = None;
        for pressed in [true, false] {
            copied = copied.or_else(|| {
                click(pos, pressed)
                    .platform_output
                    .commands
                    .into_iter()
                    .find_map(|c| match c {
                        egui::OutputCommand::CopyText(text) => Some(text),
                        _ => None,
                    })
            });
        }
        assert!(copied.expect("local clipboard report").contains("暂无运行"));
    }
}
