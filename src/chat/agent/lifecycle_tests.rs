//! Regression checks of the real chat lifecycle and local Responses endpoint.
use super::*;
use crate::chat::history::{SessionDraft, CRASH_INTERRUPTED};
use eframe::egui::Context;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    time::Duration,
};

fn user(text: &str) -> ChatLine {
    ChatLine {
        role: "user".into(),
        text: text.into(),
        references: vec![],
        trace: None,
    }
}

#[test]
fn crash_checkpoint_keeps_partial_and_returns_queued_messages_as_draft_without_replay() {
    let d = tempfile::tempdir().unwrap();
    let mut panel = ChatPanel::load(d.path().to_owned());
    panel.log.lines.push(user("original"));
    panel.log.in_flight = true;
    panel.streaming = "partial answer".into();
    panel.log.queued.push(SessionDraft {
        input: "first steering".into(),
        references: vec![],
    });
    panel.log.queued.push(SessionDraft {
        input: "second steering".into(),
        references: vec![],
    });
    panel.input = "unsent typing".into();
    panel.record_tool_start("tool-1".into(), "write_note".into(), "{}".into());
    assert!(panel.save_log());
    let recovered = ChatPanel::load(d.path().to_owned());
    assert!(!recovered.busy());
    assert_eq!(recovered.queued_message_count(), 0);
    assert_eq!(
        recovered.input,
        "first steering\n\nsecond steering\n\nunsent typing"
    );
    assert!(recovered
        .log
        .lines
        .iter()
        .any(|l| l.text == "partial answer"));
    assert!(recovered
        .log
        .lines
        .iter()
        .any(|l| l.trace.as_ref().is_some_and(|t| t.state == "cancelled")));
    assert_eq!(
        recovered
            .log
            .lines
            .iter()
            .filter(|l| l.text == CRASH_INTERRUPTED)
            .count(),
        1
    );
    let again = ChatPanel::load(d.path().to_owned());
    assert!(!again.busy());
    assert_eq!(again.input, recovered.input);
    assert_eq!(
        again
            .log
            .lines
            .iter()
            .filter(|l| l.text == CRASH_INTERRUPTED)
            .count(),
        1
    );
}

#[test]
fn disconnected_worker_recovers_partial_and_persists_error_instead_of_crashing() {
    let d = tempfile::tempdir().unwrap();
    let mut panel = ChatPanel::load(d.path().to_owned());
    panel.log.lines.push(user("original"));
    panel.log.in_flight = true;
    let (tx, rx) = mpsc::channel();
    panel.rx = Some(rx);
    assert!(tx.send(WorkerEvent::Text("partial answer".into())).is_ok());
    drop(tx);
    panel.poll();
    assert!(!panel.busy());
    assert!(!panel.log.in_flight);
    assert!(panel.log.lines.iter().any(|l| l.text == "partial answer"));
    assert!(panel.log.lines.iter().any(|l| l.text == WORKER_INTERRUPTED));
    let loaded = ChatPanel::load(d.path().to_owned());
    assert!(loaded.log.lines.iter().any(|l| l.text == "partial answer"));
    assert!(!loaded.busy());
}

fn accept(listener: &TcpListener) -> TcpStream {
    let t = Instant::now();
    loop {
        match listener.accept() {
            Ok((s, _)) => {
                s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
                return s;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(t.elapsed() < Duration::from_secs(20), "mock timed out");
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(e) => panic!("{e}"),
        }
    }
}
fn body(socket: &mut TcpStream) -> Value {
    let mut data = vec![];
    let mut chunk = [0; 4096];
    let (header_end, len) = loop {
        let n = socket.read(&mut chunk).unwrap();
        assert!(n > 0);
        data.extend_from_slice(&chunk[..n]);
        if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&data[..pos]);
            let len = headers
                .lines()
                .find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    if k.eq_ignore_ascii_case("content-length") {
                        v.trim().parse::<usize>().ok()
                    } else {
                        None
                    }
                })
                .unwrap();
            break (pos + 4, len);
        }
    };
    while data.len() < header_end + len {
        let n = socket.read(&mut chunk).unwrap();
        assert!(n > 0);
        data.extend_from_slice(&chunk[..n]);
    }
    serde_json::from_slice(&data[header_end..header_end + len]).unwrap()
}
fn sse(value: Value) -> String {
    format!("data: {value}\n\n")
}
fn reply(socket: &mut TcpStream, text: String) {
    write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",text.len()).unwrap();
    socket.flush().unwrap();
}

