//! Regression suite for chat storage, recovery, bridge and egui rendering.
use super::agent::{build_user_prompt, ToolOp, ToolRequest, WorkerEvent, UPDATE_INTERRUPTED};
use super::config::{Settings, DEFAULT_PROMPT, SETTINGS_FILE, SETTINGS_RECOVERY_FILE};
use super::history::{
    load_history, now_seconds, session_title, ChatHistory, ChatLine, ChatLog, ChatReference,
    ChatSession, SessionDraft,
};
use super::storage::atomic_json;
use super::ui::{chat_input, markdown_blocks, render_code_block, user_bubble, MarkdownBlock};
use super::ChatPanel;
use eframe::egui::{self, Context, Rect, Vec2};
use serde_json::json;
use std::{collections::HashMap, fs, path::PathBuf, sync::mpsc};
use tokio::sync::oneshot;

#[test]
fn config_and_history_without_secret_leak() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("ai.json");
    let s = Settings {
        model: "model".into(),
        system_prompt: "自定义提示语".into(),
        ..Default::default()
    };
    s.save(&p).unwrap();
    assert_eq!(Settings::load(&p).unwrap().model, "model");
    assert_eq!(Settings::load(&p).unwrap().system_prompt, "自定义提示语");
    fs::write(dir.path().join("ai-settings.json"),r#"{"base_url":"https://example.com/v1","model":"old","protected_key":[1,2,3],"system_prompt":"旧提示语","full_access":true,"history_days":17}"#).unwrap();
    let legacy = fs::read(dir.path().join("ai-settings.json")).unwrap();
    let migrated = super::config::load_config(dir.path()).settings;
    assert_eq!(migrated.system_prompt, "旧提示语");
    assert_eq!(migrated.history_days, 17);
    assert!(migrated.model.is_empty());
    assert!(!migrated.full_access);
    migrated.save(&dir.path().join(SETTINGS_FILE)).unwrap();
    assert_eq!(
        fs::read(dir.path().join("ai-settings.json")).unwrap(),
        legacy
    );
    assert!(!fs::read_to_string(dir.path().join(SETTINGS_FILE))
        .unwrap()
        .contains("protected_key"));
    assert_eq!(Settings::default().system_prompt, DEFAULT_PROMPT);
    let c = ChatLog::default();
    atomic_json(&dir.path().join("chat.json"), &c).unwrap();
    let _: ChatLog =
        serde_json::from_slice(&fs::read(dir.path().join("chat.json")).unwrap()).unwrap();
}

fn test_log(title: &str) -> ChatLog {
    let mut log = ChatLog::default();
    log.lines.push(ChatLine {
        role: "user".into(),
        text: title.into(),
        references: vec![],
        trace: None,
    });
    log
}
#[test]
fn legacy_session_migrates_without_startup_write_switches_and_survives_restart() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("ai-chat.json");
    atomic_json(&p, &test_log("历史对话")).unwrap();
    let before = fs::read(&p).unwrap();
    let mut chat = ChatPanel::load(d.path().to_path_buf());
    assert_eq!(session_title(&chat.log), "历史对话");
    assert_eq!(fs::read(&p).unwrap(), before);
    let id = chat.active_id;
    let old_activity = chat.last_activity;
    chat.input = "未发送内容".into();
    chat.new_session();
    assert_ne!(chat.active_id, id);
    assert!(chat.log.lines.is_empty());
    assert!(chat.input.is_empty());
    chat.log = test_log("第二个对话");
    chat.last_activity = now_seconds();
    chat.save_log();
    let second = chat.active_id;
    chat.switch_to(id);
    assert_eq!(session_title(&chat.log), "历史对话");
    assert_eq!(chat.last_activity, old_activity);
    assert_eq!(chat.input, "未发送内容");
    chat.switch_to(second);
    assert_eq!(session_title(&chat.log), "第二个对话");
    assert!(chat.input.is_empty());
    let loaded = ChatPanel::load(d.path().to_path_buf());
    assert_eq!(loaded.active_id, second);
    assert_eq!(loaded.sessions.len(), 1);
    assert_eq!(session_title(&loaded.sessions[0].log), "历史对话");
    assert_eq!(session_title(&loaded.log), "第二个对话");
}

