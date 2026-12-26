//! Launch a fresh composer without blocking rendering on history I/O or parsing.
use super::{
    history::{
        load_startup_sessions, merge_queued_drafts, now_seconds, ChatLog, ChatSession,
        LoadedHistory, SessionDraft,
    },
    ChatPanel,
};
use eframe::egui::Context;
use std::{collections::HashMap, path::PathBuf, sync::mpsc};

pub(super) struct PendingSend {
    draft: SessionDraft,
    settings: super::config::Settings,
}
pub(super) const LOADING_SAVE: &str = "历史会话仍在后台加载，草稿已保留，请稍候再关闭或重启。";

fn empty_history() -> LoadedHistory {
    LoadedHistory {
        active: ChatSession {
            id: 1,
            last_activity: now_seconds(),
            log: ChatLog::default(),
        },
        sessions: vec![],
        next_id: 2,
        drafts: HashMap::new(),
        current: SessionDraft::default(),
        log_error: false,
        persisted_drafts: false,
        corrupt_draft_recovery_failed: false,
        recovered_run: false,
    }
}

impl ChatPanel {
    fn fresh_startup(dir: PathBuf, rx: mpsc::Receiver<LoadedHistory>) -> Self {
        // Small model preferences are independent of history. The new chat
        // has no previous messages to render, even after the loader finishes.
        let mut panel = Self::from_history(dir, empty_history());
        panel.startup_history = Some(rx);
        panel.untouched_startup = true;
        panel.focus_input = true;
        panel
    }

    pub fn load_for_startup(dir: PathBuf, ctx: &Context) -> Self {
        let (tx, rx) = mpsc::channel();
        let panel = Self::fresh_startup(dir.clone(), rx);
        let ctx = ctx.clone();
        // Never mutate history on this thread. GUI adoption is a cheap move,
        // and sending remains blocked only until real IDs/drafts are known.
        let _ = std::thread::Builder::new()
            .name("todo-chat-history".into())
            .spawn(move || {
                let history = load_startup_sessions(&dir);
                let _ = tx.send(history);
                ctx.request_repaint();
            });
        panel
    }

    pub(super) fn history_loading(&self) -> bool {
        self.startup_history.is_some()
    }

    pub(super) fn queue_startup_send(&mut self) {
        self.startup_send = Some(PendingSend {
            draft: SessionDraft {
                input: self.input.clone(),
                references: self.references.clone(),
            },
            settings: self.settings.clone(),
        });
    }

    // Run only after the frame's editable composer has processed input. If
    // the user edits the queued prompt, switches the conversation, changes
    // settings, or attempts to close, we never auto-send the obsolete draft.
    pub(super) fn dispatch_startup_send(&mut self, ctx: &Context) {
        let Some(pending) = self.startup_send.as_ref() else {
            return;
        };
        if ctx.input(|i| i.viewport().close_requested())
            || self.input != pending.draft.input
            || self.references != pending.draft.references
            || self.settings != pending.settings
            || !self.untouched_startup
            || self.busy()
        {
            self.startup_send = None;
            return;
        }
        if !self.history_loading() {
            self.startup_send = None;
            self.send(ctx);
        }
    }

    // Called before UI work; unlike join(), try_recv never blocks input.
    pub(super) fn poll_startup(&mut self) -> bool {
        self.poll_history_selection();
        let Some(rx) = &self.startup_history else {
            return true;
        };
        let mut loaded = match rx.try_recv() {
            Ok(loaded) => loaded,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => {
                let mut empty = empty_history();
                empty.log_error = true;
                empty
            }
        };
        self.startup_history = None;
        if self.message == LOADING_SAVE {
            self.message.clear();
        }
        self.log_error = loaded.log_error;
        self.persisted_drafts = loaded.persisted_drafts;
        self.corrupt_draft_recovery_failed = loaded.corrupt_draft_recovery_failed;
        self.sessions = loaded.sessions;
        self.drafts = loaded.drafts;
        self.next_cleanup_at = now_seconds().saturating_add(60);

        if loaded.log_error {
            // A corrupt original cannot be overwritten. Preserve its
            // independent recovery draft and any text typed while loading.
            let mut fresh = SessionDraft {
                input: std::mem::take(&mut self.input),
                references: std::mem::take(&mut self.references),
            };
            if loaded.current.has_content() {
                merge_queued_drafts(&mut fresh, vec![loaded.current]);
            }
            self.input = fresh.input;
            self.references = fresh.references;
            self.message = "AI 会话读取失败，为保护原文件，本次不会覆盖。".into();
            crate::diagnostics::record_error(
                &self.dir,
                "AI 会话读取",
                "会话文件无法解析；原文件已保留",
                &[],
            );
            return true;
        }
        if self.corrupt_draft_recovery_failed {
            self.message.push_str(" 未发送草稿恢复失败，原文件已保留。");
        }

        let old_has_draft = loaded.current.has_content();
        let old_has_content = !loaded.active.log.lines.is_empty()
            || loaded.active.log.has_native_or_legacy()
            || old_has_draft;
        if old_has_content {
            if old_has_draft {
                self.drafts.insert(loaded.active.id, loaded.current);
            }
            // Includes interrupted-run markers and recovered queued drafts.
            // They remain bound to their actual history ID, never replayed.
            // Recovery is a new history activity, so the recovered session
            // cannot be removed by retention before the user sees it.
            if loaded.recovered_run {
                loaded.active.last_activity = now_seconds();
            }
            self.sessions.push(loaded.active);
            self.active_id = loaded.next_id;
            if let Some(next) = loaded.next_id.checked_add(1) {
                self.next_id = next;
            } else {
                self.log_error = true;
                self.message = "会话 ID 已耗尽，已保护原会话文件。".into();
            }
        } else {
            // An already-blank persisted active session is safe to reuse.
            self.active_id = loaded.active.id;
            self.next_id = loaded.next_id;
        }
        self.last_activity = now_seconds();
        // Don't write a new empty session, even when recovering an interrupted
        // one. The next deliberate send/switch persists the complete snapshot.
        true
    }

