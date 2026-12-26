//! Conversation records, backwards-compatible JSON, retention and drafts.
use super::{
    abbrev,
    storage::{atomic_json, remove_if_present},
    ChatPanel,
};
use egui_commonmark::CommonMarkCache;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
};
pub(super) fn now_seconds() -> i64 {
    chrono::Utc::now().timestamp()
}
// Untagged keeps references in v1.3.0 chat history compatible: older note objects
// retain id/title/start_line/end_line/text, while project objects carry a path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum ChatReference {
    Note(crate::notes::NoteExcerpt),
    Project(crate::project::ProjectExcerpt),
}
impl ChatReference {
    fn title(&self) -> &str {
        match self {
            Self::Note(v) => &v.title,
            Self::Project(v) => &v.title,
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct ChatLine {
    pub(super) role: String,
    pub(super) text: String,
    #[serde(default)]
    pub(super) references: Vec<ChatReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) trace: Option<ToolTrace>,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub(super) struct ToolTrace {
    pub(super) call_id: String,
    pub(super) name: String,
    pub(super) subject: String,
    pub(super) args: String,
    pub(super) result: String,
    pub(super) state: String,
    #[serde(default)]
    pub(super) task: Option<TaskCard>,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub(super) struct TaskCard {
    pub(super) id: u64,
    pub(super) title: String,
    pub(super) status: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct ChatLog {
    // Retain legacy AgentAI data as opaque archival JSON. Never send it to Codex.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub(super) conversation: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) native_thread: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(super) turn_ids: std::collections::BTreeMap<usize, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) fork_before: Option<String>,
    pub(super) lines: Vec<ChatLine>,
    #[serde(default)]
    pub(super) endpoint: String,
    #[serde(default)]
    pub(super) model: String,
    /// Durable in-flight marker; stored checkpoints are never resumed automatically.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(super) in_flight: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) queued: Vec<SessionDraft>,
}
impl ChatLog {
    pub(super) fn has_native_or_legacy(&self) -> bool {
        self.native_thread.is_some() || !self.conversation.is_null()
    }
    pub(super) fn is_legacy(&self) -> bool {
        self.native_thread.is_none() && !self.conversation.is_null()
    }
}
fn is_false(v: &bool) -> bool {
    !*v
}
pub(super) const CRASH_INTERRUPTED: &str =
    "【上次运行意外中断。已保留可恢复的进度；外部操作可能已经完成，请先核实。】";
pub(super) fn append_marker(log: &mut ChatLog, text: &str) {
    log.lines.push(ChatLine {
        role: "assistant".into(),
        text: text.into(),
        references: vec![],
        trace: None,
    });
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct ChatSession {
    pub(super) id: u64,
    pub(super) last_activity: i64,
    pub(super) log: ChatLog,
}
#[derive(Serialize, Deserialize)]
pub(super) struct ChatHistory {
    pub(super) version: u32,
    pub(super) active_id: u64,
    pub(super) next_id: u64,
    pub(super) sessions: Vec<ChatSession>,
    #[serde(default)]
    pub(super) drafts: HashMap<u64, SessionDraft>,
}
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SessionDraft {
    pub(super) input: String,
    pub(super) references: Vec<ChatReference>,
}
impl SessionDraft {
    pub(super) fn has_content(&self) -> bool {
        !self.input.is_empty() || !self.references.is_empty()
    }
}
pub(super) fn merge_queued_drafts(current: &mut SessionDraft, queue: Vec<SessionDraft>) {
    if queue.is_empty() {
        return;
    }
    let original = std::mem::take(current);
    for draft in queue.into_iter().chain(std::iter::once(original)) {
        if !draft.input.is_empty() {
            if !current.input.is_empty() {
                current.input.push_str("\n\n");
            }
            current.input.push_str(&draft.input);
        }
        for reference in draft.references {
            if !current.references.contains(&reference) {
                current.references.push(reference);
            }
        }
    }
}
const CORRUPT_CHAT_RECOVERY_FILE: &str = "ai-chat-draft-recovery.json";
pub(super) fn session_title(log: &ChatLog) -> String {
    if let Some(line) = log.lines.iter().find(|l| l.role == "user") {
        let text = line.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            return abbrev(&text, 28);
        }
        if let Some(r) = line.references.first() {
            return abbrev(r.title(), 28);
        }
    }
    "新对话".into()
}
pub(super) fn session_date(last_activity: i64) -> String {
    chrono::DateTime::from_timestamp(last_activity, 0)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}
pub(super) fn load_history(
    path: &Path,
) -> Result<
    (
        ChatSession,
        Vec<ChatSession>,
        u64,
        HashMap<u64, SessionDraft>,
    ),
    String,
> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok((
                ChatSession {
                    id: 1,
                    last_activity: now_seconds(),
                    log: ChatLog::default(),
                },
                vec![],
                2,
                HashMap::new(),
            ))
        }
        Err(e) => return Err(e.to_string()),
    };
    let value: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if value.get("version").is_some() || value.get("sessions").is_some() {
        let history: ChatHistory = serde_json::from_value(value).map_err(|e| e.to_string())?;
        if history.version != 1 {
            return Err("不支持的会话文件版本".into());
        }
        let ids: HashSet<_> = history.sessions.iter().map(|s| s.id).collect();
        if ids.len() != history.sessions.len()
            || ids.contains(&0)
            || history.next_id <= ids.iter().copied().max().unwrap_or(0)
            || history.drafts.keys().any(|id| !ids.contains(id))
        {
            return Err("会话文件内的 ID 无效".into());
        }
        let mut sessions = history.sessions;
        let i = sessions
            .iter()
            .position(|s| s.id == history.active_id)
            .ok_or("当前会话不存在")?;
        let active = sessions.remove(i);
        Ok((active, sessions, history.next_id, history.drafts))
    } else {
        // Older versions kept one ChatLog without timestamps. The file modification
        // time is the only available approximation; never erase it during migration.
        let log: ChatLog = serde_json::from_value(value).map_err(|e| e.to_string())?;
        let modified = fs::metadata(path)
            .ok()
            .and_then(|m| m.modified().ok())
            .map(|t| chrono::DateTime::<chrono::Utc>::from(t).timestamp())
            .unwrap_or_else(now_seconds);
        Ok((
            ChatSession {
                id: 1,
                last_activity: modified,
                log,
            },
            vec![],
            2,
            HashMap::new(),
        ))
    }
}

/// Fully loaded local editor/session state, including recoverable unsent
/// input from an unreadable history file. Does not modify the source data.
pub(super) struct LoadedHistory {
    pub(super) active: ChatSession,
    pub(super) sessions: Vec<ChatSession>,
    pub(super) next_id: u64,
    pub(super) drafts: HashMap<u64, SessionDraft>,
    pub(super) current: SessionDraft,
    pub(super) log_error: bool,
    pub(super) persisted_drafts: bool,
    pub(super) corrupt_draft_recovery_failed: bool,
    pub(super) recovered_run: bool,
}
pub(super) fn load_sessions(dir: &Path) -> LoadedHistory {
    let (mut active, sessions, next_id, mut drafts, log_error) =
        match load_history(&dir.join("ai-chat.json")) {
            Ok((active, sessions, next_id, drafts)) => (active, sessions, next_id, drafts, false),
            Err(_) => (
                ChatSession {
                    id: 1,
                    last_activity: now_seconds(),
                    log: ChatLog::default(),
                },
                vec![],
                2,
                HashMap::new(),
                true,
            ),
        };
    let mut current = drafts.remove(&active.id).unwrap_or_default();
    let recovered_run = active.log.in_flight || !active.log.queued.is_empty();
    if active.log.in_flight {
        active.log.in_flight = false;
        for line in active
            .log
            .lines
            .iter_mut()
            .rev()
            .take_while(|l| l.role != "user")
        {
            if let Some(t) = line.trace.as_mut().filter(|t| t.state == "running") {
                t.state = "cancelled".into();
                line.text = format!("{} · 已中断", crate::chat::agent::tool_name(&t.name));
            }
        }
        append_marker(&mut active.log, CRASH_INTERRUPTED);
    }
    merge_queued_drafts(&mut current, std::mem::take(&mut active.log.queued));

    let persisted_drafts = current.has_content() || drafts.values().any(SessionDraft::has_content);
    let mut corrupt_draft_recovery_failed = false;
    // A pre-existing unreadable history is never replaced. Recover the
    // otherwise-unsavable active composer from a separate local file.
    let corrupt_recovery = dir.join(CORRUPT_CHAT_RECOVERY_FILE);
    match fs::read(&corrupt_recovery) {
        Ok(bytes) => match serde_json::from_slice::<SessionDraft>(&bytes) {
            Ok(draft) if !draft.has_content() => {}
            Ok(draft) if !current.has_content() => {
                current = draft;
            }
            Ok(draft) => {
                // History may have been repaired since the last recovery.
                // Keep its current draft and recovered text/refs, without
                // overwriting either. The recovery file is removed only
                // after the combined history has actually been saved.
                if !draft.input.is_empty() && !current.input.ends_with(&draft.input) {
                    if !current.input.is_empty() {
                        current.input.push_str("\n\n");
                    }
                    current.input.push_str(&draft.input);
                }
                for reference in draft.references {
                    if !current.references.contains(&reference) {
                        current.references.push(reference);
                    }
                }
            }
            Err(_) => {
                corrupt_draft_recovery_failed = true;
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {
            corrupt_draft_recovery_failed = true;
        }
    }
    let persisted_drafts = persisted_drafts || current.has_content();
    LoadedHistory {
        active,
        sessions,
        next_id,
        drafts,
        current,
        log_error,
        persisted_drafts,
        corrupt_draft_recovery_failed,
        recovered_run,
    }
}

impl ChatPanel {
    pub(super) fn has_composer_drafts(&self) -> bool {
        !self.recall.persisted_input(&self.input).is_empty()
            || !self.references.is_empty()
            || !self.log.queued.is_empty()
            || self.drafts.values().any(SessionDraft::has_content)
    }
    pub(super) fn persist_chat_for_restart(&mut self) -> bool {
        // No speculative history writes while the background loader owns
        // the original snapshot. Clean startup/restart can simply leave
        // the original bytes untouched; typed drafts remain in memory until
        // the background merge has completed and can be saved safely.
        if !self.poll_startup() {
            if self.startup_is_pristine() {
                return true;
            }
            self.message = super::startup::LOADING_SAVE.into();
            return false;
        }
        if self.startup_is_pristine() {
            return true;
        }
        if !self.log_error {
            return self.save_log();
        }
        // The existing on-disk history could not be decoded. Keep it intact;
        // writing an incomplete replacement would destroy the user's history.
        if self.corrupt_draft_recovery_failed {
            return !self.has_composer_drafts();
        }
        let draft = SessionDraft {
            input: self.recall.persisted_input(&self.input),
            references: self.references.clone(),
        };
        let path = self.dir.join(CORRUPT_CHAT_RECOVERY_FILE);
        let result = if draft.has_content() {
            atomic_json(&path, &draft)
        } else {
            remove_if_present(&path)
        };
        match result {
            Ok(()) => true,
            Err(e) => {
                self.message = format!("AI 草稿保存失败：{e}");
                false
            }
        }
    }
    pub(super) fn save_log(&mut self) -> bool {
        if self.log_error || self.history_loading() {
            return false;
        }
        // Use borrowed sessions to avoid cloning every past conversation on each save.
        #[derive(Serialize)]
        struct SessionRef<'a> {
            id: u64,
            last_activity: i64,
            log: &'a ChatLog,
        }
        #[derive(Serialize)]
        struct HistoryRef<'a> {
            version: u32,
            active_id: u64,
            next_id: u64,
            sessions: Vec<SessionRef<'a>>,
            drafts: std::collections::BTreeMap<u64, &'a SessionDraft>,
        }
        let checkpoint = self.log.in_flight.then(|| self.active_checkpoint());
        let sessions = self
            .sessions
            .iter()
            .map(|s| SessionRef {
                id: s.id,
                last_activity: s.last_activity,
                log: &s.log,
            })
            .chain(std::iter::once(SessionRef {
                id: self.active_id,
                last_activity: self.last_activity,
                log: checkpoint.as_ref().unwrap_or(&self.log),
            }))
            .collect();
        let current = SessionDraft {
            input: self.recall.persisted_input(&self.input),
            references: self.references.clone(),
        };
        let mut drafts = self
            .drafts
            .iter()
            .filter(|(_, d)| d.has_content())
            .map(|(id, d)| (*id, d))
            .collect::<std::collections::BTreeMap<_, _>>();
        if current.has_content() {
            drafts.insert(self.active_id, &current);
        }
        let persisted_drafts = !drafts.is_empty();
        let history = HistoryRef {
            version: 1,
            active_id: self.active_id,
            next_id: self.next_id,
            sessions,
            drafts,
        };
        match atomic_json(&self.dir.join("ai-chat.json"), &history) {
            Ok(()) => {
                self.untouched_startup = false;
                self.log_save_failed = false;
                self.persisted_drafts = persisted_drafts;
                self.checkpoint_dirty = false;
                self.checkpoint_draft = current;
                if self.message.starts_with("会话保存失败：") {
                    self.message.clear();
                }
                if !self.corrupt_draft_recovery_failed {
                    // Only remove separate recovery after the combined data
                    // has been durably committed to the regular history.
                    if let Err(e) = remove_if_present(&self.dir.join(CORRUPT_CHAT_RECOVERY_FILE)) {
                        self.message = format!("AI 草稿恢复记录清理失败：{e}");
                    }
                }
                true
            }
            Err(e) => {
                self.log_save_failed = true;
                crate::diagnostics::record_error(&self.dir, "AI 会话保存", &e, &[]);
                self.message = format!("会话保存失败：{e}");
                false
            }
        }
    }
    pub(super) fn cleanup_history(&mut self, now: i64) {
        self.next_cleanup_at = now.saturating_add(60);
        // Do not mutate any history during a worker run; keep the current session even
        // if its inactivity exceeds the limit. Unsaved drafts also remain accessible.
        if self.busy() || self.log_error || self.settings_load_failed || self.history_loading() {
            return;
        }
        let cutoff = now.saturating_sub(i64::from(self.settings.history_days) * 86400);
        let before = self.sessions.len();
        self.sessions.retain(|s| {
            s.last_activity >= cutoff
                || self
                    .drafts
                    .get(&s.id)
                    .is_some_and(SessionDraft::has_content)
        });
        if self.sessions.len() != before {
            self.save_log();
        }
    }
    pub(super) fn switch_to(&mut self, id: u64) {
        if self.history_loading() || self.busy() || self.log_error || id == self.active_id {
            return;
        }
        let Some(i) = self.sessions.iter().position(|s| s.id == id) else {
            return;
        };
        let chosen = self.sessions.remove(i);
        self.activate(chosen);
    }
    pub(super) fn new_session(&mut self) {
        if self.history_loading() {
            self.focus_input = true;
            return;
        }
        if self.busy() || self.log_error {
            return;
        }
        // An entirely empty conversation is already new; avoid meaningless history.
        if self.log.lines.is_empty()
            && !self.log.has_native_or_legacy()
            && self.input.is_empty()
            && self.references.is_empty()
        {
            self.focus_input = true;
            return;
        }
        let Some(next) = self.next_id.checked_add(1) else {
            self.message = "会话 ID 已耗尽".into();
            return;
        };
        let new = ChatSession {
            id: self.next_id,
            last_activity: now_seconds(),
            log: ChatLog::default(),
        };
        self.next_id = next;
        self.activate(new);
    }
    pub(super) fn activate(&mut self, chosen: ChatSession) {
        self.startup_send = None;
        self.untouched_startup = false;
        self.recall.restore(&mut self.input);
        self.editing = None;
        let old = ChatSession {
            id: self.active_id,
            last_activity: self.last_activity,
            log: std::mem::take(&mut self.log),
        };
        let draft = SessionDraft {
            input: std::mem::take(&mut self.input),
            references: std::mem::take(&mut self.references),
        };
        if !old.log.lines.is_empty()
            || old.log.has_native_or_legacy()
            || !draft.input.is_empty()
            || !draft.references.is_empty()
        {
            self.sessions.push(old);
        }
        if !draft.input.is_empty() || !draft.references.is_empty() {
            self.drafts.insert(self.active_id, draft);
        }
        self.active_id = chosen.id;
        self.last_activity = chosen.last_activity;
        self.log = chosen.log;
        if let Some(draft) = self.drafts.remove(&chosen.id) {
            self.input = draft.input;
            self.references = draft.references;
        }
        self.expanded_tools.clear();
        self.md_cache = CommonMarkCache::default();
        self.open_task = None;
        self.message.clear();
        self.streaming.clear();
        self.status.clear();
        self.focus_input = true;
        self.input_ime = false;
        self.cleanup_history(now_seconds());
        self.save_log();
    }
}
