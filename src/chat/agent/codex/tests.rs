//! A deterministic app-server protocol peer; exercises real authenticated IPC
//! and the GUI's actual dispatch, without using credentials or a model.
use super::{
    protocol::{decode_tool, specs},
    transport,
};
use crate::chat::{agent::bridge::ToolOp, ChatPanel};
use eframe::egui::Context;
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, Write},
    path::PathBuf,
    time::{Duration, Instant},
};
#[test]
#[ignore = "spawned only by bridge process guard"]
fn bridge_entrypoint() {
    let _ = transport::relay();
}
fn read(reader: &mut impl BufRead) -> io::Result<Value> {
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Err(io::Error::other("closed"));
    }
    serde_json::from_str(&line).map_err(io::Error::other)
}
fn send(out: &mut impl Write, msg: Value) -> io::Result<()> {
    serde_json::to_writer(&mut *out, &msg).map_err(io::Error::other)?;
    out.write_all(b"\n")?;
    out.flush()
}
pub(super) fn fixture(mut reader: impl BufRead, mut out: impl Write) -> io::Result<()> {
    send(&mut out, json!({"bridge":"ready"}))?;
    let init = read(&mut reader)?;
    assert_eq!(init["method"], "initialize");
    send(
        &mut out,
        json!({"id":init["id"],"result":{"userAgent":"mock"}}),
    )?;
    assert_eq!(read(&mut reader)?["method"], "initialized");
    let mut active: Option<String> = None;
    let mut turn_count = 0;
    while let Ok(request) = read(&mut reader) {
        let method = request["method"].as_str().unwrap();
        let params = &request["params"];
        match method {
            "thread/start" | "thread/resume" | "thread/fork" => {
                assert!(
                    active.is_none(),
                    "old thread must be detached before changing threads"
                );
                let id = match method {
                    "thread/start" => {
                        assert!(params["dynamicTools"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|v| v["name"] == "rust_todo_list_tasks"));
                        "native-thread".to_owned()
                    }
                    "thread/resume" => params["threadId"].as_str().unwrap().to_owned(),
                    "thread/fork" => {
                        assert_eq!(params["beforeTurnId"], "native-turn");
                        "forked-thread".to_owned()
                    }
                    _ => unreachable!(),
                };
                send(
                    &mut out,
                    json!({"id":request["id"],"result":{"thread":{"id":id},"model":"fixture","reasoningEffort":"high"}}),
                )?;
                active = Some(id);
                continue;
            }
            "thread/unsubscribe" => {
                assert_eq!(params["threadId"].as_str(), active.as_deref());
                active = None;
                send(
                    &mut out,
                    json!({"id":request["id"],"result":{"status":"unsubscribed"}}),
                )?;
                continue;
            }
            "turn/start" => {}
            _ => panic!("unexpected method {method}"),
        }
        let new_thread = active.as_deref().expect("must have native thread");
        let turn = request;
        assert_eq!(turn["params"]["threadId"], new_thread);
        let prompt = turn["params"]["input"][0]["text"].as_str().unwrap();
        turn_count += 1;
        let turn_name = if turn_count == 1 {
            "native-turn".into()
        } else {
            format!("native-turn-{turn_count}")
        };
        let tid = turn_name.as_str();
        send(
            &mut out,
            json!({"id":turn["id"],"result":{"turn":{"id":tid}}}),
        )?;
        let scope = json!({"threadId":new_thread,"turnId":tid});
        if prompt == "stop" {
            let msg = read(&mut reader)?;
            assert_eq!(msg["method"], "turn/interrupt");
            send(&mut out, json!({"id":msg["id"],"result":{}}))?;
            send(
                &mut out,
                json!({"method":"turn/completed","params":{"threadId":new_thread,"turn":{"id":tid,"status":"interrupted"}}}),
            )?;
            continue;
        }
        if prompt == "crash" {
            std::process::abort();
        }
        if prompt == "approve" {
            let mut p = scope.clone();
            p["itemId"] = json!("cmd1");
            p["command"] = json!("echo fixture");
            p["cwd"] = json!("fixture");
            send(
                &mut out,
                json!({"method":"item/commandExecution/requestApproval","id":77,"params":p}),
            )?;
            let answer = read(&mut reader)?;
            assert_eq!(answer["id"], 77);
            assert_eq!(answer["result"]["decision"], "accept");
        }
        if prompt == "steer" {
            let msg = read(&mut reader)?;
            assert_eq!(msg["method"], "turn/steer");
            assert_eq!(msg["params"]["expectedTurnId"], tid);
            assert_eq!(msg["params"]["input"][0]["text"], "补充");
            send(&mut out, json!({"id":msg["id"],"result":{"turnId":tid}}))?;
        }
        let mut p = scope.clone();
        p["tool"] = json!("rust_todo_list_tasks");
        p["arguments"] = json!({"query":"测试"});
        p["callId"] = json!("tool1");
        send(
            &mut out,
            json!({"method":"item/tool/call","id":99,"params":p}),
        )?;
        let result = read(&mut reader)?;
        assert_eq!(result["id"], 99);
        assert_eq!(result["result"]["success"], true);
        // Native server requests cannot cause a duplicate app write.
        send(
            &mut out,
            json!({"method":"item/tool/call","id":100,"params":p}),
        )?;
        let dup = read(&mut reader)?;
        assert_eq!(dup["result"]["success"], false);
        let mut p = scope.clone();
        p["itemId"] = json!("reply");
        p["delta"] = json!("完成");
        send(
            &mut out,
            json!({"method":"item/agentMessage/delta","params":p}),
        )?;
        let mut p = scope.clone();
        p["item"] = json!({"id":"reply","type":"agentMessage","text":"完成"});
        send(&mut out, json!({"method":"item/completed","params":p}))?;
        send(
            &mut out,
            json!({"method":"thread/tokenUsage/updated","params":{"threadId":new_thread,"turnId":tid,"tokenUsage":{"total":{"totalTokens":60123,"inputTokens":55000,"cachedInputTokens":35000,"outputTokens":5123,"reasoningOutputTokens":2000},"last":{"totalTokens":30000},"modelContextWindow":100000}}}),
        )?;
        send(
            &mut out,
            json!({"method":"turn/completed","params":{"threadId":new_thread,"turn":{"id":tid,"status":"completed"}}}),
        )?;
        if prompt == "idle-crash" {
            std::thread::sleep(Duration::from_millis(300));
            std::process::abort();
        }
    }
    Ok(())
}
fn panel(dir: PathBuf) -> ChatPanel {
    let mut p = ChatPanel::load(dir);
    p.settings.codex_path = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    p
}
fn spin(panel: &mut ChatPanel, until: impl Fn(&ChatPanel) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !until(panel) {
        panel.poll();
        for r in panel.take_ready() {
            assert!(matches!(&r.op,ToolOp::ListTasks{query} if query=="测试"));
            r.finish(Ok(json!({"total":0})));
        }
        assert!(
            Instant::now() < deadline,
            "Codex fixture timeout: {}",
            panel.message
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}
#[test]
fn registered_dynamic_tools_are_only_local_business_ops() {
    assert_eq!(specs().as_array().unwrap().len(), 10);
    assert!(matches!(
        decode_tool("rust_todo_read_project", json!({"id":0})).unwrap(),
        ToolOp::ReadProject { id: 0 }
    ));
    assert!(decode_tool("rust_todo_approve_native", json!({"description":"bad"})).is_err());
    assert!(decode_tool("rust_todo_write_note", json!({"body":123})).is_err());
}
#[test]
fn codex_gui_send_resume_steer_and_fork() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = panel(dir.path().to_path_buf());
    let ctx = Context::default();
    panel.input = "hello".into();
    panel.send(&ctx);
    spin(&mut panel, |p| !p.busy());
    assert!(panel.message.is_empty(), "{}", panel.message);
    assert_eq!(panel.log.native_thread.as_deref(), Some("native-thread"));
    assert_eq!(
        panel.log.turn_ids.get(&0).map(String::as_str),
        Some("native-turn")
    );
    assert!(panel.log.lines.iter().any(|l| l.text == "完成"));
    assert_eq!(panel.metrics.model.as_deref(), Some("fixture"));
    assert_eq!(panel.metrics.token_label(), "Token 60.1k");
    assert_eq!(panel.metrics.context_label(), "上下文 30%");
    assert_eq!(panel.metrics.effort_label(), "推理 高");
    assert_eq!(
        panel.log.lines.iter().filter(|l| l.trace.is_some()).count(),
        1
    );
    panel.input = "steer".into();
    panel.send(&ctx);
    spin(&mut panel, |p| p.log.turn_ids.len() == 2);
    panel.input = "补充".into();
    panel.send(&ctx);
    spin(&mut panel, |p| !p.busy());
    assert!(panel.message.is_empty(), "{}", panel.message);
    assert!(panel.log.lines.iter().any(|l| l.text == "补充"));
    assert!(panel.log.queued.is_empty());
    assert!(panel.codex_connected());
    assert_eq!(
        panel.codex_service.as_ref().unwrap().launches(),
        1,
        "same thread must reuse one initialized CLI"
    );
    panel.begin_edit(0);
    panel.editing.as_mut().unwrap().text = "修改第一条".into();
    panel.regenerate(&ctx);
    spin(&mut panel, |p| !p.busy());
    assert_eq!(panel.log.native_thread.as_deref(), Some("forked-thread"));
    assert_eq!(
        panel.codex_service.as_ref().unwrap().launches(),
        1,
        "fork uses same CLI transport"
    );
    let original = panel
        .sessions
        .iter()
        .find(|s| s.id != panel.active_id)
        .expect("original native session kept")
        .id;
    let mut restored = ChatPanel::load(dir.path().to_path_buf());
    assert_eq!(restored.log.native_thread.as_deref(), Some("forked-thread"));
    restored.switch_to(original);
    assert_eq!(restored.log.native_thread.as_deref(), Some("native-thread"));
}
#[test]
fn codex_interrupt_and_crash_are_not_replayed() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = panel(dir.path().to_path_buf());
    let ctx = Context::default();
    panel.input = "stop".into();
    panel.send(&ctx);
    spin(&mut panel, |p| !p.log.turn_ids.is_empty());
    panel.cancel_run();
    spin(&mut panel, |p| !p.busy());
    assert!(panel.message.contains("停止"));
    panel.input = "crash".into();
    panel.send(&ctx);
    spin(&mut panel, |p| !p.busy());
    assert!(
        panel.message.contains("连接") || panel.message.contains("中断"),
        "{}",
        panel.message
    );
    assert_eq!(
        panel.log.lines.iter().filter(|l| l.text == "crash").count(),
        1
    );
    assert!(!panel.codex_connected());
    assert_eq!(panel.codex_service.as_ref().unwrap().launches(), 1);
    panel.input = "after crash".into();
    panel.send(&ctx);
    spin(&mut panel, |p| !p.busy());
    assert!(panel.message.is_empty(), "{}", panel.message);
    assert_eq!(panel.log.native_thread.as_deref(), Some("native-thread"));
    assert_eq!(panel.codex_service.as_ref().unwrap().launches(), 2);
    assert_eq!(
        panel.log.lines.iter().filter(|l| l.text == "crash").count(),
        1
    );
}

