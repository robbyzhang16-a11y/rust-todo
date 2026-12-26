//! AI chat subsystem: session orchestration on the GUI thread, isolated
//! Codex CLI execution, local display cache and drafts.
mod agent;
mod composer;
mod config;
mod history;
mod metrics;
mod native_interaction;
mod parallel;
mod run_diagnostics;
mod startup;
mod storage;
#[cfg(test)]
mod tests;
mod ui;

pub(crate) use agent::handle_command_line;
pub use agent::{ToolOp, ToolRequest};

use agent::WorkerEvent;
use config::{Settings, SETTINGS_RECOVERY_FILE};
use egui_commonmark::CommonMarkCache;
use history::{now_seconds, ChatLog, ChatReference, ChatSession, SessionDraft};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    path::PathBuf,
    sync::mpsc,
};
use tokio::sync::oneshot;

fn abbrev(s: &str, limit: usize) -> String {
    let mut out: String = s.chars().take(limit).collect();
    if s.chars().nth(limit).is_some() {
        out.push('…');
    }
    out
}

pub struct ChatPanel {
    pub visible: bool,
    dir: PathBuf,
    settings: Settings,
    setting_draft: Option<Settings>,
    settings_error: Option<String>,
    settings_load_failed: bool,
    settings_recovery_failed: bool,
    update_settings_recovery_created: bool,
    log: ChatLog,
    log_error: bool,
    log_save_failed: bool,
    persisted_drafts: bool,
    corrupt_draft_recovery_failed: bool,
    message: String,
    input: String,
    recall: composer::Recall,
    editing: Option<composer::EditMessage>,
    rx: Option<mpsc::Receiver<WorkerEvent>>,
    codex_service: Option<agent::CodexService>,
    metrics: metrics::NativeMetrics,
    run_diagnostics: run_diagnostics::RunDiagnostics,
    run_full_access: Option<bool>,
    native_models: Vec<native_interaction::ModelChoice>,
    background_runs: HashMap<u64, parallel::ParkedSession>,
    completed_runs: HashMap<u64, parallel::CompletedSession>,
    displayed_id_override: Option<u64>,
    history_selection: Option<(u64, mpsc::Receiver<Result<ChatSession, String>>)>,
    cancel: Option<oneshot::Sender<()>>,
    steer_tx: Option<mpsc::Sender<String>>,
    pending: VecDeque<ToolRequest>,
    ready: Vec<ToolRequest>,
    status: String,
    streaming: String,
    stopping: bool,
    run_ctx: Option<eframe::egui::Context>,
    next_checkpoint: std::time::Instant,
    checkpoint_dirty: bool,
    checkpoint_draft: SessionDraft,

    // Until the asynchronous history snapshot is adopted, the new composer
    // is editable but no history writes or sends may use its provisional ID.
    startup_history: Option<mpsc::Receiver<history::LoadedHistory>>,
    startup_send: Option<startup::PendingSend>,
    untouched_startup: bool,
    active_id: u64,
    last_activity: i64,
    next_id: u64,
    sessions: Vec<ChatSession>,
    drafts: HashMap<u64, SessionDraft>,
    next_cleanup_at: i64,
    settings_request: bool,
    md_cache: CommonMarkCache,
    input_ime: bool,
    focus_input: bool,
    references: Vec<ChatReference>,
    expanded_tools: HashSet<usize>,
    open_task: Option<u64>,
}
impl ChatPanel {
    #[cfg(test)]
    pub fn load(dir: PathBuf) -> Self {
        let loaded = history::load_sessions(&dir);
        let recovered_run = loaded.recovered_run;
        let mut panel = Self::from_history(dir, loaded);
        if recovered_run {
            panel.message = "已恢复上次中断的会话；未发送的插入消息已放回输入框。".into();
            panel.save_log();
        }
        panel.cleanup_history(now_seconds());
        panel
    }