#[test]
fn steering_interrupts_pending_tool_and_next_model_round_contains_new_instruction() {
    use serde_json::json;
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(v) => v,
        Err(e) if cfg!(not(windows)) && e.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(e) => panic!("{e}"),
    };
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let mut first = accept(&listener);
        let initial = body(&mut first);
        assert!(initial["input"].to_string().contains("original request"));
        let args = r#"{"title":"do not write","body":"test"}"#;
        let call = json!({"type":"function_call","id":"fc-1","call_id":"call-1","name":"write_note","arguments":args,"status":"completed"});
        reply(
            &mut first,
            sse(
                json!({"type":"response.output_item.added","output_index":0,"item":{"type":"function_call","id":"fc-1","call_id":"call-1","name":"write_note","arguments":""}}),
            ) + &sse(
                json!({"type":"response.function_call_arguments.delta","output_index":0,"delta":args}),
            ) + &sse(
                json!({"type":"response.output_item.done","output_index":0,"item":call.clone()}),
            ) + &sse(
                json!({"type":"response.completed","response":{"id":"resp-1","status":"completed","model":"mock-model","output":[call]}}),
            ),
        );
        drop(first);
        let mut second = accept(&listener);
        let request = body(&mut second);
        let input = request["input"].to_string();
        assert!(
            input.contains("original request") && input.contains("new instruction"),
            "{input}"
        );
        assert!(
            input.contains("function_call_output") && input.contains("interrupted"),
            "{input}"
        );
        reply(
            &mut second,
            sse(
                json!({"type":"response.output_text.delta","output_index":0,"content_index":0,"delta":"new reply"}),
            ) + &sse(
                json!({"type":"response.completed","response":{"id":"resp-2","status":"completed","model":"mock-model","output":[{"type":"message","id":"msg-2","role":"assistant","content":[{"type":"output_text","text":"new reply","annotations":[]}]}]}}),
            ),
        );
    });
    let d = tempfile::tempdir().unwrap();
    let mut panel = ChatPanel::load(d.path().to_owned());
    panel.settings.base_url = format!("http://{addr}/v1");
    panel.settings.model = "mock-model".into();
    panel.settings.api_key = "local-test".into();
    panel.settings.full_access = false;
    let ctx = Context::default();
    panel.input = "original request".into();
    panel.send(&ctx);
    let start = Instant::now();
    while !panel.has_pending_approval() {
        panel.poll();
        assert!(panel.busy(), "{}", panel.message);
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "no approval received: {}",
            panel.message
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    panel.input = "new instruction".into();
    panel.send(&ctx);
    assert!(panel.busy() && panel.queued_message_count() == 1);
    assert!(!panel.has_pending_approval());
    assert!(
        panel.take_ready().is_empty(),
        "old operation must not execute"
    );
    let start = Instant::now();
    while panel.busy() {
        panel.poll();
        assert!(
            panel.take_ready().is_empty(),
            "old operation must not replay"
        );
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "continuation timed out"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(panel.message.is_empty(), "{}", panel.message);
    assert!(panel
        .log
        .lines
        .iter()
        .any(|l| l.role == "user" && l.text == "new instruction"));
    assert!(panel
        .log
        .lines
        .iter()
        .any(|l| l.role == "assistant" && l.text.contains("new reply")));
    assert!(panel
        .log
        .lines
        .iter()
        .any(|l| l.text == STEERING_INTERRUPTED));
    assert_eq!(panel.queued_message_count(), 0);
    assert!(!panel.log.in_flight);
    server.join().unwrap();
}