    pub(super) fn current_composer_dirty(&self) -> bool {
        !self.recall.persisted_input(&self.input).is_empty() || !self.references.is_empty()
    }

    pub(super) fn startup_is_pristine(&self) -> bool {
        self.untouched_startup
            && !self.current_composer_dirty()
            && self.log.lines.is_empty()
            && !self.log.has_native_or_legacy()
            && !self.log.in_flight
            && self.log.queued.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{
        history::{
            load_sessions, ChatHistory, ChatLine, ChatReference, ToolTrace, CRASH_INTERRUPTED,
        },
        storage::atomic_json,
    };
    use eframe::egui::{self, Pos2, RawInput, Rect, Vec2};
    use std::{
        fs, thread,
        time::{Duration, Instant},
    };

    fn log_with_text(text: String) -> ChatLog {
        let mut log = ChatLog::default();
        log.lines.push(ChatLine {
            role: "user".into(),
            text,
            references: vec![],
            trace: None,
        });
        log
    }

    fn finish_loading(panel: &mut ChatPanel) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !panel.poll_startup() {
            assert!(Instant::now() < deadline, "history loader did not respond");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn startup_large_history_is_not_rendered_or_rewritten_and_recovers_old_session_on_selection() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("ai-chat.json");
        let first_prompt = "历史消息";
        let mut active = log_with_text(first_prompt.into());
        active.lines.push(ChatLine {
            role: "assistant".into(),
            text: "历史长回复".repeat(95_000),
            references: vec![],
            trace: None,
        });
        active.lines.push(ChatLine {
            role: "tool".into(),
            text: "外部工具".into(),
            references: vec![],
            trace: Some(ToolTrace {
                call_id: "fixture-call".into(),
                name: "call_mcp_tool".into(),
                subject: "sample".into(),
                args: "{}".into(),
                result: String::new(),
                state: "running".into(),
                task: None,
            }),
        });
        active.in_flight = true;
        active.queued.push(SessionDraft {
            input: "未发送插入消息".into(),
            references: vec![],
        });
        atomic_json(
            &path,
            &ChatHistory {
                version: 1,
                active_id: 7,
                next_id: 8,
                sessions: vec![ChatSession {
                    id: 7,
                    last_activity: now_seconds(),
                    log: active,
                }],
                drafts: HashMap::from([(
                    7,
                    SessionDraft {
                        input: "原来的草稿".into(),
                        references: vec![],
                    },
                )]),
            },
        )
        .unwrap();
        let bytes = fs::read(&path).unwrap();
        assert!(bytes.len() > 1_000_000);
        let ctx = Context::default();
        crate::theme::configure(&ctx);
        let mut panel = ChatPanel::load_for_startup(d.path().to_owned(), &ctx);
        // Loader cannot mutate panel until GUI adoption. Even if it already
        // parsed the file, the first frame has no old transcript.
        assert!(panel.history_loading());
        assert!(panel.log.lines.is_empty());
        assert!(panel.input.is_empty());
        assert!(
            panel.request_close(),
            "clean pending startup may close safely"
        );
        assert!(panel.prepare_update_restart());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        finish_loading(&mut panel);
        assert_eq!(panel.active_id, 8);
        assert_eq!(panel.next_id, 9);
        assert!(panel.log.lines.is_empty() && !panel.log.has_native_or_legacy());
        assert!(panel.input.is_empty() && !panel.busy());
        assert_eq!(panel.sessions.len(), 1);
        assert_eq!(panel.sessions[0].id, 7);
        assert!(panel.request_close() && panel.prepare_update_restart());
        assert_eq!(fs::read(&path).unwrap(), bytes);

        panel.switch_to(7);
        assert_eq!(panel.active_id, 7);
        assert_eq!(panel.log.lines[0].text, first_prompt);
        assert_eq!(panel.input, "未发送插入消息\n\n原来的草稿");
        assert!(panel
            .log
            .lines
            .iter()
            .any(|line| line.text == CRASH_INTERRUPTED));
        assert_eq!(
            panel.log.lines[2].trace.as_ref().unwrap().state,
            "cancelled"
        );
        assert!(!panel.log.in_flight && panel.log.queued.is_empty() && !panel.busy());
    }

    #[test]
    fn slow_history_never_blocks_ui_typing_or_loses_first_input_and_prevents_unsafe_saves() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("ai-chat.json");
        atomic_json(&path, &log_with_text("旧对话".into())).unwrap();
        let original = fs::read(&path).unwrap();
        let (tx, rx) = mpsc::channel();
        let mut panel = ChatPanel::fresh_startup(d.path().to_owned(), rx);
        let ctx = Context::default();
        crate::theme::configure(&ctx);
        let frame = |panel: &mut ChatPanel, events: Vec<egui::Event>| {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1360., 860.))),
                    events,
                    ..Default::default()
                },
                |ctx| panel.show(ctx),
            )
        };
        frame(&mut panel, vec![]);
        frame(&mut panel, vec![egui::Event::Text("新问题".into())]);
        assert_eq!(panel.input, "新问题", "typing while loader is blocked");
        panel.send(&ctx);
        assert_eq!(panel.input, "新问题");
        assert!(!panel.busy());
        assert!(
            !panel.request_close(),
            "dirty provisional draft must not be dropped"
        );
        assert!(!panel.prepare_update_restart());
        assert!(!panel.save_log());
        assert_eq!(fs::read(&path).unwrap(), original);

        tx.send(load_startup_sessions(d.path())).unwrap();
        panel.poll();
        assert!(panel.log.lines.is_empty());
        assert_eq!(panel.input, "新问题");
        assert_eq!(panel.active_id, 2);
        assert!(
            panel.prepare_update_restart(),
            "now all history and typed draft can safely save"
        );
        let loaded = load_sessions(d.path());
        assert_eq!(loaded.active.id, 2);
        assert_eq!(loaded.current.input, "新问题");
        assert_eq!(loaded.sessions[0].id, 1);
        assert_eq!(
            crate::chat::history::session_title(&loaded.sessions[0].log),
            "旧对话"
        );
        assert!(loaded.sessions[0].log.lines.is_empty());
    }

    #[test]
    fn queued_early_send_waits_for_history_and_requires_unchanged_draft() {
        for edit in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let (tx, rx) = mpsc::channel();
            let mut panel = ChatPanel::fresh_startup(d.path().to_owned(), rx);
            let ctx = Context::default();
            // A deliberately missing executable proves that dispatch happened,
            // without making a network request or consuming any API quota.
            panel.settings.codex_path = d
                .path()
                .join("missing-codex.exe")
                .to_string_lossy()
                .into_owned();
            panel.input = "早期输入".into();
            panel.send(&ctx);
            assert!(panel.startup_send.is_some());
            assert!(!panel.settings_request);
            panel.dispatch_startup_send(&ctx);
            assert!(panel.startup_send.is_some());

            if edit {
                panel.input.push_str("已修改");
                panel.dispatch_startup_send(&ctx);
                assert!(panel.startup_send.is_none());
            }
            tx.send(load_startup_sessions(d.path())).unwrap();
            panel.poll_startup();
            panel.dispatch_startup_send(&ctx);
            assert!(panel.startup_send.is_none());
            assert_eq!(panel.settings_request, !edit);
            assert_eq!(
                panel.input,
                if edit {
                    "早期输入已修改"
                } else {
                    "早期输入"
                }
            );
            assert!(!panel.busy());
        }
    }

    #[test]
    fn corrupt_history_during_background_startup_never_overwrites_source() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("ai-chat.json");
        fs::write(&path, b"not valid history").unwrap();
        let (tx, rx) = mpsc::channel();
        let mut panel = ChatPanel::fresh_startup(d.path().to_owned(), rx);
        panel.input = "需要保留".into();
        panel
            .references
            .push(ChatReference::Note(crate::notes::NoteExcerpt {
                id: 3,
                title: "fixture".into(),
                start_line: 1,
                end_line: 1,
                text: "note".into(),
            }));
        tx.send(load_startup_sessions(d.path())).unwrap();
        assert!(panel.poll_startup());
        assert!(panel.log_error);
        assert!(panel.prepare_update_restart());
        assert_eq!(fs::read(&path).unwrap(), b"not valid history");
        let loaded = load_sessions(d.path());
        assert_eq!(loaded.current.input, "需要保留");
        assert_eq!(loaded.current.references.len(), 1);
    }
}
