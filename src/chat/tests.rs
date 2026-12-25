//! Regression suite for chat storage, recovery, bridge and egui rendering.
use super::agent::{
    build_user_prompt, run_agent, safe_error, Bridge, ToolOp, ToolRequest, WorkerEvent,
    UPDATE_INTERRUPTED,
};
#[cfg(windows)]
use super::config::default_system_prompt;
use super::config::{Settings, DEFAULT_PROMPT, SETTINGS_RECOVERY_FILE};
use super::history::{
    load_history, now_seconds, session_title, ChatHistory, ChatLine, ChatLog, ChatReference,
    ChatSession, SessionDraft,
};
use super::storage::atomic_json;
use super::ui::{chat_input, markdown_blocks, render_code_block, user_bubble, MarkdownBlock};
use super::ChatPanel;
use agentai::{Conversation, Message};
use eframe::egui::{self, Context, Rect, Vec2};
use serde_json::{json, Value};
use std::{collections::HashMap, fs, path::PathBuf, sync::mpsc, time::Duration};
use tokio::sync::oneshot;

#[test]
fn config_and_history_without_secret_leak() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("ai.json");
    let s = Settings {
        base_url: "http://127.0.0.1:8888/v1".into(),
        model: "model".into(),
        api_key: String::new(),
        system_prompt: "自定义提示语".into(),
        full_access: true,
        history_days: 30,
    };
    assert_eq!(s.endpoint().unwrap(), "http://127.0.0.1:8888/v1/");
    s.save(&p).unwrap();
    assert_eq!(Settings::load(&p).unwrap().model, "model");
    assert_eq!(Settings::load(&p).unwrap().system_prompt, "自定义提示语");
    let mut full = s.clone();
    full.base_url = "http://127.0.0.1:8888/v1/responses".into();
    assert_eq!(full.endpoint().unwrap(), s.endpoint().unwrap());
    fs::write(
        &p,
        r#"{"base_url":"https://example.com/v1","model":"old","protected_key":[]}"#,
    )
    .unwrap();
    assert_eq!(Settings::load(&p).unwrap().system_prompt, DEFAULT_PROMPT);
    assert!(Settings::load(&p).unwrap().full_access);
    assert_eq!(Settings::load(&p).unwrap().history_days, 30);
    let mut confirm = s.clone();
    confirm.full_access = false;
    confirm.save(&p).unwrap();
    assert!(!Settings::load(&p).unwrap().full_access);
    let mut bad = s.clone();
    bad.base_url = "file:///tmp/key".into();
    assert!(bad.endpoint().is_err());
    assert!(!safe_error("secret-error", "secret").contains("secret"));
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
    let out = frame(&mut panel, vec![]);
    // The first matching label is the toolbar title, before the message history.
    let combo = out
        .shapes
        .iter()
        .filter_map(|s| label(&s.shape, "第二会话"))
        .min_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap();
    click(&mut panel, combo);
    let out = frame(&mut panel, vec![]);
    let archived = out
        .shapes
        .iter()
        .find_map(|s| label(&s.shape, "第一会话 · "))
        .expect("previous session in the popup");
    click(&mut panel, archived);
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
        .conversation
        .messages
        .iter()
        .any(|m| m.text().as_deref() == Some("正在回答的问题")));
    assert!(restored
        .log
        .conversation
        .messages
        .iter()
        .any(|m| m.text().as_deref() == Some(UPDATE_INTERRUPTED)));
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
    let history = Conversation::from(vec![Message::user("问题"), Message::assistant("完整回复")]);
    tx.send(WorkerEvent::Done(
        history.clone(),
        Some("完整回复".into()),
        None,
    ))
    .unwrap();
    assert!(panel.prepare_update_restart());
    let restored = ChatPanel::load(d.path().to_path_buf());
    assert_eq!(restored.log.conversation, history);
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
    panel
        .settings
        .save(&d.path().join("ai-settings.json"))
        .unwrap();
    panel.begin_settings();
    let draft = panel.setting_draft.as_mut().unwrap();
    draft.model = "未完成模型".into();
    draft.base_url = "尚未填写完整的 URL".into();
    draft.system_prompt = "新提示语".into();
    #[cfg(windows)]
    {
        draft.api_key = "fixture-secret-not-plaintext".into();
        draft.base_url = "https://user:recovery-password@example.com".into();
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
    settings.save(&d.path().join("ai-settings.json")).unwrap();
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
    chat.switch_to(3);
    assert_eq!(chat.active_id, 1, "must not switch during a worker run");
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
    panel.input = "保留未发送内容".into();
    // Force an atomic replacement failure without contacting any model.
    fs::create_dir(d.path().join("ai-chat.json")).unwrap();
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
fn mcp_approval_follows_full_access() {
    let d = tempfile::tempdir().unwrap();
    let mut panel = ChatPanel::load(d.path().to_path_buf());
    assert!(panel.settings.full_access);
    let (tx, rx) = mpsc::channel();
    panel.rx = Some(rx);
    let op = || ToolOp::ApproveMcp {
        server: "local-test".into(),
        tool: "example".into(),
        arguments: json!({"message":"test"}),
    };
    let (reply, mut result) = oneshot::channel();
    tx.send(WorkerEvent::Request(ToolRequest { op: op(), reply }))
        .unwrap();
    panel.poll();
    assert!(
        panel.pending.is_empty(),
        "Full Access never opens MCP approval"
    );
    let mut ready = panel.take_ready();
    assert_eq!(ready.len(), 1);
    ready.pop().unwrap().finish(Ok(json!({"approved":true})));
    assert_eq!(result.try_recv().unwrap().unwrap()["approved"], true);
    panel.settings.full_access = false;
    let (reply, mut result) = oneshot::channel();
    tx.send(WorkerEvent::Request(ToolRequest { op: op(), reply }))
        .unwrap();
    panel.poll();
    assert!(panel.take_ready().is_empty());
    assert_eq!(panel.pending.len(), 1);
    panel.cancel_run();
    assert!(result.try_recv().unwrap().is_err());
}
#[cfg(windows)]
#[test]
fn dpapi_roundtrip() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("settings.json");
    let s = Settings {
        base_url: "https://example.com/v1".into(),
        model: "test".into(),
        api_key: "private-test-key".into(),
        system_prompt: default_system_prompt(),
        full_access: true,
        history_days: 30,
    };
    s.save(&p).unwrap();
    assert!(!fs::read_to_string(&p).unwrap().contains(&s.api_key));
    assert_eq!(Settings::load(&p).unwrap().api_key, s.api_key);
}
#[test]
fn tool_definitions_and_gui_channel() {
    let (tx, rx) = mpsc::channel();
    let bridge = Bridge {
        tx,
        ctx: Context::default(),
        extensions: Default::default(),
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let t = std::thread::spawn(move || rt.block_on(bridge.list_tasks(Some("会议".into()))));
    let WorkerEvent::Request(r) = rx.recv_timeout(Duration::from_secs(5)).unwrap() else {
        panic!("tool request")
    };
    assert!(matches!(&r.op,ToolOp::ListTasks{query} if query=="会议"));
    r.finish(Ok(json!({"total":0})));
    assert_eq!(t.join().unwrap().unwrap(), "{\"total\":0}");
}
#[test]
fn project_write_bridge_respects_permission_and_preserves_properties() {
    let (tx, rx) = mpsc::channel();
    let bridge = Bridge {
        tx,
        ctx: Context::default(),
        extensions: Default::default(),
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let t = std::thread::spawn(move || {
        rt.block_on(bridge.write_project(
            None,
            Some(7),
            Some("测试".into()),
            Some([("api".into(), "example".into())].into()),
        ))
    });
    let WorkerEvent::Request(r) = rx.recv_timeout(Duration::from_secs(5)).unwrap() else {
        panic!("project tool request")
    };
    assert!(
        matches!(&r.op,ToolOp::WriteProject{parent:Some(7),title:Some(title),properties:Some(props),..} if title=="测试"&&props["api"]=="example")
    );
    assert!(r.op.requires_approval(false));
    assert!(!r.op.requires_approval(true));
    r.finish(Ok(json!({"saved":true})));
    assert_eq!(t.join().unwrap().unwrap(), "{\"saved\":true}");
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
    assert!(panel.settings.full_access);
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
    assert!(found.iter().any(|s| s == "Full Access"));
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
        notes::NoteWorkspace,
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
    let mut notes = NoteWorkspace::empty(sandbox.path().join("notes.json"));
    let body="联调目标\n确认接口协议及请求参数，完成端到端测试。\n\n接口清单\nGET /api/v1/messages  拉取消息\nGET /health  健康检查\nPOST /api/v1/tasks  创建任务\n\n待确认事项\n检查鉴权失败和空队列处理。\n记录结果并同步给相关人员。";
    let id = notes
        .agent_write(None, Some("接口联调记录".into()), Some(body.into()))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let mut chat = ChatPanel::load(sandbox.path().to_path_buf());
    chat.settings.model = "gpt-5.2".into();
    chat.log.lines.push(ChatLine {
        role: "user".into(),
        text: "整理一下这篇笔记里的接口。".into(),
        references: vec![],
        trace: None,
    });
    chat.record_tool_start(
        "read1".into(),
        "read_note".into(),
        format!("{{\"id\":{id}}}"),
    );
    chat.record_tool_finish(
        "read1".into(),
        "read_note".into(),
        json!({"id":id,"title":"接口联调记录","body":body}).to_string(),
        false,
    );
    chat.log.lines.push(ChatLine{role:"assistant".into(),text:"笔记中记录了 3 个接口，整理如下：\n\n| 方法 | 路径 | 用途 |\n|---|---|---|\n| GET | /messages | 拉取消息 |\n| GET | /health | 健康检查 |\n| POST | /tasks | 创建任务 |\n\n建议先确认鉴权失败和空队列的处理。".into(),references:vec![],trace:None});
    chat.log.lines.push(ChatLine {
        role: "user".into(),
        text: "把联调工作加到 Todo。".into(),
        references: vec![],
        trace: None,
    });
    chat.record_tool_start(
        "create1".into(),
        "create_task".into(),
        json!({"title":"接口联调"}).to_string(),
    );
    chat.record_tool_finish(
        "create1".into(),
        "create_task".into(),
        json!({"id":1,"title":"接口联调","status":"待办","saved":true}).to_string(),
        false,
    );
    chat.log.lines.push(ChatLine{role:"assistant".into(),text:"已创建「接口联调」任务。\n\n接口测试命令：\n\n```bash\ncurl -sS https://example.com/health \\\n  -H 'Content-Type: application/json'\n```".into(),references:vec![],trace:None});
    chat.references
        .push(ChatReference::Note(crate::notes::NoteExcerpt {
            id,
            title: "接口联调记录".into(),
            start_line: 5,
            end_line: 7,
            text: "GET /api/v1/messages\nGET /health\nPOST /api/v1/tasks".into(),
        }));
    let mut app = test_app(
        Module::Note,
        sandbox.path().to_path_buf(),
        Database::default(),
    );
    app.notes = notes;
    app.chat = chat;
    let size = Vec2::new(1440., 860.);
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
            app.navigation(ctx);
            app.right.show(ctx, &mut app.chat);
            app.notes.show(ctx);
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
            &json!({"updates":updates,"meshes":final_meshes,"width":1440,"height":860}),
        )
        .unwrap(),
    )
    .unwrap();
}
// Exercise the real AgentAI + GenAI HTTP adapter, streaming tool call and second model round
// against a local mock endpoint. No paid API or credentials are used.
#[test]
fn agentai_streams_and_invokes_registered_tool_beyond_eight_rounds() {
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        time::Instant,
    };
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(l) => l,
        Err(e) if cfg!(not(windows)) && e.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(e) => panic!("local mock server: {e}"),
    };
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    fn accept(l: &TcpListener) -> TcpStream {
        let start = Instant::now();
        loop {
            match l.accept() {
                Ok((s, _)) => return s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(start.elapsed() < Duration::from_secs(20), "mock timed out");
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(e) => panic!("{e}"),
            }
        }
    }
    fn request(s: &mut TcpStream) -> (String, Value) {
        s.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
        let mut b = vec![];
        let mut temp = [0; 4096];
        let (header_end, len) = loop {
            let n = s.read(&mut temp).unwrap();
            assert!(n > 0, "HTTP EOF");
            b.extend_from_slice(&temp[..n]);
            if let Some(pos) = b.windows(4).position(|w| w == b"\r\n\r\n") {
                let h = String::from_utf8_lossy(&b[..pos]);
                let len = h
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                break (pos + 4, len);
            }
        };
        while b.len() < header_end + len {
            let n = s.read(&mut temp).unwrap();
            assert!(n > 0);
            b.extend_from_slice(&temp[..n]);
        }
        (
            String::from_utf8_lossy(&b[..header_end]).into_owned(),
            serde_json::from_slice(&b[header_end..header_end + len]).unwrap(),
        )
    }
    fn event(value: Value) -> String {
        format!("data: {}\n\n", value)
    }
    fn completed(id: &str, output: Vec<Value>) -> String {
        event(
            json!({"type":"response.completed","response":{"id":id,"status":"completed","model":"mock-model","output":output}}),
        )
    }
    fn respond(s: &mut TcpStream, body: String) {
        write!(s,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).unwrap();
        s.flush().unwrap();
    }
    let server = std::thread::spawn(move || {
        let mut first = accept(&listener);
        let (headers, body) = request(&mut first);
        assert!(headers.starts_with("POST /v1/responses "));
        assert!(headers
            .to_lowercase()
            .contains("authorization: bearer local-test"));
        assert_eq!(body["model"], "mock-model");
        assert_eq!(body["store"], false);
        assert!(body["instructions"]
            .as_str()
            .unwrap()
            .contains("自定义测试系统提示语"));
        assert!(body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "list_tasks"));
        // Ten independently streamed tool calls exercise the real runtime
        // beyond the former eight-round cap.
        let mut request_socket = first;
        for round in 1..=10 {
            if round > 1 {
                request_socket = accept(&listener);
                let (_, body) = request(&mut request_socket);
                assert!(body["input"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|m| m["type"] == "function_call_output"
                        && m["output"].to_string().contains("total")));
            }
            let fc = format!("fc-{round}");
            let call_id = format!("call-{round}");
            let resp = format!("resp-{round}");
            let args = r#"{"query":"会议"}"#;
            let call = json!({"type":"function_call","id":fc,"call_id":call_id,"name":"list_tasks","arguments":args,"status":"completed"});
            respond(
                &mut request_socket,
                event(
                    json!({"type":"response.output_item.added","output_index":0,"item":{"type":"function_call","id":fc,"call_id":call_id,"name":"list_tasks","arguments":""}}),
                ) + &event(
                    json!({"type":"response.function_call_arguments.delta","output_index":0,"delta":args}),
                ) + &event(
                    json!({"type":"response.output_item.done","output_index":0,"item":call.clone()}),
                ) + &completed(&resp, vec![call]),
            );
        }
        drop(request_socket);
        let mut second = accept(&listener);
        let (headers, body) = request(&mut second);
        assert!(headers.starts_with("POST /v1/responses "));
        assert!(body["input"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["type"] == "function_call_output"
                && m["output"].to_string().contains("total")));
        respond(
            &mut second,
            event(
                json!({"type":"response.output_text.delta","output_index":0,"content_index":0,"delta":"已找到"}),
            ) + &event(
                json!({"type":"response.output_text.delta","output_index":0,"content_index":0,"delta":"0 项"}),
            ) + &completed(
                "resp-11",
                vec![
                    json!({"type":"message","id":"msg-2","role":"assistant","content":[{"type":"output_text","text":"已找到0 项","annotations":[]}]}),
                ],
            ),
        );
    });
    let (tx, rx) = mpsc::channel();
    let (stop, stop_rx) = oneshot::channel();
    let bridge = Bridge {
        tx,
        ctx: Context::default(),
        extensions: Default::default(),
    };
    let settings = Settings {
        base_url: format!("http://{addr}/v1"),
        model: "mock-model".into(),
        api_key: "local-test".into(),
        system_prompt: "自定义测试系统提示语".into(),
        full_access: true,
        history_days: 30,
    };
    let runner = std::thread::spawn(move || {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(run_agent(
                settings,
                Conversation::default(),
                "会议任务".into(),
                bridge,
                stop_rx,
            ))
    });
    let mut text = String::new();
    let mut called = 0;
    let mut progress_seen = false;
    loop {
        match rx
            .recv_timeout(Duration::from_secs(30))
            .expect("agent output")
        {
            WorkerEvent::Request(req) => {
                assert!(matches!(&req.op,ToolOp::ListTasks{query} if query=="会议"));
                called += 1;
                req.finish(Ok(json!({"total":0,"tasks":[]})));
            }
            WorkerEvent::Progress(p) => {
                assert!(p
                    .new_messages()
                    .iter()
                    .any(|m| m.text().as_deref() == Some("会议任务")));
                progress_seen = true;
            }
            WorkerEvent::Text(t) => text.push_str(&t),
            WorkerEvent::Done(c, r, error) => {
                assert!(error.is_none(), "{error:?}");
                assert!(!c.messages.is_empty());
                assert!(r.unwrap_or_default().contains("0 项"));
                break;
            }
            _ => {}
        }
    }
    drop(stop);
    runner.join().unwrap();
    server.join().unwrap();
    assert_eq!(called, 10);
    assert!(progress_seen);
    assert!(text.contains("已找到0 项"));
}
