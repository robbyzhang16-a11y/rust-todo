//! Conversation records, backwards-compatible JSON, retention and drafts.
use super::{
    abbrev,
    storage::{atomic_json, remove_if_present},
    ChatPanel,
};
use egui_commonmark::CommonMarkCache;
use serde::de::{IgnoredAny, Visitor};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::BufReader,
    path::{Path, PathBuf},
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
    // Old AgentAI protocol blobs remain only in the untouched v1 backup.
    // Read only their existence, never allocate or replay old model messages.
    #[serde(
        default,
        rename = "conversation",
        deserialize_with = "legacy_presence",
        skip_serializing
    )]
    pub(super) legacy_protocol: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(super) legacy: bool,
    #[serde(skip)]
    pub(super) archive: Option<ArchiveRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) native_thread: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(super) turn_ids: std::collections::BTreeMap<usize, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) fork_before: Option<String>,
    pub(super) lines: Vec<ChatLine>,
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
        self.native_thread.is_some()
            || self.legacy
            || self.legacy_protocol
            || self.archive.as_ref().is_some_and(|a| a.has_content)
    }
    pub(super) fn is_legacy(&self) -> bool {
        self.native_thread.is_none() && (self.legacy || self.legacy_protocol)
    }
}
// deserialize_option consumes null as None and skips any non-null value
// with IgnoredAny (including deeply structured old conversations).
fn legacy_presence<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    struct Presence;
    impl<'de> Visitor<'de> for Presence {
        type Value = bool;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("legacy conversation value")
        }
        fn visit_none<E: serde::de::Error>(self) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_unit<E: serde::de::Error>(self) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_some<D: serde::Deserializer<'de>>(self, d: D) -> Result<bool, D::Error> {
            IgnoredAny::deserialize(d)?;
            Ok(true)
        }
    }
    d.deserialize_option(Presence)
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
#[cfg(test)]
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
    if let Some(archive) = &log.archive {
        return archive.title.clone();
    }
    if let Some(line) = log.lines.iter().find(|l| l.role == "user") {
        let mut text = String::new();
        let mut n = 0;
        'words: for word in line.text.split_whitespace() {
            if n != 0 {
                text.push(' ');
                n += 1;
            }
            for c in word.chars() {
                text.push(c);
                n += 1;
                if n > 28 {
                    break 'words;
                }
            }
        }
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
pub(super) const INDEX_FILE: &str = "ai-chat-index.json";
const SESSION_DIR: &str = "ai-chat-sessions";

