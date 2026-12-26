//! Native app-server telemetry. These are display observations, never inputs
//! into Codex's agent loop or heuristics for deciding which skills to invoke.
//!
//! The v2 schema exposes thread metadata (model/reasoningEffort), native
//! thread/tokenUsage/updated with total/last/window, thread/settings/updated,
//! and model/rerouted. There is no native "skill activated" notification.
//! UserInput::skill means an explicit input attachment. CommandAction::read
//! of SKILL.md is only a best-effort record of a completed file-reading
//! command. Neither constitutes proof that the model executed a skill.
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct TokenBreakdown {
    pub(super) total: Option<u64>,
    input: Option<u64>,
    cached_input: Option<u64>,
    output: Option<u64>,
    reasoning_output: Option<u64>,
    cache_write_input: Option<u64>,
}

impl TokenBreakdown {
    fn read(v: &Value) -> Self {
        Self {
            total: v["totalTokens"].as_u64(),
            input: v["inputTokens"].as_u64(),
            cached_input: v["cachedInputTokens"].as_u64(),
            output: v["outputTokens"].as_u64(),
            reasoning_output: v["reasoningOutputTokens"].as_u64(),
            cache_write_input: v["cacheWriteInputTokens"].as_u64(),
        }
    }

    fn details(&self, label: &str) -> String {
        let n = |v: Option<u64>| v.map(exact_tokens).unwrap_or_else(|| "未报告".into());
        let mut text = format!(
            "{label}：{}\n输入：{}\n缓存输入：{}\n输出：{}\n其中推理输出：{}",
            n(self.total),
            n(self.input),
            n(self.cached_input),
            n(self.output),
            n(self.reasoning_output),
        );
        if let Some(cache_write) = self.cache_write_input {
            text.push_str(&format!("\n缓存写入输入：{}", exact_tokens(cache_write)));
        }
        text
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct NativeMetrics {
    thread_id: Option<String>,
    pub(super) model: Option<String>,
    effort: Option<String>,
    total: TokenBreakdown,
    last: TokenBreakdown,
    context_window: Option<u64>,
    skill_context: Vec<String>,
    skill_reads: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MetricUpdate {
    thread_id: String,
    payload: MetricPayload,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum MetricPayload {
    Metadata {
        model: Option<String>,
        effort: Option<String>,
    },
    Rerouted {
        model: String,
    },
    Usage {
        total: TokenBreakdown,
        last: TokenBreakdown,
        context_window: Option<u64>,
    },
    Compaction,
    SkillContext(Vec<String>),
    SkillRead(Vec<String>),
}

fn clean_label(v: &Value) -> Option<String> {
    let text: String = v
        .as_str()?
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn skill_inputs(v: &Value) -> Vec<String> {
    if v["type"] != "userMessage" {
        return Vec::new();
    }
    v["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|value| value["type"] == "skill")
        .filter_map(|value| clean_label(&value["name"]))
        .take(16)
        .collect()
}

fn completed_skill_reads(v: &Value) -> Vec<String> {
    if v["type"] != "commandExecution"
        || v["status"] != "completed"
        || v["exitCode"].as_i64().is_some_and(|code| code != 0)
    {
        return Vec::new();
    }
    v["commandActions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|value| value["type"] == "read")
        .filter_map(|value| {
            // Path semantics must be independent of the host so Windows
            // paths are recognized on Linux CI too. Never read the file.
            let path = value["path"].as_str()?;
            let mut parts = path.rsplit(['/', '\\']);
            if !parts.next()?.eq_ignore_ascii_case("SKILL.md") {
                return None;
            }
            // Show only the directory's friendly name, not the absolute
            // machine path. A file named SKILL.md alone is also evidence.
            let parent = parts
                .next()
                .filter(|s| !s.is_empty() && *s != "." && *s != "..")
                .unwrap_or("SKILL.md");
            clean_label(&Value::String(parent.to_owned()))
        })
        .take(16)
        .collect()
}

impl MetricUpdate {
    /// Called only after the matching native thread response was accepted.
    pub(super) fn from_thread_response(result: &Value) -> Option<Self> {
        let thread_id = result["thread"]["id"].as_str()?.to_owned();
        let model =
            clean_label(&result["model"]).or_else(|| clean_label(&result["thread"]["model"]));
        let effort = if result.get("reasoningEffort").is_some() {
            clean_label(&result["reasoningEffort"])
        } else {
            clean_label(&result["thread"]["reasoningEffort"])
        };
        Some(Self {
            thread_id,
            payload: MetricPayload::Metadata { model, effort },
        })
    }

    /// The protocol must filter events to the active thread and active turn
    /// before this parser. It deliberately ignores skills/changed: this
    /// signals an on-disk catalogue invalidation, not skill activation.
    pub(super) fn from_notification(method: &str, p: &Value) -> Option<Self> {
        let thread_id = p["threadId"].as_str()?.to_owned();
        let payload = match method {
            "thread/tokenUsage/updated" if p["tokenUsage"].is_object() => {
                let usage = &p["tokenUsage"];
                MetricPayload::Usage {
                    total: TokenBreakdown::read(&usage["total"]),
                    last: TokenBreakdown::read(&usage["last"]),
                    context_window: usage["modelContextWindow"].as_u64().filter(|n| *n > 0),
                }
            }
            "thread/settings/updated" if p["threadSettings"].is_object() => {
                let settings = &p["threadSettings"];
                MetricPayload::Metadata {
                    model: clean_label(&settings["model"]),
                    effort: clean_label(&settings["effort"]),
                }
            }
            "model/rerouted" => MetricPayload::Rerouted {
                model: clean_label(&p["toModel"])?,
            },
            "thread/compacted" => MetricPayload::Compaction,
            "item/started" if p["item"]["type"] == "contextCompaction" => MetricPayload::Compaction,
            "item/started" | "item/completed" if p["item"]["type"] == "userMessage" => {
                let names = skill_inputs(&p["item"]);
                if names.is_empty() {
                    return None;
                }
                MetricPayload::SkillContext(names)
            }
            "item/completed" => {
                let names = completed_skill_reads(&p["item"]);
                if names.is_empty() {
                    return None;
                }
                MetricPayload::SkillRead(names)
            }
            _ => return None,
        };
        Some(Self { thread_id, payload })
    }
}

impl NativeMetrics {
    /// Clear per-turn observations on ThreadReady; same-thread usage counts
    /// remain the last server-reported values, including while waiting for
    /// the first response of the next turn.
    pub(super) fn begin_turn(&mut self, active_thread: Option<&str>) {
        if !self.matches(active_thread) {
            *self = Self {
                thread_id: active_thread.map(str::to_owned),
                ..Self::default()
            };
            return;
        }
        self.skill_context.clear();
        self.skill_reads.clear();
    }

    pub(super) fn apply(&mut self, update: MetricUpdate, active_thread: Option<&str>) -> bool {
        // A persistent server may deliver an old thread's events. Besides
        // protocol-level checks, enforce an independent UI-thread guard.
        if active_thread != Some(update.thread_id.as_str()) {
            return false;
        }
        if !self.matches(active_thread) {
            self.begin_turn(active_thread);
        }
        match update.payload {
            MetricPayload::Metadata { model, effort } => {
                if model != self.model {
                    self.invalidate_context();
                }
                self.model = model;
                self.effort = effort;
            }
            MetricPayload::Rerouted { model } => {
                self.model = Some(model);
                self.effort = None;
                self.invalidate_context();
            }
            MetricPayload::Usage {
                total,
                last,
                context_window,
            } => {
                self.total = total;
                self.last = last;
                self.context_window = context_window;
            }
            MetricPayload::Compaction => self.invalidate_context(),
            MetricPayload::SkillContext(names) => add_names(&mut self.skill_context, names),
            MetricPayload::SkillRead(names) => add_names(&mut self.skill_reads, names),
        }
        true
    }

    pub(super) fn matches(&self, active_thread: Option<&str>) -> bool {
        active_thread.is_some() && self.thread_id.as_deref() == active_thread
    }

    fn invalidate_context(&mut self) {
        self.last = TokenBreakdown::default();
        self.context_window = None;
    }

    /// This is occupancy of the whole reported window, not a billing count
    /// or Codex TUI's normalized "remaining user-controllable %" estimate.
    /// Never estimate from the thread's accumulated token total.
    fn context_fraction(&self) -> Option<(u64, u64)> {
        Some((self.last.total?, self.context_window?))
    }

    pub(super) fn effort_label(&self) -> String {
        let label = match self.effort.as_deref() {
            Some("none") => "关闭",
            Some("minimal") => "极低",
            Some("low") => "低",
            Some("medium") => "中",
            Some("high") => "高",
            Some("xhigh") => "极高",
            Some("ultra") => "Ultra",
            Some(other) => other,
            None => "—",
        };
        format!("推理 {label}")
    }

    pub(super) fn effort_tooltip(&self) -> String {
        match &self.effort {
            Some(effort) => format!("Codex 报告的推理级别：{effort}。这是配置值，不代表实际消耗。"),
            None => "Codex 尚未报告推理级别。".into(),
        }
    }

    pub(super) fn token_label(&self) -> String {
        format!(
            "Token {}",
            self.total
                .total
                .map(compact_tokens)
                .unwrap_or_else(|| "—".into())
        )
    }

    pub(super) fn token_tooltip(&self) -> String {
        format!(
            "{}\n\n{}\n\n原生会话累计用量；缓存计数为输入的一部分，不重复相加，也不推算费用。",
            self.total.details("累计总数"),
            self.last.details("最近一次总数"),
        )
    }

    pub(super) fn context_label(&self) -> String {
        let label = match self.context_fraction() {
            Some((used, cap)) if used > cap => ">100%".into(),
            Some((used, cap)) if used > 0 && used.saturating_mul(100) < cap => "<1%".into(),
            Some((used, cap)) => format!("{:.0}%", 100.0 * used as f64 / cap as f64),
            _ => "—".into(),
        };
        format!("上下文 {label}")
    }

    pub(super) fn context_tooltip(&self) -> String {
        match self.context_fraction() {
            Some((used, cap)) => format!(
                "最近一次原生上下文估计：{} / {} Token。按 Codex 的最近报告总数除以模型上下文窗口计算（包含固定提示等），不是累计用量，也不等同于 Codex CLI 扣除固定部分的剩余比例。",
                exact_tokens(used), exact_tokens(cap)
            ),
            None => "Codex 尚未报告最近上下文用量与有效窗口，或正在压缩/切换模型。".into(),
        }
    }

    pub(super) fn skill_label(&self) -> String {
        match (self.skill_context.len(), self.skill_reads.len()) {
            (0, 0) => "Skill 未报告".into(),
            (context, 0) => format!("Skill 引用 {context}"),
            (0, read) => format!("Skill 读取 {read}"),
            (context, read) => format!("Skill 引用 {context} / 读取 {read}"),
        }
    }

    pub(super) fn skill_tooltip(&self) -> String {
        let mut text = "Codex 原生协议没有提供 Skill 实际激活信号，未报告不代表没有使用。以下仅显示本轮可观察的引用或读取记录。".to_owned();
        if !self.skill_context.is_empty() {
            text.push_str(&format!(
                "\n\n原生输入中的 Skill 引用：{}",
                self.skill_context.join("、")
            ));
        }
        if !self.skill_reads.is_empty() {
            text.push_str(&format!(
                "\n\n已完成命令的 SKILL.md 读取操作（Codex 解析）：{}。并不证明 Skill 已激活或执行。",
                self.skill_reads.join("、")
            ));
        }
        text
    }
}

fn add_names(current: &mut Vec<String>, incoming: Vec<String>) {
    const MAX_NAMES: usize = 16;
    for name in incoming {
        if current.len() < MAX_NAMES && !current.contains(&name) {
            current.push(name);
        }
    }
}

fn exact_tokens(value: u64) -> String {
    let digits = value.to_string();
    let mut result = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index != 0 && (digits.len() - index) % 3 == 0 {
            result.push(',');
        }
        result.push(digit);
    }
    result
}

fn compact_tokens(value: u64) -> String {
    match value {
        0..=999 => value.to_string(),
        1000..=999_999 => format!("{:.1}k", value as f64 / 1000.0),
        1_000_000..=999_999_999 => format!("{:.1}M", value as f64 / 1_000_000.0),
        _ => format!("{:.1}B", value as f64 / 1_000_000_000.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base() -> NativeMetrics {
        let mut m = NativeMetrics::default();
        assert!(m.apply(
            MetricUpdate::from_thread_response(&json!({
                "thread":{"id":"thread-a"},
                "model":"codex-model",
                "reasoningEffort":"high"
            }))
            .unwrap(),
            Some("thread-a")
        ));
        m
    }

    fn observe(m: &mut NativeMetrics, method: &str, p: Value) {
        assert!(m.apply(
            MetricUpdate::from_notification(method, &p).unwrap(),
            Some("thread-a")
        ));
    }

    #[test]
    fn native_metrics_reports_cumulative_tokens_and_latest_context_separately() {
        let mut m = base();
        assert_eq!(m.model.as_deref(), Some("codex-model"));
        assert_eq!(m.effort_label(), "推理 高");
        observe(
            &mut m,
            "thread/tokenUsage/updated",
            json!({"threadId":"thread-a","turnId":"turn-1","tokenUsage":{
                "total":{"totalTokens":60123,"inputTokens":55000,"cachedInputTokens":35000,"outputTokens":5123,"reasoningOutputTokens":2000},
                "last":{"totalTokens":30000,"inputTokens":28000,"outputTokens":2000},
                "modelContextWindow":100000
            }}),
        );
        assert_eq!(m.token_label(), "Token 60.1k");
        assert_eq!(m.context_label(), "上下文 30%");
        assert!(m.token_tooltip().contains("35,000"));
        assert!(m.context_tooltip().contains("30,000 / 100,000"));
        observe(
            &mut m,
            "thread/tokenUsage/updated",
            json!({"threadId":"thread-a","tokenUsage":{"total":{"totalTokens":120123},"last":{"totalTokens":500},"modelContextWindow":100000}}),
        );
        // A later report replaces counts (may reflect compaction), not sums.
        assert_eq!(m.token_label(), "Token 120.1k");
        assert_eq!(m.context_label(), "上下文 <1%");
    }

    #[test]
    fn missing_values_are_unknown_not_fake_zero_and_wrong_thread_is_ignored() {
        let mut m = base();
        observe(
            &mut m,
            "thread/tokenUsage/updated",
            json!({"threadId":"thread-a","tokenUsage":{"total":{"totalTokens":-1},"last":{"totalTokens":0},"modelContextWindow":null}}),
        );
        assert_eq!(m.token_label(), "Token —");
        assert_eq!(m.context_label(), "上下文 —");
        assert!(!m.apply(
            MetricUpdate::from_notification(
                "thread/tokenUsage/updated",
                &json!({"threadId":"thread-b","tokenUsage":{"last":{"totalTokens":42},"modelContextWindow":100}}),
            ).unwrap(),
            Some("thread-a")
        ));
        assert!(!m.matches(Some("thread-b")));
        assert!(!m.matches(None));
        m.begin_turn(Some("thread-b"));
        assert!(m.matches(Some("thread-b")));
        assert_eq!(m.model, None);
        assert_eq!(m.effort_label(), "推理 —");
    }

    #[test]
    fn metadata_updates_model_reroute_and_compaction_invalidate_only_context() {
        let mut m = base();
        observe(
            &mut m,
            "thread/tokenUsage/updated",
            json!({"threadId":"thread-a","tokenUsage":{"total":{"totalTokens":1200},"last":{"totalTokens":1201},"modelContextWindow":1000}}),
        );
        assert_eq!(m.context_label(), "上下文 >100%");
        observe(
            &mut m,
            "item/started",
            json!({"threadId":"thread-a","turnId":"turn-1","item":{"type":"contextCompaction","id":"c1"}}),
        );
        assert_eq!(m.context_label(), "上下文 —");
        assert_eq!(m.token_label(), "Token 1.2k");
        observe(
            &mut m,
            "thread/settings/updated",
            json!({"threadId":"thread-a","threadSettings":{"model":"new-model","effort":"medium"}}),
        );
        assert_eq!(m.model.as_deref(), Some("new-model"));
        assert_eq!(m.effort_label(), "推理 中");
        observe(
            &mut m,
            "model/rerouted",
            json!({"threadId":"thread-a","turnId":"turn-1","toModel":"fallback"}),
        );
        assert_eq!(m.model.as_deref(), Some("fallback"));
        assert_eq!(m.effort_label(), "推理 —");
    }

    #[test]
    fn skill_evidence_is_native_and_deduped_and_never_guessed_from_text() {
        let mut m = base();
        assert_eq!(m.skill_label(), "Skill 未报告");
        assert!(
            MetricUpdate::from_notification("skills/changed", &json!({"threadId":"thread-a"}))
                .is_none()
        );
        let plain = json!({"threadId":"thread-a","item":{"type":"userMessage","content":[{"type":"text","text":"Use $coding-principles"}]}});
        assert!(MetricUpdate::from_notification("item/completed", &plain).is_none());
        observe(
            &mut m,
            "item/completed",
            json!({"threadId":"thread-a","item":{"type":"userMessage","content":[{"type":"skill","name":"review","path":"/skill/review/SKILL.md"}]}}),
        );
        let read = json!({"threadId":"thread-a","item":{"type":"commandExecution","status":"completed","exitCode":0,"commandActions":[{"type":"read","path":"C:\\Users\\me\\.codex\\skills\\review\\SKILL.md","name":"SKILL.md","command":"Get-Content"}]}});
        observe(&mut m, "item/completed", read.clone());
        observe(&mut m, "item/completed", read.clone());
        assert_eq!(m.skill_label(), "Skill 引用 1 / 读取 1");
        let tooltip = m.skill_tooltip();
        assert!(tooltip.contains("review"));
        assert!(!tooltip.contains("Users"));
        assert!(tooltip.contains("不证明 Skill 已激活或执行"));
        let mut failure = read;
        failure["item"]["exitCode"] = 1.into();
        assert!(MetricUpdate::from_notification("item/completed", &failure).is_none());
        m.begin_turn(Some("thread-a"));
        assert_eq!(m.skill_label(), "Skill 未报告");
    }
}