    fn from_history(dir: PathBuf, loaded: history::LoadedHistory) -> Self {
        let config::LoadedConfig {
            settings,
            setting_draft,
            settings_error,
            settings_recovery_failed,
        } = config::load_config(&dir);
        let history::LoadedHistory {
            active,
            sessions,
            next_id,
            drafts,
            current,
            log_error,
            persisted_drafts,
            corrupt_draft_recovery_failed,
            recovered_run: _,
        } = loaded;
        let mut message = if log_error {
            "AI 会话读取失败，为保护原文件，本次不会覆盖。".into()
        } else {
            settings_error.clone().unwrap_or_default()
        };
        let settings_load_failed = settings_error.is_some();
        if settings_recovery_failed {
            message.push_str(" 未完成的 AI 配置恢复失败，原文件已保留。");
        }
        if corrupt_draft_recovery_failed {
            message.push_str(" 未发送草稿恢复失败，原文件已保留。");
        }
        let settings_request = setting_draft.is_some();
        let focus_input = current.has_content();
        let panel = Self {
            visible: true,
            dir,
            settings,
            setting_draft,
            settings_error,
            settings_load_failed,
            settings_recovery_failed,
            update_settings_recovery_created: false,
            log: active.log,
            log_error,
            log_save_failed: false,
            persisted_drafts,
            corrupt_draft_recovery_failed,
            message,
            input: current.input,
            recall: composer::Recall::default(),
            editing: None,
            rx: None,
            codex_service: None,
            metrics: metrics::NativeMetrics::default(),
            run_diagnostics: run_diagnostics::RunDiagnostics::default(),
            run_full_access: None,
            native_models: vec![],
            background_runs: HashMap::new(),
            completed_runs: HashMap::new(),
            displayed_id_override: None,
            history_selection: None,
            cancel: None,
            steer_tx: None,
            pending: VecDeque::new(),
            ready: vec![],
            status: String::new(),
            streaming: String::new(),
            stopping: false,
            run_ctx: None,
            next_checkpoint: std::time::Instant::now(),
            checkpoint_dirty: false,
            checkpoint_draft: SessionDraft::default(),

            startup_history: None,
            startup_send: None,
            untouched_startup: false,
            active_id: active.id,
            last_activity: active.last_activity,
            next_id,
            sessions,
            drafts,
            next_cleanup_at: 0,
            settings_request,
            md_cache: CommonMarkCache::default(),
            input_ime: false,
            focus_input,
            references: current.references,
            expanded_tools: HashSet::new(),
            open_task: None,
        };
        if panel.log_error {
            crate::diagnostics::record_error(
                &panel.dir,
                "AI 会话读取",
                "会话文件无法解析；原文件已保留",
                &[],
            );
        }
        if let Some(e) = &panel.settings_error {
            crate::diagnostics::record_error(&panel.dir, "AI 配置读取", e, &[]);
        }
        if settings_recovery_failed {
            crate::diagnostics::record_error(
                &panel.dir,
                "AI 配置恢复",
                "无法恢复配置草稿；原文件已保留",
                &[],
            );
        }
        if corrupt_draft_recovery_failed {
            crate::diagnostics::record_error(
                &panel.dir,
                "AI 草稿恢复",
                "无法恢复输入草稿；原文件已保留",
                &[],
            );
        }
        panel
    }
    pub fn add_note_context(&mut self, excerpt: crate::notes::NoteExcerpt) {
        self.visible = true;
        self.focus_input = true;
        let reference = ChatReference::Note(excerpt);
        if !self.references.contains(&reference) {
            self.references.push(reference);
        }
    }
    pub fn add_project_context(&mut self, excerpt: crate::project::ProjectExcerpt) {
        self.visible = true;
        self.focus_input = true;
        let reference = ChatReference::Project(excerpt);
        if !self.references.contains(&reference) {
            self.references.push(reference);
        }
    }
    pub fn request_close(&mut self) -> bool {
        self.startup_send = None;
        self.history_selection = None;
        if self.any_busy() {
            self.cancel_all_runs();
            return false;
        }
        if (self.log_save_failed || self.persisted_drafts || self.has_composer_drafts())
            && !self.persist_chat_for_restart()
        {
            return false;
        }
        let saved = self.persist_settings_recovery();
        if saved {
            self.codex_service.take();
        }
        saved
    }
    /// Stop an in-progress AI run without waiting for network/tool completion,
    /// preserve text/protocol progress and unsent session drafts, then atomically
    /// save history and encrypted incomplete settings for the new process.
    pub fn prepare_update_restart(&mut self) -> bool {
        self.startup_send = None;
        self.history_selection = None;
        self.interrupt_all_for_update();
        // Ensure both history and editor inputs survive, even if starting the
        // helper fails and the user continues using this process.
        let path = self.dir.join(SETTINGS_RECOVERY_FILE);
        let absent =
            matches!(fs::metadata(&path),Err(ref e) if e.kind()==std::io::ErrorKind::NotFound);
        let settings_saved = self.persist_settings_recovery();
        if settings_saved && absent && path.is_file() {
            self.update_settings_recovery_created = true;
        }
        let history_saved = self.persist_chat_for_restart();
        history_saved && settings_saved
    }
}