// Index entries contain only display metadata and a monotonically increasing
// generation. A filename is derived from validated numeric IDs, never accepted
// from JSON. The old index remains authoritative until the new one is durable.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct ArchiveRef {
    generation: u64,
    title: String,
    has_content: bool,
    interrupted: bool,
}
#[derive(Serialize, Deserialize)]
struct IndexEntry {
    id: u64,
    last_activity: i64,
    archive: ArchiveRef,
}
#[derive(Serialize, Deserialize)]
struct HistoryIndex {
    version: u32,
    generation: u64,
    active_id: u64,
    next_id: u64,
    sessions: Vec<IndexEntry>,
    #[serde(default)]
    drafts: HashMap<u64, SessionDraft>,
}
#[derive(Serialize)]
struct StoredSessionRef<'a> {
    id: u64,
    generation: u64,
    log: &'a ChatLog,
}
#[derive(Deserialize)]
struct StoredSession {
    id: u64,
    generation: u64,
    log: ChatLog,
}
fn archive_path(dir: &Path, id: u64, generation: u64) -> PathBuf {
    dir.join(SESSION_DIR)
        .join(format!("session-{id}-{generation}.json"))
}
fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let f = fs::File::open(path).map_err(|e| e.to_string())?;
    serde_json::from_reader(BufReader::new(f)).map_err(|e| e.to_string())
}
fn read_index(dir: &Path) -> Result<Option<HistoryIndex>, String> {
    let f = match fs::File::open(dir.join(INDEX_FILE)) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let index: HistoryIndex =
        serde_json::from_reader(BufReader::new(f)).map_err(|e| e.to_string())?;
    validate_index(&index)?;
    Ok(Some(index))
}
fn validate_ids(
    ids: impl IntoIterator<Item = u64>,
    len: usize,
    active: u64,
    next: u64,
    drafts: &HashMap<u64, SessionDraft>,
) -> Result<(), String> {
    let ids: HashSet<u64> = ids.into_iter().collect();
    if ids.len() != len
        || ids.contains(&0)
        || !ids.contains(&active)
        || next <= ids.iter().copied().max().unwrap_or(0)
        || drafts.keys().any(|id| !ids.contains(id))
    {
        return Err("会话文件内的 ID 无效".into());
    }
    Ok(())
}
fn validate_index(index: &HistoryIndex) -> Result<(), String> {
    if index.version != 2
        || index.generation == 0
        || index
            .sessions
            .iter()
            .any(|s| s.archive.generation == 0 || s.archive.generation > index.generation)
    {
        return Err("不支持或损坏的会话索引".into());
    }
    validate_ids(
        index.sessions.iter().map(|s| s.id),
        index.sessions.len(),
        index.active_id,
        index.next_id,
        &index.drafts,
    )
}
impl IndexEntry {
    fn into_session(self) -> ChatSession {
        ChatSession {
            id: self.id,
            last_activity: self.last_activity,
            log: ChatLog {
                archive: Some(self.archive),
                ..ChatLog::default()
            },
        }
    }
}
fn split_index(index: HistoryIndex) -> HistoryParts {
    // Validation already guarantees the active entry exists.
    let mut sessions: Vec<_> = index
        .sessions
        .into_iter()
        .map(IndexEntry::into_session)
        .collect();
    let i = sessions
        .iter()
        .position(|s| s.id == index.active_id)
        .expect("validated active");
    let active = sessions.remove(i);
    (active, sessions, index.next_id, index.drafts)
}
type HistoryParts = (
    ChatSession,
    Vec<ChatSession>,
    u64,
    HashMap<u64, SessionDraft>,
);

