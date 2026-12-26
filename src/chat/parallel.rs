//! Per-session foreground/background state. Native CLI workers never share
//! channels, approval queues, composer drafts, or transcript buffers.
use super::{
    agent::{CodexService, ToolRequest, WorkerEvent},
    composer::{EditMessage, Recall},
    history::{ChatLog, ChatReference, ChatSession, SessionDraft},
    metrics::NativeMetrics,
    run_diagnostics::RunDiagnostics,
    ChatPanel,
};
use egui_commonmark::CommonMarkCache;
use std::{
    collections::{HashSet, VecDeque},
    sync::mpsc,
    time::Instant,
};
use tokio::sync::oneshot;

pub(super) const MAX_CONCURRENT: usize = 4;
pub(super) struct CompletedSession {
    at: i64,
    metrics: NativeMetrics,
    diagnostics: RunDiagnostics,
    message: String,
}
pub(super) struct ParkedSession {
    id: u64,
    pub(super) last_activity: i64,
    pub(super) log: ChatLog,
    pub(super) message: String,
    input: String,
    recall: Recall,
    editing: Option<EditMessage>,
    pub(super) rx: Option<mpsc::Receiver<WorkerEvent>>,
    codex_service: Option<CodexService>,
    metrics: NativeMetrics,
    run_diagnostics: RunDiagnostics,
    run_full_access: Option<bool>,
    cancel: Option<oneshot::Sender<()>>,
    steer_tx: Option<mpsc::Sender<String>>,
    pub(super) pending: VecDeque<ToolRequest>,
    pub(super) ready: Vec<ToolRequest>,
    status: String,
    pub(super) streaming: String,
    stopping: bool,
    run_ctx: Option<eframe::egui::Context>,
    next_checkpoint: Instant,
    checkpoint_dirty: bool,
    checkpoint_draft: SessionDraft,
    references: Vec<ChatReference>,
    expanded_tools: HashSet<usize>,
    open_task: Option<u64>,
    input_ime: bool,
    focus_input: bool,
}
impl ParkedSession {
    fn empty(id: u64) -> Self {
        Self {
            id,
            last_activity: 0,
            log: ChatLog::default(),
            message: String::new(),
            input: String::new(),
            recall: Recall::default(),
            editing: None,
            rx: None,
            codex_service: None,
            metrics: NativeMetrics::default(),
            run_diagnostics: RunDiagnostics::default(),
            run_full_access: None,
            cancel: None,
            steer_tx: None,
            pending: VecDeque::new(),
            ready: vec![],
            status: String::new(),
            streaming: String::new(),
            stopping: false,
            run_ctx: None,
            next_checkpoint: Instant::now(),
            checkpoint_dirty: false,
            checkpoint_draft: SessionDraft::default(),
            references: vec![],
            expanded_tools: HashSet::new(),
            open_task: None,
            input_ime: false,
            focus_input: true,
        }
    }
    fn swap(&mut self, p: &mut ChatPanel) {
        std::mem::swap(&mut self.id, &mut p.active_id);
        macro_rules! swap {($($f:ident),*)=>{$(std::mem::swap(&mut self.$f,&mut p.$f);)*};}
        swap!(
            last_activity,
            log,
            message,
            input,
            recall,
            editing,
            rx,
            codex_service,
            metrics,
            run_diagnostics,
            run_full_access,
            cancel,
            steer_tx,
            pending,
            ready,
            status,
            streaming,
            stopping,
            run_ctx,
            next_checkpoint,
            checkpoint_dirty,
            checkpoint_draft,
            references,
            expanded_tools,
            open_task,
            input_ime,
            focus_input
        );
    }
    pub(super) fn busy(&self) -> bool {
        self.rx.is_some()
    }
    pub(super) fn draft(&self) -> SessionDraft {
        SessionDraft {
            input: self.recall.persisted_input(&self.input),
            references: self.references.clone(),
        }
    }
}
impl ChatPanel {
    pub fn any_busy(&self) -> bool {
        self.busy() || self.background_runs.values().any(ParkedSession::busy)
    }
    pub(super) fn running_count(&self) -> usize {
        usize::from(self.busy()) + self.background_runs.values().filter(|r| r.busy()).count()
    }
    pub(super) fn can_start_parallel(&self) -> bool {
        self.running_count() < MAX_CONCURRENT
    }
    pub(super) fn session_indicator(&self, id: u64) -> &str {
        match self.background_runs.get(&id) {
            Some(run) if !run.pending.is_empty() => " · 等待确认",
            Some(run) if run.busy() => " · 运行中",
            Some(run) if !run.message.is_empty() => " · 需查看",
            _ if self
                .completed_runs
                .get(&id)
                .is_some_and(|r| !r.message.is_empty()) =>
            {
                " · 需查看"
            }
            _ => "",
        }
    }
    fn remember_completed(&mut self, id: u64, completed: CompletedSession) {
        self.completed_runs.insert(id, completed);
        while self.completed_runs.len() > 32 {
            if let Some(old) = self
                .completed_runs
                .iter()
                .min_by_key(|(_, v)| v.at)
                .map(|(id, _)| *id)
            {
                self.completed_runs.remove(&old);
            } else {
                break;
            }
        }
    }
    pub(super) fn stash_completed_foreground(&mut self) {
        if self.log.native_thread.is_some() {
            let completed = CompletedSession {
                at: self.last_activity,
                metrics: std::mem::take(&mut self.metrics),
                diagnostics: std::mem::take(&mut self.run_diagnostics),
                message: std::mem::take(&mut self.message),
            };
            self.remember_completed(self.active_id, completed);
        }
    }
    pub(super) fn restore_completed_foreground(&mut self) {
        if let Some(state) = self.completed_runs.remove(&self.active_id) {
            self.metrics = state.metrics;
            self.run_diagnostics = state.diagnostics;
            self.message = state.message;
        } else {
            self.metrics = NativeMetrics::default();
            self.run_diagnostics = RunDiagnostics::default();
        }
        self.run_full_access = None;
    }
    /// Move the live foreground run into the per-session table. The history
    /// summary is only a display placeholder; save_log overlays the live state.
    pub(super) fn park_foreground(&mut self) {
        let id = self.active_id;
        self.recall.restore(&mut self.input);
        let mut run = ParkedSession::empty(id);
        run.swap(self);
        let summary = ChatSession {
            id,
            last_activity: run.last_activity,
            log: ChatLog {
                lines: run
                    .log
                    .lines
                    .iter()
                    .find(|l| l.role == "user")
                    .cloned()
                    .into_iter()
                    .collect(),
                native_thread: run.log.native_thread.clone(),
                ..Default::default()
            },
        };
        self.sessions.retain(|s| s.id != id);
        self.sessions.push(summary);
        self.background_runs.insert(id, run);
        self.md_cache = CommonMarkCache::default();
    }
    /// Switching into a running session is a move of its original channels,
    /// not a new turn or a resume. A previous idle service is closed to avoid
    /// accumulating CLI processes.
    pub(super) fn switch_to_parked(&mut self, id: u64) {
        if id == self.active_id || self.log_error || self.history_loading() {
            return;
        }
        let Some(mut chosen) = self.background_runs.remove(&id) else {
            return;
        };
        self.history_selection = None;
        self.startup_send = None;
        self.untouched_startup = false;
        if self.busy() {
            self.park_foreground();
        } else {
            self.stash_completed_foreground();
            self.recall.restore(&mut self.input);
            self.editing = None;
            let old_id = self.active_id;
            let old_log = std::mem::take(&mut self.log);
            let draft = SessionDraft {
                input: std::mem::take(&mut self.input),
                references: std::mem::take(&mut self.references),
            };
            if !old_log.lines.is_empty() || old_log.has_native_or_legacy() || draft.has_content() {
                self.sessions.push(ChatSession {
                    id: old_id,
                    last_activity: self.last_activity,
                    log: old_log,
                });
            }
            if draft.has_content() {
                self.drafts.insert(old_id, draft);
            }
        }
        self.sessions.retain(|s| s.id != id);
        self.drafts.remove(&id);
        chosen.swap(self);
        self.md_cache = CommonMarkCache::default();
        self.focus_input = true;
        self.input_ime = false;
        self.open_task = None;
        self.save_log();
    }
    /// Poll or interrupt a parked run while preserving the actual selected
    /// session ID in the durable history index. No UI frame renders swapped
    /// fields. The foreground is temporarily part of the snapshot set.
    fn with_parked(&mut self, id: u64, work: impl FnOnce(&mut Self)) {
        let Some(mut run) = self.background_runs.remove(&id) else {
            return;
        };
        let foreground = self.active_id;
        run.swap(self);
        debug_assert_eq!(run.id, foreground);
        self.background_runs.insert(foreground, run);
        self.displayed_id_override = Some(foreground);
        work(self);
        let mut foreground_state = self
            .background_runs
            .remove(&foreground)
            .expect("foreground state retained");
        foreground_state.swap(self);
        self.displayed_id_override = None;
        debug_assert_eq!(self.active_id, foreground);
        // Failed saves preserve the completed run and its draft until a later
        // successful index commit. Successful completion needs no idle worker.
        if foreground_state.busy() || self.log_save_failed {
            self.background_runs.insert(id, foreground_state);
        } else {
            let draft = foreground_state.draft();
            if draft.has_content() {
                self.drafts.insert(id, draft);
            } else {
                self.drafts.remove(&id);
            }
            self.remember_completed(
                id,
                CompletedSession {
                    at: foreground_state.last_activity,
                    metrics: std::mem::take(&mut foreground_state.metrics),
                    diagnostics: std::mem::take(&mut foreground_state.run_diagnostics),
                    message: std::mem::take(&mut foreground_state.message),
                },
            );
            // save_log has already committed the final transcript, summary and
            // draft before the native worker is dropped.
        }
    }
    pub(super) fn poll_background(&mut self) {
        let ids: Vec<u64> = self.background_runs.keys().copied().collect();
        for id in ids {
            self.with_parked(id, |s| {
                if s.busy() {
                    s.poll_active_events();
                } else if s.log_save_failed {
                    s.save_log();
                }
            });
        }
    }
    pub(super) fn cancel_all_runs(&mut self) {
        if self.busy() {
            self.cancel_run();
        }
        let ids: Vec<u64> = self.background_runs.keys().copied().collect();
        for id in ids {
            self.with_parked(id, |s| {
                if s.busy() {
                    s.cancel_run();
                }
            });
        }
    }
    pub(super) fn interrupt_all_for_update(&mut self) {
        self.interrupt_for_update();
        self.codex_service.take();
        let ids: Vec<u64> = self.background_runs.keys().copied().collect();
        for id in ids {
            self.with_parked(id, |s| {
                s.interrupt_for_update();
                s.codex_service.take();
                s.save_log();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::ToolOp;
    use serde_json::json;
    use std::time::Duration;
    fn panel(dir: &std::path::Path) -> ChatPanel {
        let mut p = ChatPanel::load(dir.to_path_buf());
        p.settings.codex_path = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        p
    }
    fn wait(p: &mut ChatPanel, until: impl Fn(&ChatPanel) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !until(p) {
            p.poll();
            for request in p.take_ready() {
                assert!(
                    matches!(&request.op, ToolOp::ListTasks { .. }),
                    "unexpected request {:?}",
                    request.op
                );
                request.finish(Ok(json!({"total":0})));
            }
            assert!(
                Instant::now() < end,
                "parallel fixture timeout: {}",
                p.message
            );
            std::thread::sleep(Duration::from_millis(12));
        }
    }
    #[test]
    fn background_approval_and_foreground_turn_are_independent() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = panel(dir.path());
        let ctx = eframe::egui::Context::default();
        p.input = "approve".into();
        p.send(&ctx);
        wait(&mut p, |p| p.has_pending_approval());
        let first = p.active_id;
        p.input = "first unsent draft".into();
        p.new_session();
        let second = p.active_id;
        assert_ne!(first, second);
        assert!(!p.busy() && p.any_busy());
        assert_eq!(p.background_runs.len(), 1);
        p.input = "hello".into();
        p.send(&ctx);
        assert_eq!(p.running_count(), 2);
        wait(&mut p, |p| !p.busy());
        assert!(p.message.is_empty(), "{}", p.message);
        assert!(p.log.lines.iter().any(|l| l.text == "hello"));
        assert!(!p.log.lines.iter().any(|l| l.text == "approve"));
        assert!(p
            .background_runs
            .get(&first)
            .is_some_and(|r| r.busy() && !r.pending.is_empty()));
        // Persisted selected ID must remain the foreground while a different
        // run is checkpointing, and the two sessions keep independent drafts.
        let (active, others, _, _) =
            super::super::history::load_history(&dir.path().join("ai-chat.json")).unwrap();
        assert_eq!(active.id, second);
        assert!(others.iter().any(|s| s.id == first));
        p.switch_to_parked(first);
        assert_eq!(p.active_id, first);
        assert_eq!(p.input, "first unsent draft");
        assert!(p.has_pending_approval());
        let req = p.pending.pop_front().unwrap();
        assert!(matches!(req.op, ToolOp::ApproveNative { .. }));
        req.finish(Ok(json!({"approved":true})));
        wait(&mut p, |p| !p.any_busy());
        assert!(p.log.lines.iter().any(|l| l.text == "approve"));
        assert!(!p.log.lines.iter().any(|l| l.text == "hello"));
        assert!(p.message.is_empty(), "{}", p.message);
        p.switch_to(second);
        assert_eq!(p.active_id, second);
        assert!(p.log.lines.iter().any(|l| l.text == "hello"));
    }
    #[test]
    fn stop_affects_only_selected_run_and_restart_preserves_background_draft() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = panel(dir.path());
        let ctx = eframe::egui::Context::default();
        p.input = "approve".into();
        p.send(&ctx);
        wait(&mut p, |p| p.has_pending_approval());
        let first = p.active_id;
        p.input = "draft from parked run".into();
        p.new_session();
        let second = p.active_id;
        p.input = "stop".into();
        p.send(&ctx);
        wait(&mut p, |p| !p.log.turn_ids.is_empty());
        p.cancel_run();
        wait(&mut p, |p| !p.busy());
        assert!(p.any_busy() && p.background_runs.get(&first).unwrap().busy());
        assert!(p.prepare_update_restart());
        assert!(!p.any_busy());
        let mut restored = ChatPanel::load(dir.path().to_path_buf());
        assert_eq!(restored.active_id, second);
        restored.switch_to(first);
        assert_eq!(restored.input, "draft from parked run");
        assert!(restored.log.lines.iter().any(|l| l.text.contains("已中断")));
        assert!(!restored.any_busy());
    }
}

#[cfg(test)]
mod additional_parallel_tests {
    use super::*;
    use crate::chat::{agent::WorkerEvent, ToolOp};
    use serde_json::json;
    use std::time::Duration;
    fn panel(dir: &std::path::Path) -> ChatPanel {
        let mut p = ChatPanel::load(dir.to_path_buf());
        p.settings.codex_path = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        p
    }
    fn wait(p: &mut ChatPanel, until: impl Fn(&ChatPanel) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !until(p) {
            p.poll();
            for req in p.take_ready() {
                assert!(matches!(req.op, ToolOp::ListTasks { .. }));
                req.finish(Ok(json!({"total":0})));
            }
            assert!(
                Instant::now() < end,
                "parallel fixture timeout: {}",
                p.message
            );
            std::thread::sleep(Duration::from_millis(12));
        }
    }
    #[test]
    fn background_finishes_without_changing_visible_session_or_losing_result() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = panel(dir.path());
        let ctx = eframe::egui::Context::default();
        p.input = "approve".into();
        p.send(&ctx);
        wait(&mut p, |p| p.has_pending_approval());
        let first = p.active_id;
        p.new_session();
        let second = p.active_id;
        p.input = "stop".into();
        p.send(&ctx);
        wait(&mut p, |p| !p.log.turn_ids.is_empty());
        p.switch_to_parked(first);
        p.pending
            .pop_front()
            .unwrap()
            .finish(Ok(json!({"approved":true})));
        p.switch_to_parked(second);
        wait(&mut p, |p| !p.background_runs.contains_key(&first));
        assert_eq!(p.active_id, second);
        assert!(p.busy());
        assert!(p.completed_runs.contains_key(&first));
        let (active, _, _, _) =
            super::super::history::load_history(&dir.path().join("ai-chat.json")).unwrap();
        assert_eq!(active.id, second);
        p.cancel_run();
        wait(&mut p, |p| !p.any_busy());
        p.switch_to(first);
        assert!(p.log.lines.iter().any(|l| l.text == "完成"));
        assert!(p.message.is_empty());
    }
    #[test]
    fn parked_local_write_uses_original_permission_even_if_settings_change() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = ChatPanel::load(dir.path().to_path_buf());
        let (tx, rx) = mpsc::channel();
        p.settings.full_access = false;
        p.run_full_access = Some(false);
        p.rx = Some(rx);
        p.log.lines.push(crate::chat::history::ChatLine {
            role: "user".into(),
            text: "original".into(),
            references: vec![],
            trace: None,
        });
        p.log.in_flight = true;
        let first = p.active_id;
        p.new_session();
        p.settings.full_access = true;
        let (reply, mut result) = oneshot::channel();
        tx.send(WorkerEvent::Request(ToolRequest {
            op: ToolOp::WriteNote {
                id: None,
                title: Some("test".into()),
                body: None,
            },
            reply,
        }))
        .unwrap();
        p.poll();
        assert!(p.take_ready().is_empty());
        assert!(p.background_runs.get(&first).unwrap().pending.len() == 1);
        assert!(matches!(
            result.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        p.switch_to_parked(first);
        p.pending
            .pop_front()
            .unwrap()
            .finish(Err("用户拒绝".into()));
        assert!(result.try_recv().unwrap().is_err());
    }
}
