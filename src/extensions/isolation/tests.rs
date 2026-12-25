//! Exercise real process boundary with a local fake MCP server only.
use super::*;
use crate::extensions::config::Transport;
use serde_json::json;
#[test]
#[ignore = "spawned only by isolated MCP fixture"]
fn isolated_worker_entrypoint() {
    // Normal parallel libtest execution has neither flag. Spawned helper uses
    // the exact same production entry and never reads real user config.
    if std::env::var_os(PORT_ENV).is_some() && std::env::var_os(TOKEN_ENV).is_some() {
        worker_entry();
        std::process::exit(0);
    }
}

#[tokio::test]
async fn frame_roundtrip_and_rejects_oversized_length() {
    let (mut sender, mut reader) = tokio::io::duplex(1024);
    let req = Request::Catalog {
        needs_confirmation: true,
    };
    send(&mut sender, &req, REQUEST_LIMIT).await.unwrap();
    assert!(matches!(
        receive::<Request>(&mut reader, REQUEST_LIMIT)
            .await
            .unwrap(),
        Request::Catalog {
            needs_confirmation: true
        }
    ));
    sender.write_u32((REPLY_LIMIT + 1) as u32).await.unwrap();
    assert!(receive::<Reply>(&mut reader, REPLY_LIMIT).await.is_err());
}

#[tokio::test]
async fn isolated_worker_abort_does_not_kill_parent_or_allow_replay() {
    // Local HTTP fake server avoids shell dependency; it returns only
    // synthetic initialization/catalog responses.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let mock = std::thread::spawn(move || {
        use std::io::{BufRead, BufReader, Read, Write};
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while std::time::Instant::now() < deadline {
            let Ok((mut tcp, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            };
            tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut buf = BufReader::new(&mut tcp);
            let mut line = String::new();
            if buf.read_line(&mut line).unwrap_or(0) == 0 {
                continue;
            }
            let method = line.split_whitespace().next().unwrap_or("").to_owned();
            let mut len = 0;
            loop {
                line.clear();
                if buf.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = value.trim().parse::<usize>().unwrap_or(0).min(64 * 1024);
                }
            }
            let mut bytes = vec![0; len];
            if buf.read_exact(&mut bytes).is_err() {
                continue;
            }
            drop(buf);
            if method != "POST" {
                let _=write!(tcp,"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                continue;
            }
            let Ok(req) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            let id = req["id"].clone();
            if id.is_null() {
                let _ = write!(
                    tcp,
                    "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                continue;
            }
            let result = match req["method"].as_str() {
                Some("initialize") => {
                    json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}})
                }
                Some("tools/list") => {
                    json!({"tools":[{"name":"echo","inputSchema":{"type":"object"}}]})
                }
                _ => json!({}),
            };
            let body = json!({"jsonrpc":"2.0","id":id,"result":result}).to_string();
            let _=write!(tcp,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body);
            if req["method"] == "tools/list" {
                break;
            }
        }
    });
    let config = Server {
        name: "fake".into(),
        enabled: true,
        transport: Transport::Http,
        url: format!("http://{addr}/mcp"),
        ..Server::default()
    };
    let mut conn = IsolatedConnection::open(&config, Duration::from_secs(5))
        .await
        .unwrap();
    mock.join().unwrap();
    assert!(conn.catalog(true).await.unwrap().contains("echo"));
    let result = conn
        .rpc(Request::Crash, Duration::from_secs(5))
        .await
        .unwrap_err();
    assert!(result.contains("主程序继续运行") && result.contains("不要自动重试"));
    assert!(conn.process.is_none() && conn.stream.is_none());
    assert!(conn
        .call_tool("echo", Map::new(), Duration::from_secs(1))
        .await
        .unwrap_err()
        .contains("已经中断"));
}