// Explicit struct instead of serde flatten / untagged Value: the old opaque
// conversation can be enormous, and flatten would allocate it in memory.
#[derive(Default, Deserialize)]
#[serde(default)]
struct LegacyHistoryFile {
    version: Option<u32>,
    active_id: Option<u64>,
    next_id: Option<u64>,
    sessions: Option<Vec<ChatSession>>,
    drafts: HashMap<u64, SessionDraft>,
    lines: Option<Vec<ChatLine>>,
    #[serde(rename = "conversation", deserialize_with = "legacy_presence")]
    legacy_protocol: bool,
    native_thread: Option<String>,
    turn_ids: std::collections::BTreeMap<usize, String>,
    fork_before: Option<String>,
    model: String,
    in_flight: bool,
    queued: Vec<SessionDraft>,
}
fn read_legacy(dir: &Path) -> Result<Option<HistoryParts>, String> {
    let path = dir.join("ai-chat.json");
    let f = match fs::File::open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let v: LegacyHistoryFile =
        serde_json::from_reader(BufReader::new(f)).map_err(|e| e.to_string())?;
    if v.version.is_some() || v.sessions.is_some() {
        let (Some(1), Some(active), Some(next), Some(mut sessions)) =
            (v.version, v.active_id, v.next_id, v.sessions)
        else {
            return Err("不支持的会话文件版本".into());
        };
        validate_ids(
            sessions.iter().map(|s| s.id),
            sessions.len(),
            active,
            next,
            &v.drafts,
        )?;
        // Preserve only the bool from old AgentAI protocol data.
        for session in &mut sessions {
            session.log.legacy |= session.log.legacy_protocol;
            session.log.legacy_protocol = false;
        }
        let i = sessions
            .iter()
            .position(|s| s.id == active)
            .expect("validated active");
        return Ok(Some((sessions.remove(i), sessions, next, v.drafts)));
    }
    let lines = v.lines.ok_or("旧会话文件缺少消息记录")?;
    let last_activity = fs::metadata(&path)
        .ok()
        .and_then(|m| m.modified().ok())
        .map(|t| chrono::DateTime::<chrono::Utc>::from(t).timestamp())
        .unwrap_or_else(now_seconds);
    let log = ChatLog {
        legacy: v.legacy_protocol || (v.native_thread.is_none() && !lines.is_empty()),
        native_thread: v.native_thread,
        turn_ids: v.turn_ids,
        fork_before: v.fork_before,
        model: v.model,
        in_flight: v.in_flight,
        queued: v.queued,
        lines,
        ..ChatLog::default()
    };
    Ok(Some((
        ChatSession {
            id: 1,
            last_activity,
            log,
        },
        vec![],
        2,
        HashMap::new(),
    )))
}
fn empty_parts() -> HistoryParts {
    (
        ChatSession {
            id: 1,
            last_activity: now_seconds(),
            log: ChatLog::default(),
        },
        vec![],
        2,
        HashMap::new(),
    )
}
fn recover_draft(log: &ChatLog, id: u64, drafts: &mut HashMap<u64, SessionDraft>) {
    if !log.queued.is_empty() {
        let draft = drafts.entry(id).or_default();
        merge_queued_drafts(draft, log.queued.clone());
    }
}
fn stage_session(
    dir: &Path,
    id: u64,
    last_activity: i64,
    log: &ChatLog,
    generation: u64,
    drafts: &mut HashMap<u64, SessionDraft>,
) -> Result<IndexEntry, String> {
    let archive = if let Some(archive) = &log.archive {
        // The queued draft has already been merged into the persisted index
        // for an unselected session; loading it is not necessary to save.
        archive.clone()
    } else {
        recover_draft(log, id, drafts);
        super::storage::atomic_json_compact(
            &archive_path(dir, id, generation),
            &StoredSessionRef {
                id,
                generation,
                log,
            },
        )?;
        ArchiveRef {
            generation,
            title: session_title(log),
            has_content: !log.lines.is_empty() || log.has_native_or_legacy(),
            interrupted: log.in_flight || !log.queued.is_empty(),
        }
    };
    Ok(IndexEntry {
        id,
        last_activity,
        archive,
    })
}
fn commit_history<'a>(
    dir: &Path,
    active_id: u64,
    next_id: u64,
    sessions: impl IntoIterator<Item = (u64, i64, &'a ChatLog)>,
    mut drafts: HashMap<u64, SessionDraft>,
) -> Result<HistoryIndex, String> {
    let previous = read_index(dir)?;
    let generation = previous
        .as_ref()
        .map(|i| i.generation)
        .unwrap_or(0)
        .checked_add(1)
        .ok_or("会话存储版本已耗尽")?;
    let previous_refs: HashSet<_> = previous
        .as_ref()
        .into_iter()
        .flat_map(|i| &i.sessions)
        .map(|s| (s.id, s.archive.generation))
        .collect();
    let mut entries = Vec::new();
    for (id, last_activity, log) in sessions {
        // Never reference an uncommitted archived generation: if the index
        // vanished during this process, preserve memory and report a failure.
        if let Some(a) = &log.archive {
            if !previous_refs.contains(&(id, a.generation)) {
                return Err("会话索引已变化，请重启后重试".into());
            }
        }
        entries.push(stage_session(
            dir,
            id,
            last_activity,
            log,
            generation,
            &mut drafts,
        )?);
    }
    let ids: HashSet<_> = entries.iter().map(|s| s.id).collect();
    drafts.retain(|id, d| ids.contains(id) && d.has_content());
    let index = HistoryIndex {
        version: 2,
        generation,
        active_id,
        next_id,
        sessions: entries,
        drafts,
    };
    validate_index(&index)?;
    // Every changed content file has already been atomically persisted. The
    // index is the commit point. Only after it succeeds can old files be removed.
    super::storage::sync_directory(&dir.join(SESSION_DIR))?;
    atomic_json(&dir.join(INDEX_FILE), &index)?;
    // If directory sync fails, don't discard any older data. The new index
    // remains valid and persisted, so treat cleanup as opportunistic.
    if super::storage::sync_directory(dir).is_ok() {
        let committed_refs: HashSet<_> = index
            .sessions
            .iter()
            .map(|e| (e.id, e.archive.generation))
            .collect();
        for (id, old_generation) in previous_refs.difference(&committed_refs) {
            let _ = remove_if_present(&archive_path(dir, *id, *old_generation));
        }
    }
    Ok(index)
}
fn load_history_index(dir: &Path) -> Result<HistoryParts, String> {
    if let Some(index) = read_index(dir)? {
        return Ok(split_index(index));
    }
    let Some((active, sessions, next_id, drafts)) = read_legacy(dir)? else {
        return Ok(empty_parts());
    };
    // First migration runs in the startup background loader. It leaves the
    // v1 file untouched, even if content or index writes are interrupted.
    let all = sessions
        .iter()
        .chain(std::iter::once(&active))
        .map(|s| (s.id, s.last_activity, &s.log));
    let index = commit_history(dir, active.id, next_id, all, drafts)?;
    Ok(split_index(index))
}
// Used by retention tests; reads the authoritative index when present.
#[cfg(test)]
pub(super) fn load_history(path: &Path) -> Result<HistoryParts, String> {
    load_history_index(path.parent().ok_or("无效历史路径")?)
}
fn recover_log(log: &mut ChatLog) {
    if log.in_flight {
        log.in_flight = false;
        for line in log.lines.iter_mut().rev().take_while(|l| l.role != "user") {
            if let Some(t) = line.trace.as_mut().filter(|t| t.state == "running") {
                t.state = "cancelled".into();
                line.text = format!("{} · 已中断", crate::chat::agent::tool_name(&t.name));
            }
        }
        append_marker(log, CRASH_INTERRUPTED);
    }
    // Queue messages are incorporated into the stored recovery draft at
    // commit time, so a transcript hydration never re-merges or replays them.
    log.queued.clear();
}
fn hydrate_session(dir: &Path, mut session: ChatSession) -> Result<ChatSession, String> {
    if let Some(archive) = session.log.archive.take() {
        let stored: StoredSession = read_json(&archive_path(dir, session.id, archive.generation))?;
        if stored.id != session.id || stored.generation != archive.generation {
            return Err("会话正文与索引不匹配，原文件保留".into());
        }
        session.log = stored.log;
        session.log.legacy |= session.log.legacy_protocol;
        session.log.legacy_protocol = false;
        recover_log(&mut session.log);
    }
    Ok(session)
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
pub(super) fn load_startup_sessions(dir: &Path) -> LoadedHistory {
    load_sessions_impl(dir, false)
}
#[cfg(test)]
pub(super) fn load_sessions(dir: &Path) -> LoadedHistory {
    load_sessions_impl(dir, true)
}
fn load_sessions_impl(dir: &Path, hydrate_active: bool) -> LoadedHistory {
    let (mut active, sessions, next_id, mut drafts, mut log_error) = match load_history_index(dir) {
        Ok((active, sessions, next_id, drafts)) => (active, sessions, next_id, drafts, false),
        Err(_) => {
            let (active, sessions, next_id, drafts) = empty_parts();
            (active, sessions, next_id, drafts, true)
        }
    };
    let mut current = drafts.remove(&active.id).unwrap_or_default();
    let recovered_run = active.log.archive.as_ref().is_some_and(|a| a.interrupted);
    if hydrate_active && active.log.archive.is_some() {
        match hydrate_session(dir, active.clone()) {
            Ok(s) => active = s,
            Err(_) => log_error = true,
        }
    }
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
        // Only the current session and formerly active, not-yet-indexed
        // sessions need serialization. Other sessions are immutable references.
        let checkpoint = self.log.in_flight.then(|| self.active_checkpoint());
        let current = SessionDraft {
            input: self.recall.persisted_input(&self.input),
            references: self.references.clone(),
        };
        let mut drafts = self.drafts.clone();
        if current.has_content() {
            drafts.insert(self.active_id, current.clone());
        } else {
            drafts.remove(&self.active_id);
        }
        let previous = self
            .sessions
            .iter()
            .map(|s| (s.id, s.last_activity, &s.log));
        let active = (
            self.active_id,
            self.last_activity,
            checkpoint.as_ref().unwrap_or(&self.log),
        );
        match commit_history(
            &self.dir,
            self.active_id,
            self.next_id,
            previous.chain(std::iter::once(active)),
            drafts,
        ) {
            Ok(index) => {
                let refs: HashMap<_, _> =
                    index.sessions.iter().map(|s| (s.id, &s.archive)).collect();
                for session in &mut self.sessions {
                    if let Some(archive) = refs.get(&session.id) {
                        session.log = ChatLog {
                            archive: Some((*archive).clone()),
                            ..ChatLog::default()
                        };
                    }
                }
                let persisted_drafts = !index.drafts.is_empty();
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
        if self.busy()
            || self.log_error
            || self.settings_load_failed
            || self.history_loading()
            || self.history_selection_loading()
        {
            return;
        }
        let cutoff = now.saturating_sub(i64::from(self.settings.history_days) * 86400);
        let mut expired = Vec::new();
        let mut retained = Vec::with_capacity(self.sessions.len());
        for s in std::mem::take(&mut self.sessions) {
            if s.last_activity >= cutoff
                || self
                    .drafts
                    .get(&s.id)
                    .is_some_and(SessionDraft::has_content)
            {
                retained.push(s);
            } else {
                expired.push(s);
            }
        }
        self.sessions = retained;
        if !expired.is_empty() && !self.save_log() {
            // A failed index commit cannot silently drop history in memory.
            self.sessions.extend(expired);
        }
    }
    fn choose_history_session(&mut self, session: Result<ChatSession, String>) {
        match session {
            Ok(chosen) => {
                if let Some(i) = self.sessions.iter().position(|s| s.id == chosen.id) {
                    self.sessions.remove(i);
                    self.activate(chosen);
                }
            }
            Err(e) => {
                self.message = format!("会话正文读取失败，原文件已保留：{e}");
                crate::diagnostics::record_error(&self.dir, "AI 会话读取", &e, &[]);
            }
        }
    }
    #[cfg(test)]
    pub(super) fn switch_to(&mut self, id: u64) {
        if self.history_loading()
            || self.history_selection_loading()
            || self.busy()
            || self.log_error
            || id == self.active_id
        {
            return;
        }
        if let Some(chosen) = self.sessions.iter().find(|s| s.id == id).cloned() {
            self.choose_history_session(hydrate_session(&self.dir, chosen));
        }
    }
    pub(super) fn history_selection_loading(&self) -> bool {
        self.history_selection.is_some()
    }
    pub(super) fn switch_to_async(&mut self, id: u64, ctx: &eframe::egui::Context) {
        if self.history_loading()
            || self.history_selection_loading()
            || self.busy()
            || self.log_error
            || id == self.active_id
        {
            return;
        }
        let Some(chosen) = self.sessions.iter().find(|s| s.id == id).cloned() else {
            return;
        };
        let dir = self.dir.clone();
        let ctx = ctx.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let launch = std::thread::Builder::new()
            .name("todo-chat-session".into())
            .spawn(move || {
                let result = hydrate_session(&dir, chosen);
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        match launch {
            Ok(_) => self.history_selection = Some((id, rx)),
            Err(e) => self.message = format!("无法启动历史读取：{e}"),
        }
    }
    pub(super) fn poll_history_selection(&mut self) {
        let Some((_, rx)) = &self.history_selection else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("历史读取线程意外退出".into()),
        };
        self.history_selection = None;
        if !self.busy() && !self.log_error {
            self.choose_history_session(result);
        }
    }
    pub(super) fn new_session(&mut self) {
        self.history_selection = None;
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
        self.history_selection = None;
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

#[cfg(test)]
mod indexed_history_tests {
    use super::*;
    use eframe::egui::Context;
    use std::time::{Duration, Instant};

    fn user_log(text: &str) -> ChatLog {
        let mut log = ChatLog::default();
        log.lines.push(ChatLine {
            role: "user".into(),
            text: text.into(),
            references: vec![],
            trace: None,
        });
        log
    }
    fn wait_for_selection(panel: &mut ChatPanel) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while panel.history_selection_loading() {
            panel.poll_history_selection();
            assert!(Instant::now() < deadline, "selection loader timed out");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    fn wait_for_startup(panel: &mut ChatPanel) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !panel.poll_startup() {
            assert!(Instant::now() < deadline, "index loader timed out");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn migration_archives_legacy_opaque_protocol_and_keeps_source_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("ai-chat.json");
        let protocol = "old private protocol".repeat(120_000);
        let raw = serde_json::json!({
            "conversation":{"messages":[{"role":"user","content":protocol}]},
            "lines":[{"role":"user","text":"Legacy notes"}],
            "in_flight":false
        });
        atomic_json(&old, &raw).unwrap();
        let original = fs::read(&old).unwrap();
        let index = load_startup_sessions(dir.path());
        assert!(!index.log_error && index.active.log.lines.is_empty());
        assert_eq!(session_title(&index.active.log), "Legacy notes");
        let archive = index.active.log.archive.as_ref().unwrap();
        let content = archive_path(dir.path(), index.active.id, archive.generation);
        // No old AgentAI protocol semantically or physically copied into new data.
        let stored_bytes = fs::read(&content).unwrap();
        assert!(stored_bytes.len() < 500);
        assert!(!String::from_utf8_lossy(&stored_bytes).contains("old private protocol"));
        assert_eq!(fs::read(&old).unwrap(), original);
        let hydrated = hydrate_session(dir.path(), index.active).unwrap();
        assert!(hydrated.log.is_legacy());
        assert_eq!(hydrated.log.lines[0].text, "Legacy notes");
    }

    #[test]
    fn interrupted_migration_retries_without_touching_legacy_source() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("ai-chat.json");
        atomic_json(&source, &user_log("survives migration")).unwrap();
        let original = fs::read(&source).unwrap();
        // Fail writing a generation, after the valid legacy source was read.
        fs::write(dir.path().join(SESSION_DIR), b"blocked").unwrap();
        let failed = load_startup_sessions(dir.path());
        assert!(failed.log_error);
        assert!(!dir.path().join(INDEX_FILE).exists());
        assert_eq!(fs::read(&source).unwrap(), original);
        fs::remove_file(dir.path().join(SESSION_DIR)).unwrap();
        let recovered = load_startup_sessions(dir.path());
        assert!(!recovered.log_error);
        assert_eq!(session_title(&recovered.active.log), "survives migration");
        assert_eq!(fs::read(source).unwrap(), original);
    }

    #[test]
    fn selected_history_loads_on_demand_and_missing_body_does_not_block_other_sends() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = Context::default();
        let mut initial = ChatPanel::load(dir.path().to_owned());
        initial.log = user_log("old missing");
        initial.save_log();
        let missing = initial.active_id;
        initial.new_session();
        initial.log = user_log("second valid");
        let valid = initial.active_id;
        assert!(initial.save_log());
        let mut index = read_index(dir.path()).unwrap().unwrap();
        let entry = index.sessions.iter_mut().find(|s| s.id == missing).unwrap();
        // If startup attempted to deserialize any indexed body, it would
        // detect this deliberately corrupted file; it must load only index.
        let path = archive_path(dir.path(), entry.id, entry.archive.generation);
        fs::write(&path, b"not JSON").unwrap();
        drop(initial);
        let mut panel = ChatPanel::load_for_startup(dir.path().to_owned(), &ctx);
        wait_for_startup(&mut panel);
        assert!(!panel.log_error);
        assert!(panel.sessions.iter().all(|s| s.log.lines.is_empty()));
        assert!(panel.log.lines.is_empty());
        let fresh = panel.active_id;
        panel.input = "current draft".into();

        panel.switch_to_async(missing, &ctx);
        assert!(panel.history_selection_loading());
        assert_eq!(panel.active_id, fresh);
        wait_for_selection(&mut panel);
        assert_eq!(panel.active_id, fresh);
        assert_eq!(panel.input, "current draft");
        assert!(panel.message.contains("会话正文读取失败"));
        assert!(
            panel.save_log(),
            "unreadable old body must not affect a new send"
        );
        assert_eq!(fs::read(&path).unwrap(), b"not JSON");

        panel.switch_to_async(valid, &ctx);
        assert_eq!(panel.active_id, fresh);
        wait_for_selection(&mut panel);
        assert_eq!(panel.active_id, valid);
        assert_eq!(panel.log.lines[0].text, "second valid");
        panel.switch_to(fresh);
        assert_eq!(panel.input, "current draft");
        assert_eq!(fs::read(path).unwrap(), b"not JSON");
    }

    #[test]
    fn inactive_generation_is_not_rewritten_and_failure_keeps_committed_index() {
        let dir = tempfile::tempdir().unwrap();
        let mut panel = ChatPanel::load(dir.path().to_owned());
        panel.log = user_log("first");
        assert!(panel.save_log());
        let first = panel.active_id;
        panel.new_session();
        panel.log = user_log("new active");
        assert!(panel.save_log());
        let old = read_index(dir.path()).unwrap().unwrap();
        let entry = old.sessions.iter().find(|e| e.id == first).unwrap();
        let file = archive_path(dir.path(), first, entry.archive.generation);
        let before = fs::read(&file).unwrap();
        panel.input = "draft".into();
        assert!(panel.save_log());
        let current = read_index(dir.path()).unwrap().unwrap();
        assert_eq!(
            current
                .sessions
                .iter()
                .find(|e| e.id == first)
                .unwrap()
                .archive,
            entry.archive
        );
        assert_eq!(fs::read(&file).unwrap(), before);
        assert!(panel.sessions[0].log.lines.is_empty());

        let committed = fs::read(dir.path().join(INDEX_FILE)).unwrap();
        let next_path = archive_path(dir.path(), panel.active_id, current.generation + 1);
        fs::create_dir(&next_path).unwrap();
        panel.input = "not yet saved".into();
        assert!(!panel.save_log());
        assert_eq!(fs::read(dir.path().join(INDEX_FILE)).unwrap(), committed);
        assert_eq!(panel.input, "not yet saved");
        assert_eq!(fs::read(&file).unwrap(), before);
        fs::remove_dir(&next_path).unwrap();
        assert!(panel.save_log());
        let loaded = load_sessions(dir.path());
        assert_eq!(loaded.current.input, "not yet saved");
    }

    #[test]
    fn interrupted_queued_messages_are_recovered_once_from_index_on_selection() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = Context::default();
        let mut panel = ChatPanel::load(dir.path().to_owned());
        panel.log = user_log("running");
        panel.log.in_flight = true;
        panel.log.queued.push(SessionDraft {
            input: "queue".into(),
            references: vec![],
        });
        panel.input = "draft".into();
        let running = panel.active_id;
        assert!(panel.save_log());
        drop(panel);

        let mut panel = ChatPanel::load_for_startup(dir.path().to_owned(), &ctx);
        wait_for_startup(&mut panel);
        assert!(panel.log.lines.is_empty());
        assert_eq!(panel.drafts.get(&running).unwrap().input, "queue\n\ndraft");
        panel.switch_to_async(running, &ctx);
        wait_for_selection(&mut panel);
        assert_eq!(panel.input, "queue\n\ndraft");
        assert_eq!(
            panel
                .log
                .lines
                .iter()
                .filter(|l| l.text == CRASH_INTERRUPTED)
                .count(),
            1
        );
        assert!(!panel.log.in_flight && panel.log.queued.is_empty());
        panel.new_session();
        panel.switch_to(running);
        assert_eq!(panel.input, "queue\n\ndraft");
        assert_eq!(
            panel
                .log
                .lines
                .iter()
                .filter(|l| l.text == CRASH_INTERRUPTED)
                .count(),
            1
        );
    }
}