#[test]
fn session_history_selector_switches_visible_conversation() {
    let d = tempfile::tempdir().unwrap();
    let mut panel = ChatPanel::load(d.path().to_path_buf());
    panel.log = test_log("第一会话");
    let old_id = panel.active_id;
    panel.new_session();
    panel.log = test_log("第二会话");
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let size = Vec2::new(1360., 860.);
    let frame = |panel: &mut ChatPanel, events: Vec<egui::Event>| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| panel.show(ctx),
        )
    };
    fn label(s: &egui::Shape, needle: &str) -> Option<egui::Pos2> {
        match s {
            egui::Shape::Text(t) if t.galley.text().starts_with(needle) => {
                Some(t.pos + t.galley.rect.size() * 0.5)
            }
            egui::Shape::Vec(v) => v.iter().find_map(|s| label(s, needle)),
            _ => None,
        }
    }
    let click = |panel: &mut ChatPanel, pos: egui::Pos2| {
        for pressed in [true, false] {
            frame(
                panel,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    };
    frame(&mut panel, vec![]);
    frame(&mut panel, vec![]);
    // Click the actual native history dropdown's painted chevron hit rect.
    // The prior conversation is not an open tab and must come from history.
    let combo = ctx
        .data(|d| d.get_temp::<Rect>(egui::Id::new("history-dropdown-test-rect")))
        .expect("history dropdown hit area")
        .center();
    click(&mut panel, combo);
    let out = frame(&mut panel, vec![]);
    let archived = out
        .shapes
        .iter()
        .find_map(|s| label(&s.shape, "第一会话 · "))
        .expect("previous session in the popup");
    click(&mut panel, archived);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while panel.history_selection_loading() {
        panel.poll_history_selection();
        assert!(
            std::time::Instant::now() < deadline,
            "history selection timeout"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(panel.active_id, old_id);
    assert_eq!(session_title(&panel.log), "第一会话");
}
#[test]
fn forced_update_cancels_active_worker_and_restores_all_session_drafts() {
    let d = tempfile::tempdir().unwrap();
    let mut panel = ChatPanel::load(d.path().to_path_buf());
    let inactive = panel.active_id;
    let note = crate::notes::NoteExcerpt {
        id: 9,
        title: "历史笔记".into(),
        start_line: 1,
        end_line: 2,
        text: "原始内容".into(),
    };
    panel.input = "历史会话未发送".into();
    panel.add_note_context(note.clone());
    panel.new_session();
    let active = panel.active_id;
    let project = crate::project::ProjectExcerpt {
        id: 7,
        title: "测试项目".into(),
        path: "父节点 / 测试项目".into(),
        text: "原始属性".into(),
    };
    panel.log = test_log("正在回答的问题");
    panel.input = "当前未发送草稿".into();
    panel.add_project_context(project.clone());
    panel.sessions[0].last_activity = now_seconds() - 90 * 86400;
    let (tx, rx) = mpsc::channel();
    let (cancel, mut cancelled) = oneshot::channel();
    panel.rx = Some(rx);
    panel.cancel = Some(cancel);
    panel.streaming = "已经接收".into();
    let (reply, mut rejected) = oneshot::channel();
    tx.send(WorkerEvent::Text("的部分回复".into())).unwrap();
    tx.send(WorkerEvent::ToolStarted {
        call_id: "test-run".into(),
        name: "write_note".into(),
        args: "{}".into(),
    })
    .unwrap();
    tx.send(WorkerEvent::Request(ToolRequest {
        op: ToolOp::WriteNote {
            id: None,
            title: Some("未批准".into()),
            body: None,
        },
        reply,
    }))
    .unwrap();
    assert!(
        panel.prepare_update_restart(),
        "must not wait for worker completion"
    );
    assert!(cancelled.try_recv().is_ok());
    assert!(rejected.try_recv().unwrap().is_err());
    assert!(
        !panel.busy()
            && !panel.stopping
            && panel.pending.is_empty()
            && panel.take_ready().is_empty()
    );
    assert!(
        tx.send(WorkerEvent::Text("迟到的数据".into())).is_err(),
        "detached worker cannot mutate the GUI"
    );
    assert!(
        panel.prepare_update_restart(),
        "idempotent retry after failed launch"
    );
    let mut restored = ChatPanel::load(d.path().to_path_buf());
    assert_eq!(restored.active_id, active);
    assert_eq!(restored.input, "当前未发送草稿");
    assert_eq!(restored.references, vec![ChatReference::Project(project)]);
    assert!(restored
        .log
        .lines
        .iter()
        .any(|line| line.text == "已经接收的部分回复"));
    assert_eq!(
        restored
            .log
            .lines
            .iter()
            .filter(|line| line.text == UPDATE_INTERRUPTED)
            .count(),
        1
    );
    assert!(restored.log.lines.iter().any(|line| line
        .trace
        .as_ref()
        .is_some_and(|trace| trace.state == "cancelled")));
    assert!(restored
        .log
        .lines
        .iter()
        .any(|l| l.text == "正在回答的问题"));
    restored.switch_to(inactive);
    assert_eq!(restored.input, "历史会话未发送");
    assert_eq!(restored.references, vec![ChatReference::Note(note)]);
    assert!(!restored.busy(), "new runs remain possible after recovery");
}
#[test]
fn forced_update_keeps_already_completed_queued_worker_result() {
    let d = tempfile::tempdir().unwrap();
    let mut panel = ChatPanel::load(d.path().to_path_buf());
    panel.log = test_log("问题");
    let (tx, rx) = mpsc::channel();
    panel.rx = Some(rx);
    tx.send(WorkerEvent::TextComplete("完整回复".into()))
        .unwrap();
    tx.send(WorkerEvent::Done(None)).unwrap();
    assert!(panel.prepare_update_restart());
    let restored = ChatPanel::load(d.path().to_path_buf());
    assert!(restored.log.lines.iter().any(|l| l.text == "完整回复"));
    assert!(!restored
        .log
        .lines
        .iter()
        .any(|l| l.text == UPDATE_INTERRUPTED));
}
#[test]
fn forced_update_recovers_incomplete_ai_settings_and_cancel_keeps_draft_in_memory() {
    let d = tempfile::tempdir().unwrap();
    let mut panel = ChatPanel::load(d.path().to_path_buf());
    panel.settings.model = "saved-model".into();
    panel.settings.save(&d.path().join(SETTINGS_FILE)).unwrap();
    panel.begin_settings();
    let draft = panel.setting_draft.as_mut().unwrap();
    draft.model = "未完成模型".into();
    draft.codex_path = "尚未填写完整的路径".into();
    draft.system_prompt = "新提示语".into();
    #[cfg(windows)]
    {
        draft.codex_path = "fixture-secret-not-plaintext".into();
        draft.system_prompt = "recovery-password".into();
    }
    let expected = draft.clone();
    assert!(
        panel.prepare_update_restart(),
        "invalid/incomplete fields preserved rather than committed"
    );
    let recovery = d.path().join(SETTINGS_RECOVERY_FILE);
    assert!(recovery.is_file());
    #[cfg(windows)]
    {
        let raw = fs::read_to_string(&recovery).unwrap();
        assert!(
            !raw.contains("fixture-secret-not-plaintext") && !raw.contains("recovery-password")
        );
    }
    let mut restored = ChatPanel::load(d.path().to_path_buf());
    assert_eq!(restored.settings.model, "saved-model");
    assert!(restored
        .setting_draft
        .as_ref()
        .is_some_and(|d| d == &expected));
    assert!(
        restored.take_settings_request(),
        "recovered settings page should open"
    );
    drop(restored);
    panel.cancel_update_restart();
    assert!(!recovery.exists());
    assert!(panel.setting_draft.as_ref().is_some_and(|d| d == &expected));
    // Pre-existing/corrupt recovery bytes are never removed by failed updates.
    fs::write(&recovery, b"corrupted recovery").unwrap();
    let mut corrupt = ChatPanel::load(d.path().to_path_buf());
    assert!(corrupt.prepare_update_restart());
    corrupt.cancel_update_restart();
    assert_eq!(fs::read(&recovery).unwrap(), b"corrupted recovery");
}
#[test]
fn forced_update_preserves_unreadable_history_and_composer_in_recovery() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("ai-chat.json");
    fs::write(&path, b"corrupt history").unwrap();
    let mut panel = ChatPanel::load(d.path().to_path_buf());
    panel.input = "待恢复的输入".into();
    assert!(panel.log_error && panel.prepare_update_restart());
    assert_eq!(fs::read(&path).unwrap(), b"corrupt history");
    let restored = ChatPanel::load(d.path().to_path_buf());
    assert_eq!(restored.input, "待恢复的输入");
    assert!(restored.log_error);
}
#[test]
fn history_retention_uses_message_activity_and_preserves_current_busy_and_drafts() {
    let d = tempfile::tempdir().unwrap();
    let now = now_seconds();
    let mut settings = Settings::default();
    settings.history_days = 7;
    settings.save(&d.path().join(SETTINGS_FILE)).unwrap();
    let path = d.path().join("ai-chat.json");
    atomic_json(
        &path,
        &ChatHistory {
            version: 1,
            active_id: 1,
            next_id: 4,
            sessions: vec![
                ChatSession {
                    id: 1,
                    last_activity: now - 90 * 86400,
                    log: test_log("当前"),
                },
                ChatSession {
                    id: 2,
                    last_activity: now - 8 * 86400,
                    log: test_log("过期"),
                },
                ChatSession {
                    id: 3,
                    last_activity: now - 2 * 86400,
                    log: test_log("保留"),
                },
            ],
            drafts: HashMap::new(),
        },
    )
    .unwrap();
    let mut chat = ChatPanel::load(d.path().to_path_buf());
    assert_eq!(chat.active_id, 1);
    assert_eq!(chat.sessions.len(), 1);
    assert_eq!(chat.sessions[0].id, 3);
    let (active, rest, _, _) = load_history(&path).unwrap();
    assert_eq!(active.id, 1);
    assert_eq!(rest.len(), 1);
    let (tx, rx) = mpsc::channel();
    chat.rx = Some(rx);
    chat.sessions[0].last_activity = now - 90 * 86400;
    chat.cleanup_history(now);
    assert_eq!(chat.sessions.len(), 1);
    // Busy sessions are now allowed to switch; retention must still protect
    // active and parked runs. Keep this fixture current for the expiry checks.
    assert!(chat.any_busy());
    drop(tx);
    chat.rx = None;
    chat.drafts.insert(
        3,
        SessionDraft {
            input: "未发送草稿".into(),
            references: vec![],
        },
    );
    chat.cleanup_history(now);
    assert_eq!(chat.sessions.len(), 1);
    chat.drafts.clear();
    chat.cleanup_history(now);
    assert!(chat.sessions.is_empty());
    assert_eq!(chat.active_id, 1);
}
#[test]
fn cannot_send_if_history_cannot_be_saved_keeps_composer_draft() {
    let d = tempfile::tempdir().unwrap();
    let mut panel = ChatPanel::load(d.path().to_path_buf());
    panel.settings.model = "test-model".into();
    panel.settings.codex_path = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    panel.input = "保留未发送内容".into();
    // Force an atomic replacement failure without contacting any model.
    fs::create_dir(d.path().join(super::history::INDEX_FILE)).unwrap();
    panel.send(&Context::default());
    assert!(!panel.busy());
    assert_eq!(panel.input, "保留未发送内容");
    assert!(panel.log.lines.is_empty());
    assert!(panel.message.contains("会话保存失败"));
}
#[test]
fn corrupt_history_does_not_get_overwritten() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("ai-chat.json");
    fs::write(&p, b"corrupt").unwrap();
    let mut chat = ChatPanel::load(d.path().to_path_buf());
    assert!(chat.log_error);
    chat.new_session();
    chat.save_log();
    assert_eq!(fs::read(&p).unwrap(), b"corrupt");
}
#[test]
fn code_blocks_preserve_literal_code_and_copy_at_widget() {
    let code = r#"curl -X POST "https://example.com" \
  -H "Content-Type: application/json" \
  -d '{"name":"**demo**"}'
"#;
    let source = format!("before\n\n```bash\n{code}```\n\n| a | b |\n|---|---|\n| x | y |\n");
    let blocks = markdown_blocks(&source);
    assert_eq!(blocks.len(), 2);
    assert_eq!(
        blocks[0].1,
        MarkdownBlock::Code {
            language: "bash".into(),
            code: code.into()
        }
    );
    assert_eq!(blocks[1].1, MarkdownBlock::Table);
    assert_eq!(
        markdown_blocks("```sh\necho test").len(),
        1,
        "streaming incomplete fence"
    );
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let size = Vec2::new(350., 400.);
    let frame = |events: Vec<egui::Event>| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .show(ctx, |ui| render_code_block(ui, 0, "bash", code));
            },
        )
    };
    frame(vec![]);
    let output = frame(vec![]);
    fn copy_position(s: &egui::Shape) -> Option<egui::Pos2> {
        match s {
            egui::Shape::Text(t) if t.galley.text() == "复制" => {
                Some(t.pos + t.galley.rect.size() * 0.5)
            }
            egui::Shape::Vec(v) => v.iter().find_map(copy_position),
            _ => None,
        }
    }
    let pos = output
        .shapes
        .iter()
        .find_map(|s| copy_position(&s.shape))
        .expect("copy button visible");
    frame(vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    let out = frame(vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    assert!(
        out.platform_output
            .commands
            .iter()
            .any(|c| matches!(c,egui::OutputCommand::CopyText(text) if text==code)),
        "copy preserves exact text, including line continuations"
    );
}
#[test]
fn write_requests_wait_for_explicit_confirmation_and_stop_cancels() {
    let d = tempfile::tempdir().unwrap();
    let mut panel = ChatPanel::load(d.path().to_path_buf());
    panel.settings.full_access = false;
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let (tx, rx) = mpsc::channel();
    panel.rx = Some(rx);
    let (reply, mut result) = oneshot::channel();
    tx.send(WorkerEvent::Request(ToolRequest {
        op: ToolOp::WriteNote {
            id: None,
            title: Some("test".into()),
            body: Some("body".into()),
        },
        reply,
    }))
    .unwrap();
    panel.poll();
    assert!(panel.take_ready().is_empty());
    assert_eq!(panel.pending.len(), 1);
    let size = egui::Vec2::new(1300., 800.);
    let frame = |panel: &mut ChatPanel, events: Vec<egui::Event>| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| panel.show(ctx),
        )
    };
    fn find(s: &egui::Shape) -> Option<egui::Pos2> {
        match s {
            egui::Shape::Text(t) if t.galley.text() == "确认执行" => {
                Some(t.pos + t.galley.rect.size() * 0.5)
            }
            egui::Shape::Vec(v) => v.iter().find_map(find),
            _ => None,
        }
    }
    frame(&mut panel, vec![]);
    let out = frame(&mut panel, vec![]);
    let pos = out
        .shapes
        .iter()
        .find_map(|s| find(&s.shape))
        .expect("approval button visible");
    for pressed in [true, false] {
        frame(
            &mut panel,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    let mut ready = panel.take_ready();
    assert_eq!(ready.len(), 1);
    ready.pop().unwrap().finish(Ok(json!({"saved":true})));
    assert_eq!(result.try_recv().unwrap().unwrap()["saved"], true);
    let (reply, mut result) = oneshot::channel();
    tx.send(WorkerEvent::Request(ToolRequest {
        op: ToolOp::WriteNote {
            id: None,
            title: None,
            body: None,
        },
        reply,
    }))
    .unwrap();
    panel.poll();
    panel.cancel_run();
    assert!(panel.take_ready().is_empty());
    assert!(result.try_recv().unwrap().is_err());
}
#[test]
fn full_access_passes_writes_to_gui_without_approval_and_references_are_not_sent() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = ChatPanel::load(dir.path().to_path_buf());
    panel.settings.full_access = true;
    let (tx, rx) = mpsc::channel();
    panel.rx = Some(rx);
    let (reply, mut result) = oneshot::channel();
    tx.send(WorkerEvent::Request(ToolRequest {
        op: ToolOp::WriteNote {
            id: None,
            title: Some("new".into()),
            body: None,
        },
        reply,
    }))
    .unwrap();
    panel.poll();
    assert!(panel.pending.is_empty());
    let mut ready = panel.take_ready();
    assert_eq!(ready.len(), 1);
    ready.pop().unwrap().finish(Ok(json!({"saved":true})));
    assert!(result.try_recv().unwrap().is_ok());
    panel.rx = None;
    let excerpt = crate::notes::NoteExcerpt {
        id: 9,
        title: "联调记录".into(),
        start_line: 3,
        end_line: 5,
        text: "原文🙂\nabc".into(),
    };
    panel.visible = false;
    panel.add_note_context(excerpt.clone());
    panel.add_note_context(excerpt.clone());
    assert!(panel.visible);
    assert!(!panel.busy());
    assert_eq!(panel.references, vec![ChatReference::Note(excerpt.clone())]);
    assert!(panel.input.is_empty());
    let prompt = build_user_prompt("总结", &panel.references);
    assert!(prompt.contains("联调记录（ID 9），第 3-5 行"));
    assert!(prompt.contains(&excerpt.text));
    assert!(prompt.starts_with("总结"));
    let line = ChatLine {
        role: "user".into(),
        text: "总结".into(),
        references: vec![ChatReference::Note(excerpt)],
        trace: None,
    };
    let saved: ChatLine = serde_json::from_str(&serde_json::to_string(&line).unwrap()).unwrap();
    assert_eq!(saved.references, line.references);
    let old: ChatLine = serde_json::from_str(r#"{"role":"user","text":"旧对话"}"#).unwrap();
    assert!(old.references.is_empty());
}
#[test]
fn project_reference_is_a_distinct_legacy_compatible_context() {
    let d = tempfile::tempdir().unwrap();
    let mut panel = ChatPanel::load(d.path().to_path_buf());
    let excerpt = crate::project::ProjectExcerpt {
        id: 7,
        title: "测试环境".into(),
        path: "短信平台 / 测试环境".into(),
        text: "API 地址 = https://example.com".into(),
    };
    panel.visible = false;
    panel.add_project_context(excerpt.clone());
    panel.add_project_context(excerpt.clone());
    assert!(panel.visible && !panel.busy());
    assert_eq!(panel.references, vec![ChatReference::Project(excerpt)]);
    assert!(panel.input.is_empty());
    let prompt = build_user_prompt("总结", &panel.references);
    assert!(prompt.contains("短信平台 / 测试环境（ID 7）"));
    assert!(prompt.contains("API 地址"));
    let line = ChatLine {
        role: "user".into(),
        text: String::new(),
        references: panel.references.clone(),
        trace: None,
    };
    let parsed: ChatLine = serde_json::from_value(serde_json::to_value(&line).unwrap()).unwrap();
    assert_eq!(parsed.references, line.references);
    let old:ChatLine=serde_json::from_str(r#"{"role":"user","text":"旧笔记","references":[{"id":9,"title":"旧版","start_line":1,"end_line":2,"text":"原文"}]}"#).unwrap();
    assert!(matches!(&old.references[0],ChatReference::Note(v) if v.id==9&&v.text=="原文"));
}
#[test]
fn enter_sends_shift_enter_inserts_newline_and_ime_does_not_send() {
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let mut text = "hello".to_owned();
    let mut ime = false;
    let mut focus = true;
    let mut frame = |events: Vec<egui::Event>, modifiers: egui::Modifiers| {
        let mut send = false;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400., 300.),
                )),
                events,
                modifiers,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    send = chat_input(ui, &mut text, true, &mut ime, &mut focus, false);
                });
            },
        );
        send
    };
    let enter = |modifiers, pressed| egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    };
    assert!(!frame(vec![], egui::Modifiers::NONE));
    assert!(!frame(
        vec![enter(egui::Modifiers::SHIFT, true)],
        egui::Modifiers::SHIFT
    ));
    frame(
        vec![enter(egui::Modifiers::SHIFT, false)],
        egui::Modifiers::SHIFT,
    );
    assert!(!frame(
        vec![
            egui::Event::Ime(egui::ImeEvent::Enabled),
            egui::Event::Ime(egui::ImeEvent::Preedit("中".into())),
            enter(egui::Modifiers::NONE, true)
        ],
        egui::Modifiers::NONE
    ));
    frame(
        vec![enter(egui::Modifiers::NONE, false)],
        egui::Modifiers::NONE,
    );
    assert!(!frame(
        vec![
            egui::Event::Ime(egui::ImeEvent::Commit("中文".into())),
            enter(egui::Modifiers::NONE, true)
        ],
        egui::Modifiers::NONE
    ));
    frame(
        vec![enter(egui::Modifiers::NONE, false)],
        egui::Modifiers::NONE,
    );
    assert!(frame(
        vec![enter(egui::Modifiers::NONE, true)],
        egui::Modifiers::NONE
    ));
    drop(frame);
    assert!(
        text.contains('\n'),
        "Shift+Enter must insert newline: {text:?}"
    );
}
#[test]
fn markdown_table_renders_cells_instead_of_pipe_delimiters_and_ui_hides_sender_tags() {
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let dir = tempfile::tempdir().unwrap();
    let mut panel = ChatPanel::load(dir.path().to_path_buf());
    panel.log.lines.push(ChatLine {
        role: "user".into(),
        text: "列出笔记".into(),
        references: vec![],
        trace: None,
    });
    panel.log.lines.push(ChatLine{role:"assistant".into(),text:"# 笔记\n\n| ID | 标题 | 摘要 | 时间 |\n|---|---|---|---|\n| 1 | 工作记录 | 第一条 | 12-25 |\n\n- **正文**\n\n```text\n示例代码\n```".into(),references:vec![],trace:None});
    let size = egui::vec2(1360., 860.);
    let render = |panel: &mut ChatPanel| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |ctx| panel.show(ctx),
        )
    };
    render(&mut panel);
    let out = render(&mut panel);
    fn texts(s: &egui::Shape, v: &mut Vec<String>) {
        match s {
            egui::Shape::Text(t) => v.push(t.galley.text().into()),
            egui::Shape::Vec(xs) => {
                for x in xs {
                    texts(x, v)
                }
            }
            _ => {}
        }
    }
    let mut found = vec![];
    for shape in &out.shapes {
        texts(&shape.shape, &mut found);
    }
    assert!(found.iter().any(|s| s == "标题"), "{found:?}");
    assert!(found.iter().any(|s| s == "工作记录"));
    assert!(!found.iter().any(|s| s.contains("|---")));
    assert!(!found.iter().any(|s| s == "你" || s == "AI"));
    assert!(found.iter().any(|s| s == "确认模式"));
}
#[test]
fn approved_layout_renders_right_aligned_bubbles_and_expandable_tool_cards() {
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let line = ChatLine {
        role: "user".into(),
        text: "短消息".into(),
        references: vec![],
        trace: None,
    };
    let mut bubble = Rect::NOTHING;
    let mut area = Rect::NOTHING;
    let _ = ctx.run(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(500., 400.))),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default()
                .show(ctx, |ui| {
                    area = ui.available_rect_before_wrap();
                    bubble = user_bubble(ui, &line).rect;
                })
                .inner
        },
    );
    assert!(
        bubble.width() < area.width() * 0.8,
        "short messages must not span the whole pane: {bubble:?} {area:?}"
    );
    assert!(
        (bubble.right() - area.right()).abs() < 4.,
        "user bubble must align right: {bubble:?} {area:?}"
    );
    let d = tempfile::tempdir().unwrap();
    let mut panel = ChatPanel::load(d.path().to_path_buf());
    panel.record_tool_start(
        "call1".into(),
        "create_task".into(),
        r#"{"title":"接口联调"}"#.into(),
    );
    panel.record_tool_finish(
        "call1".into(),
        "create_task".into(),
        r#"{"id":3,"title":"接口联调","status":"待办","saved":true}"#.into(),
        false,
    );
    let trace = panel.log.lines[0].trace.as_ref().unwrap();
    assert_eq!(trace.subject, "接口联调");
    assert_eq!(trace.task.as_ref().unwrap().id, 3);
    assert_eq!(panel.log.lines.len(), 1, "start/result should coalesce");
    let loaded: ChatLine =
        serde_json::from_value(serde_json::to_value(&panel.log.lines[0]).unwrap()).unwrap();
    assert_eq!(loaded.trace.unwrap().task.unwrap().id, 3);
    let old: ChatLine = serde_json::from_str(r#"{"role":"tool","text":"旧工具"}"#).unwrap();
    assert!(old.trace.is_none());
    panel.log.lines.push(ChatLine {
        role: "assistant".into(),
        text: "已创建接口联调任务。".into(),
        references: vec![],
        trace: None,
    });
    let frame = |panel: &mut ChatPanel, events: Vec<egui::Event>| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1440., 860.),
                )),
                events,
                ..Default::default()
            },
            |ctx| panel.show(ctx),
        )
    };
    fn pos(s: &egui::Shape, needle: &str) -> Option<egui::Pos2> {
        match s {
            egui::Shape::Text(t) if t.galley.text() == needle => {
                Some(t.pos + t.galley.rect.size() * 0.5)
            }
            egui::Shape::Vec(v) => v.iter().find_map(|s| pos(s, needle)),
            _ => None,
        }
    }
    let click = |panel: &mut ChatPanel, point: egui::Pos2| {
        for pressed in [true, false] {
            frame(
                panel,
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    };
    frame(&mut panel, vec![]);
    let out = frame(&mut panel, vec![]);
    let tool = out
        .shapes
        .iter()
        .find_map(|s| pos(&s.shape, "新建任务 · 接口联调"))
        .unwrap();
    click(&mut panel, tool);
    assert!(panel.expanded_tools.contains(&0));
    let out = frame(&mut panel, vec![]);
    assert!(out.shapes.iter().any(|s| pos(&s.shape, "参数").is_some()));
    click(&mut panel, tool);
    assert!(panel.expanded_tools.is_empty());
    let out = frame(&mut panel, vec![]);
    let card = out
        .shapes
        .iter()
        .find_map(|s| pos(&s.shape, "接口联调"))
        .unwrap();
    click(&mut panel, card);
    assert_eq!(panel.take_open_task(), Some(3));
}
#[test]
fn optional_chat_snapshot() {
    use crate::{
        app::{test_app, Module},
        theme::configure,
        todo::Database,
    };
    let Some(dir) = std::env::var_os("TODO_UI_SNAPSHOT").map(PathBuf::from) else {
        return;
    };
    fs::create_dir_all(&dir).unwrap();
    let sandbox = tempfile::tempdir().unwrap();
    let ctx = Context::default();
    configure(&ctx);
    let mut chat = ChatPanel::load(sandbox.path().to_path_buf());
    let mut tabs = vec![];
    for title in ["项目巡检", "接口文档整理"] {
        tabs.push(chat.active_id);
        chat.log.lines.push(ChatLine {
            role: "user".into(),
            text: title.into(),
            references: vec![],
            trace: None,
        });
        chat.new_session();
    }
    tabs.insert(0, chat.active_id);
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("chat-open-session-tabs"), tabs));
    chat.settings.full_access = true;
    chat.log.lines.push(ChatLine {
        role: "user".into(),
        text: "查询一下测试环境今天的赠送接口调用，并汇总结果。".into(),
        references: vec![],
        trace: None,
    });
    for (call, server, tool, subject) in [
        ("read1", "sls", "query", "查询接口日志"),
        ("read2", "dbx", "summary", "读取结果并汇总"),
    ] {
        let name = format!("MCP {server} / {tool}");
        chat.record_tool_start(
            call.into(),
            name.clone(),
            json!({"query":subject}).to_string(),
        );
        chat.record_tool_finish(call.into(), name, json!({"status":"ok"}).to_string(), false);
    }
    chat.log.lines.push(ChatLine {
        role: "assistant".into(),
        text: r#"## 今日接口调用情况

测试环境共发现 3 次请求，全部返回成功。以下为示例汇总：

| 时间 | 接口 | HTTP 状态 | 业务结果 | 耗时 |
|---|---|---|---|---|
| 09:30:12 | freePlanApply | 200 | 成功 | 523 ms |
| 11:18:06 | freePlanApply | 200 | 成功 | 614 ms |
| 14:52:31 | freePlanApply | 200 | 成功 | 487 ms |

### 响应示例

```json
{
  "resultCode": 60000,
  "message": "success"
}
```

### 结论

- 接口成功率 100%。
- 暂未发现签名或参数校验失败。
- 建议保留日志作为联调记录。"#
            .into(),
        references: vec![],
        trace: None,
    });
    let mut app = test_app(
        Module::Todo,
        sandbox.path().to_path_buf(),
        Database::default(),
    );
    app.chat = chat;
    app.chat.visible = true;
    app.nav_compact = true;
    let size = Vec2::new(1600., 940.);
    let mut updates = vec![];
    let mut final_meshes = vec![];
    for i in 0..4 {
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        raw.viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.5);
        let output = ctx.run(raw, |ctx| {
            app.status_bar(ctx, chrono::Local::now());
            app.navigation(ctx);
            if i == 0 {
                let available = ctx.available_rect();
                let rect = Rect::from_min_max(
                    egui::pos2(available.left() + 6., available.top()),
                    available.max,
                );
                ctx.data_mut(|d| {
                    d.insert_persisted(
                        egui::Id::new("right-workspace"),
                        egui::containers::panel::PanelState { rect },
                    )
                });
            }
            app.right.show(ctx, &mut app.chat);
            egui::CentralPanel::default().show(ctx, |_| {});
        });
        for (n, (id, delta)) in output.textures_delta.set.into_iter().enumerate() {
            let size = delta.image.size();
            let pixels: Vec<u8> = match delta.image {
                egui::ImageData::Color(im) => im.pixels.iter().flat_map(|p| p.to_array()).collect(),
                egui::ImageData::Font(im) => {
                    im.srgba_pixels(None).flat_map(|p| p.to_array()).collect()
                }
            };
            let file = format!("chat-texture-{i}-{n}.rgba");
            fs::write(dir.join(&file), pixels).unwrap();
            updates.push(json!({"id":format!("{id:?}"),"pos":delta.pos,"size":size,"file":file}));
        }
        final_meshes=ctx.tessellate(output.shapes,output.pixels_per_point).into_iter().filter_map(|p|{
            if let egui::epaint::Primitive::Mesh(m)=p.primitive{
                let vertices:Vec<_>=m.vertices.iter().map(|v|json!([v.pos.x,v.pos.y,v.uv.x,v.uv.y,v.color.to_array()])).collect();
                Some(json!({"clip":[p.clip_rect.min.x,p.clip_rect.min.y,p.clip_rect.max.x,p.clip_rect.max.y],"id":format!("{:?}",m.texture_id),"vertices":vertices,"indices":m.indices}))
            }else{None}
        }).collect();
    }
    fs::write(
        dir.join("scene-chat.json"),
        serde_json::to_vec(
            &json!({"updates":updates,"meshes":final_meshes,"width":1600,"height":940}),
        )
        .unwrap(),
    )
    .unwrap();
}