#[test]
fn codex_native_approval_waits_for_explicit_decision() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = panel(dir.path().to_path_buf());
    let ctx = Context::default();
    panel.input = "approve".into();
    panel.send(&ctx);
    spin(&mut panel, |p| p.has_pending_approval());
    assert!(panel.busy() && panel.take_ready().is_empty());
    let req = panel.pending.pop_front().unwrap();
    assert!(
        matches!(&req.op,ToolOp::ApproveNative{description} if description.contains("echo fixture"))
    );
    req.finish(Ok(json!({"approved":true})));
    spin(&mut panel, |p| !p.busy());
    assert!(panel.message.is_empty(), "{}", panel.message);
}

// CI installs a pinned official CLI into a disposable directory and sets a
// separate blank CODEX_HOME with a loopback-only, nonworking model endpoint.
// No model requests, account data or actual user's Codex files are involved.
#[test]
fn native_cli_handshake_and_dynamic_tool_registration() {
    let Some(bin) = std::env::var_os("RUST_TODO_NATIVE_CODEX_SMOKE") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let mut wire = transport::Transport::open(std::path::Path::new(&bin), dir.path()).unwrap();
    let mut request = |id: u64, method: &str, params: Value| -> Value {
        wire.send(json!({"id":id,"method":method,"params":params}))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(50);
        loop {
            let event = wire.rx.recv_timeout(Duration::from_secs(2));
            match event {
                Ok(Ok(v)) if v["id"].as_u64() == Some(id) && v.get("method").is_none() => {
                    assert!(v["error"].is_null(), "real CLI RPC failed: {}", v["error"]);
                    return v["result"].clone();
                }
                Ok(Ok(v)) if v["bridge"] == "error" => {
                    panic!("CLI launch failed: {}", v["message"])
                }
                Ok(Err(e)) => panic!("real CLI disconnected: {e}"),
                _ => {}
            }
            assert!(
                Instant::now() < deadline,
                "real CLI handshake did not complete: {method}"
            );
        }
    };
    let init = request(
        1,
        "initialize",
        json!({"clientInfo":{"name":"rust_todo_test","title":"Rust Todo smoke","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}),
    );
    assert!(init.is_object());
    drop(request);
    wire.send(json!({"method":"initialized","params":{}}))
        .unwrap();
    wire.send(json!({"id":2,"method":"thread/start","params":{"cwd":dir.path(),"developerInstructions":"Offline synthetic smoke test","approvalPolicy":"on-request","sandbox":"workspace-write","ephemeral":true,"dynamicTools":specs()}})).unwrap();
    let read_reply = |wire: &mut transport::Transport, id: u64| -> Value {
        let deadline = Instant::now() + Duration::from_secs(50);
        loop {
            match wire.rx.recv_timeout(Duration::from_secs(2)) {
                Ok(Ok(v)) if v["id"].as_u64() == Some(id) && v.get("method").is_none() => {
                    assert!(
                        v["error"].is_null(),
                        "actual CLI RPC rejected: {}",
                        v["error"]
                    );
                    return v["result"].clone();
                }
                Ok(Err(e)) => panic!("real CLI disconnected: {e}"),
                _ => {}
            }
            assert!(
                Instant::now() < deadline,
                "actual Codex RPC timed out: {id}"
            );
        }
    };
    let first = read_reply(&mut wire, 2)["thread"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    wire.send(json!({"id":3,"method":"thread/unsubscribe","params":{"threadId":first}}))
        .unwrap();
    let detached = read_reply(&mut wire, 3);
    assert!(detached["status"].is_string());
    wire.send(json!({"id":4,"method":"thread/start","params":{"cwd":dir.path(),"developerInstructions":"Offline synthetic smoke test 2","approvalPolicy":"on-request","sandbox":"workspace-write","ephemeral":true,"dynamicTools":specs()}})).unwrap();
    let second = read_reply(&mut wire, 4)["thread"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(first, second);
    println!("Verified native Codex app-server thread/start, unsubscribe and second thread on one initialized CLI (no model call).");
    wire.finish();
}

#[test]
fn codex_idle_exit_reconnects_and_settings_change_restarts_without_replay() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = panel(dir.path().to_path_buf());
    let ctx = Context::default();
    panel.input = "idle-crash".into();
    panel.send(&ctx);
    spin(&mut panel, |p| !p.busy());
    assert!(panel.message.is_empty(), "{}", panel.message);
    spin(&mut panel, |p| !p.codex_connected());
    panel.input = "after idle exit".into();
    panel.send(&ctx);
    spin(&mut panel, |p| !p.busy());
    assert!(panel.message.is_empty(), "{}", panel.message);
    assert_eq!(panel.codex_service.as_ref().unwrap().launches(), 2);
    panel
        .settings
        .system_prompt
        .push_str(" changed fixture instructions");
    panel.input = "new settings".into();
    panel.send(&ctx);
    spin(&mut panel, |p| !p.busy());
    assert!(panel.message.is_empty(), "{}", panel.message);
    assert_eq!(panel.codex_service.as_ref().unwrap().launches(), 3);
    assert_eq!(
        panel
            .log
            .lines
            .iter()
            .filter(|l| l.text == "idle-crash")
            .count(),
        1
    );
}
