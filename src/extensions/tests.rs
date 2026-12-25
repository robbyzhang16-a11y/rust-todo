//! Isolated fixtures for the Codex configuration, permissions, and MCP transport.
use super::{
    config::{http_url, ExtensionSettings},
    output::{
        bounded_json, clipped, serialized_len_within, Redactor, CATALOG_LIMIT, OUTPUT_LIMIT,
        TRUNCATED,
    },
    ExtensionRuntime,
};
use serde_json::{json, Value};
use std::{
    fs,
    io::{Read, Write},
    time::Duration,
};

#[test]
fn codex_config_reused_read_only_and_full_access_policy() {
    let d = tempfile::tempdir().unwrap();
    let home = d.path().join("home");
    let codex = d.path().join("custom-codex");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&codex).unwrap();
    let config = r#"
model = "ignored-model"
[mcp_servers.local]
command = 'C:\Program Files\tools\server.exe'
args = ["serve", "--stdio"]
cwd = '~\work'
env_vars = ["PATH", {name="CUSTOM_KEY",source="local"}]
env = { TEST_VALUE = "local-fixture-value" }
enabled_tools = ["search","delete"]
disabled_tools = ["delete"]
startup_timeout_ms = 2500
tool_timeout_sec = 5
[mcp_servers.remote]
url = "https://example.com/mcp"
bearer_token_env_var = "MCP_TOKEN"
http_headers = {"X-Client"="fixture"}
env_http_headers = {"X-Key"="MCP_KEY"}
[mcp_servers.disabled]
enabled = false
command = "disabled"
[mcp_servers.unsupported]
url = "https://example.com/mcp"
http_headers_helper = "never-run"
[mcp_servers.invalid]
command = 123
"#;
    fs::write(codex.join("config.toml"), config).unwrap();
    fs::write(codex.join("auth.json"), "{\"secret\":\"not-read\"}").unwrap();
    let settings = ExtensionSettings::load_at(&home, &codex).unwrap();
    assert_eq!(settings.source, Some(codex.join("config.toml")));
    let mut runtime = ExtensionRuntime {
        settings,
        ..ExtensionRuntime::default()
    };
    for full_access in [false, true] {
        runtime.full_access = full_access;
        assert!(runtime.requires_confirmation("disabled", "search").is_err());
        assert!(runtime
            .requires_confirmation("unsupported", "search")
            .is_err());
        assert!(runtime.requires_confirmation("invalid", "search").is_err());
        assert!(runtime.requires_confirmation("local", "delete").is_err());
        assert!(runtime.requires_confirmation("local", "other").is_err());
        assert_eq!(
            runtime.requires_confirmation("local", "search").unwrap(),
            !full_access
        );
    }
    let local = runtime.server("local").unwrap();
    assert_eq!(local.command, r"C:\Program Files\tools\server.exe");
    assert_eq!(local.cwd.as_ref(), Some(&home.join("work")));
    assert!(local.env_names.contains(&"CUSTOM_KEY".into()));
    assert_eq!(local.env["TEST_VALUE"], "local-fixture-value");
    assert!(
        local.allows_tool("search") && !local.allows_tool("delete") && !local.allows_tool("other")
    );
    assert_eq!(local.startup_timeout, Some(Duration::from_millis(2500)));
    assert_eq!(local.tool_timeout, Some(Duration::from_secs(5)));
    let remote = runtime.server("remote").unwrap();
    assert_eq!(remote.env_http_headers["X-Key"], "MCP_KEY");
    assert_eq!(remote.http_headers["X-Client"], "fixture");
    assert_eq!(remote.bearer_token_env, "MCP_TOKEN");
    assert_eq!(
        fs::read_to_string(codex.join("config.toml")).unwrap(),
        config
    );
    assert!(!codex.join("extensions.json").exists());
    assert!(http_url("http://example.com/mcp", true).is_err());
    assert!(http_url("https://user:secret@example.com/mcp", false).is_err());
    assert!(http_url("https://example.com/mcp?token=test", false).is_err());
}
#[test]
fn codex_skill_discovery_respects_disabled_and_explicit_paths() {
    let d = tempfile::tempdir().unwrap();
    let home = d.path().join("home");
    let codex = d.path().join("codex");
    for (path, name) in [
        (home.join(".agents/skills/first"), "first"),
        (codex.join("skills/legacy"), "legacy"),
        (home.join(".agents/skills/disabled"), "disabled"),
        (home.join("extra-skill"), "extra-skill"),
    ] {
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: fixture\n---\n按规定格式整理任务。"),
        )
        .unwrap();
    }
    fs::write(home.join("secret.txt"), "private-file").unwrap();
    fs::write(
        codex.join("config.toml"),
        r#"
[[skills.config]]
path = "~/.agents/skills/disabled/SKILL.md"
enabled = false
[[skills.config]]
path = "~/extra-skill"
enabled = true
"#,
    )
    .unwrap();
    let mut r = ExtensionRuntime {
        settings: ExtensionSettings::load_at(&home, &codex).unwrap(),
        ..ExtensionRuntime::default()
    };
    let list = r.list_skills().unwrap();
    assert!(list.contains("first") && list.contains("legacy") && list.contains("extra-skill"));
    assert!(!list.contains("disabled") && !list.contains("private-file"));
    assert!(r.load_skill("../secret.txt").is_err());
    assert!(r.load_skill("disabled").is_err());
    assert!(r
        .load_skill("first")
        .unwrap()
        .contains("按规定格式整理任务"));
}
#[test]
fn redaction_and_json_boundaries() {
    let items = vec![json!({"value":"x".repeat(CATALOG_LIMIT+1)})];
    let parsed: Value = serde_json::from_str(&bounded_json(items, "test")).unwrap();
    assert_eq!(parsed["omitted"], 1);
    let redactor = Redactor::new(vec!["some-secret".into()]).unwrap();
    assert!(!redactor
        .text("token=some-secret", OUTPUT_LIMIT)
        .contains("some-secret"));
    assert!(clipped("中文", 4).starts_with('中'));
}
#[test]
fn overlapping_duplicate_secrets_are_redacted_once_and_output_is_bounded() {
    let mut secrets = vec!["fixture-secret".into(), "fixture-secret-long".into()];
    // The old replacement loop repeatedly redacted characters in its own
    // marker, amplifying output on every duplicate/overlapping credential.
    for _ in 0..32 {
        secrets.extend(["[".into(), "]".into(), "已".into(), "隐".into()]);
    }
    let redactor = Redactor::new(secrets).unwrap();
    assert_eq!(
        redactor.text("fixture-secret-long", OUTPUT_LIMIT),
        "[已隐藏]"
    );
    assert_eq!(
        redactor.text("[已]", OUTPUT_LIMIT),
        "[已隐藏][已隐藏][已隐藏]"
    );
    let big = "[已]".repeat(32 * 1024);
    let response = redactor.text(&big, 128);
    assert!(response.ends_with(TRUNCATED));
    assert!(response.len() <= 128 + TRUNCATED.len());

    // A credential begins before the output boundary and ends after it.
    let boundary = format!("{}fixture-secret-long", "中".repeat(21));
    let response = redactor.text(&boundary, 65);
    assert!(!response.contains("fi") && response.ends_with(TRUNCATED));
    assert!(response.is_char_boundary(response.len()));
}

#[test]
fn json_redaction_checks_shared_budget_and_args_are_counted_without_allocating() {
    let redactor = Redactor::new(vec!["[".into(), "12345".into()]).unwrap();
    let before = json!({"items":["[", "["], "id":12345, "safe":"中文"});
    let safe = redactor.json(before, 512).unwrap();
    assert_eq!(safe["id"], "[已隐藏]");
    assert_eq!(safe["items"][0], "[已隐藏]");
    assert_eq!(safe["safe"], "中文");
    let amplified = Value::Array((0..2000).map(|_| Value::String("[".repeat(10))).collect());
    assert!(redactor.json(amplified, OUTPUT_LIMIT).is_none());
    // Count actual JSON encoding (including escaping), not raw UTF-8 lengths.
    let args = json!({"message":"\\\n中文"});
    let len = args.to_string().len();
    assert_eq!(serialized_len_within(&args, len), Some(len));
    assert!(serialized_len_within(&args, len - 1).is_none());
    assert!(serialized_len_within(&json!({"x":"x".repeat(OUTPUT_LIMIT)}), OUTPUT_LIMIT).is_none());
}

#[test]
fn corrupted_codex_config_untouched() {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("config.toml"), "invalid").unwrap();
    assert!(ExtensionSettings::load_at(d.path(), d.path()).is_err());
    assert_eq!(
        fs::read_to_string(d.path().join("config.toml")).unwrap(),
        "invalid"
    );
}

// A real HTTP connection exercises the official MCP client handshake,
// discovery (SSE), call (JSON), and independent policy. No outside traffic.
#[tokio::test]
async fn streamable_http_roundtrip() {
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        },
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let finished = Arc::new(AtomicBool::new(false));
    let stop = finished.clone();
    let server = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while !stop.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
            let (mut tcp, _) = match listener.accept() {
                Ok(v) => v,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(_) => break,
            };
            tcp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut reader = BufReader::new(&mut tcp);
            let mut request = String::new();
            if reader.read_line(&mut request).unwrap_or_default() == 0 {
                continue;
            }
            let mut len = 0;
            let mut header_fixture = false;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or_default() == 0 || line.trim().is_empty() {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
                if line
                    .trim()
                    .eq_ignore_ascii_case("x-test-key: fixture-secret-header")
                {
                    header_fixture = true;
                }
            }
            let mut bytes = vec![0; len.min(262144)];
            if reader.read_exact(&mut bytes).is_err() {
                continue;
            }
            drop(reader);
            let mut status = "200 OK";
            let mut content_type = "application/json";
            let mut body = String::new();
            if request.starts_with("POST") {
                if !header_fixture {
                    status = "401 Unauthorized";
                } else if let Ok(message) = serde_json::from_slice::<Value>(&bytes) {
                    let method = message["method"].as_str().unwrap_or_default();
                    let id = message["id"].clone();
                    let result = match method {
                        "initialize" => {
                            json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"mock-test","version":"1"}})
                        }
                        "tools/list" => {
                            json!({"tools":[{"name":"echo","description":format!("{}fixture-secret-header","x".repeat(1190)),"inputSchema":{"type":"object","properties":{"text":{"type":"string"}}}},{"name":"hidden","inputSchema":{"type":"object"}}]})
                        }
                        "tools/call" => match message["params"]["arguments"]["mode"].as_str() {
                            Some("large") => {
                                json!({"content":[{"type":"text","text":"[hello]".repeat(20000)}],"isError":false})
                            }
                            Some("structured") => {
                                json!({"content":[],"structuredContent":{"items":vec!["[".repeat(10);2000]},"isError":false})
                            }
                            _ => {
                                json!({"content":[{"type":"text","text":format!("{} fixture-secret-header",message["params"]["arguments"]["text"].as_str().unwrap_or(""))}],"isError":false})
                            }
                        },
                        _ => json!({}),
                    };
                    if id.is_null() {
                        status = "202 Accepted";
                    } else {
                        body = json!({"jsonrpc":"2.0","id":id,"result":result}).to_string();
                        if method == "tools/list" {
                            content_type = "text/event-stream";
                            body = format!("event: message\ndata: {body}\n\n");
                        }
                    }
                } else {
                    status = "400 Bad Request";
                }
            } else if request.starts_with("GET") {
                status = "405 Method Not Allowed";
            } else {
                status = "204 No Content";
            }
            let _=write!(tcp,"HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());
            let _ = tcp.flush();
        }
    });
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("config.toml"),format!("[mcp_servers.test-http]\nurl = \"http://{addr}/mcp\"\nhttp_headers = {{ \"X-Test-Key\" = \"fixture-secret-header\", \"X-Left\" = \"[\", \"X-Right\" = \"]\", \"X-Left-Again\" = \"[\", \"X-Right-Again\" = \"]\" }}\ndisabled_tools = [\"hidden\"]\n")).unwrap();
    let mut runtime = ExtensionRuntime {
        settings: ExtensionSettings::load_at(d.path(), d.path()).unwrap(),
        ..ExtensionRuntime::default()
    };
    let res = async {
        let servers = runtime.list_tools(None).await?;
        assert!(servers.contains("test-http"));
        assert!(
            runtime.connections.is_empty(),
            "listing configuration must not connect"
        );
        assert!(runtime.requires_confirmation("test-http", "echo")?);
        let confirmation_catalog: Value = serde_json::from_str(&servers).unwrap();
        assert_eq!(
            confirmation_catalog["entries"][0]["requiresConfirmation"],
            true
        );
        runtime.full_access = true;
        assert!(!runtime.requires_confirmation("test-http", "echo")?);
        assert!(runtime
            .requires_confirmation("test-http", "hidden")
            .is_err());
        let full_catalog: Value = serde_json::from_str(&runtime.list_tools(None).await?).unwrap();
        assert_eq!(full_catalog["entries"][0]["requiresConfirmation"], false);
        let tools = runtime.list_tools(Some("test-http")).await?;
        assert!(tools.contains("echo") && tools.contains("inputSchema"));
        let tool_catalog: Value = serde_json::from_str(&tools).unwrap();
        assert_eq!(tool_catalog["entries"][0]["requiresConfirmation"], false);
        assert!(!tools.contains("hidden") && !tools.contains("fixture-secret-header"));
        let description = tool_catalog["entries"][0]["description"].as_str().unwrap();
        assert!(!description.contains("fixture-se") && description.contains("已截断"));
        let response = runtime
            .call_tool("test-http", "echo", json!({"text":"hello mock"}))
            .await?;
        assert!(response.contains("hello mock") && !response.contains("fixture-secret-header"));
        let large = runtime
            .call_tool("test-http", "echo", json!({"mode":"large"}))
            .await?;
        assert!(
            large.contains("hello") && large.contains("[已隐藏]") && large.ends_with(TRUNCATED)
        );
        assert!(large.len() <= OUTPUT_LIMIT + TRUNCATED.len() + 128);
        let structured = runtime
            .call_tool("test-http", "echo", json!({"mode":"structured"}))
            .await?;
        assert!(structured.contains("MCP 输出过长，已省略") && structured.len() < 256);
        // The rejected oversized request must not disturb the live transport.
        assert!(runtime
            .call_tool(
                "test-http",
                "echo",
                json!({"text":"x".repeat(OUTPUT_LIMIT)})
            )
            .await
            .is_err());
        assert!(runtime
            .call_tool("test-http", "echo", json!({"text":"still alive"}))
            .await?
            .contains("still alive"));
        assert!(runtime
            .call_tool("test-http", "unknown", json!({}))
            .await
            .is_err());
        assert!(runtime
            .call_tool("test-http", "hidden", json!({}))
            .await
            .is_err());
        Ok::<(), String>(())
    }
    .await;
    runtime.shutdown().await;
    finished.store(true, Ordering::SeqCst);
    server.join().unwrap();
    res.unwrap();
}

// An isolated Python fixture exercises actual stdio JSON-RPC on Linux and
// Windows runners. Skip only if the platform has no Python interpreter.
#[tokio::test]
async fn stdio_roundtrip() {
    let candidates = if cfg!(windows) {
        ["python", "python3"]
    } else {
        ["python3", "python"]
    };
    let Some(python) = candidates.into_iter().find(|name| {
        std::process::Command::new(name)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    }) else {
        return;
    };
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("mock_mcp.py");
    fs::write(&p,r#"
import sys,json,os,time
console_hidden=True
if os.name=='nt':
    import ctypes
    get_console_window=ctypes.windll.kernel32.GetConsoleWindow
    get_console_window.restype=ctypes.c_void_p
    console_hidden=get_console_window() is None
for line in sys.stdin.buffer:
    msg=json.loads(line.decode('utf-8'))
    ident=msg.get('id')
    if ident is None:
        continue
    method=msg.get('method')
    if method=='initialize':
        result={'protocolVersion':'2025-03-26','serverInfo':{'name':'stdio-fixture','version':'1'},'capabilities':{'tools':{}}}
    elif method=='tools/list':
        result={'tools':[{'name':'echo','inputSchema':{'type':'object','properties':{'text':{'type':'string'}}}}]}
    elif method=='tools/call':
        if msg['params']['arguments']['text']=='stall-fixture':
            time.sleep(30)
        result={'content':[{'type':'text','text':msg['params']['arguments']['text']+' '+os.environ.get('FIXTURE_TOKEN','missing')+' cwd-ok='+str(os.path.isfile('mock_mcp.py'))+' console-hidden='+str(console_hidden)+' internal-token-hidden='+str(not os.environ.get('RUST_TODO_PRIVATE_WORKER_TOKEN'))}]}
    else: result={}
    sys.stdout.buffer.write((json.dumps({'jsonrpc':'2.0','id':ident,'result':result},ensure_ascii=False)+'\n').encode('utf-8'))
    sys.stdout.buffer.flush()
"#).unwrap();
    let cwd = serde_json::to_string(&d.path().display().to_string()).unwrap();
    let script = serde_json::to_string(&p.display().to_string()).unwrap();
    fs::write(d.path().join("config.toml"),format!("[mcp_servers.stdio]\ncommand = \"{python}\"\nargs = [\"-u\",{script}]\ncwd = {cwd}\nenv = {{ FIXTURE_TOKEN = \"fixture-secret-token\" }}\nenv_vars = [\"RUST_TODO_PRIVATE_WORKER_TOKEN\", \"RUST_TODO_PRIVATE_WORKER_PORT\"]\ntool_timeout_sec = 1\n")).unwrap();
    let mut r = ExtensionRuntime {
        settings: ExtensionSettings::load_at(d.path(), d.path()).unwrap(),
        ..ExtensionRuntime::default()
    };
    let result = async {
        let list = r.list_tools(Some("stdio")).await?;
        assert!(list.contains("echo"));
        let out = r
            .call_tool("stdio", "echo", json!({"text":"quotes ' \" and 中文"}))
            .await?;
        assert!(out.contains("中文"), "stdio MCP must preserve UTF-8 text");
        assert!(
            out.contains("cwd-ok=True"),
            "stdio MCP must use configured cwd"
        );
        #[cfg(windows)]
        assert!(
            out.contains("console-hidden=True"),
            "Windows MCP child must have no console window"
        );
        assert!(
            out.contains("internal-token-hidden=True"),
            "worker token must not reach MCP child"
        );
        assert!(
            !out.contains("fixture-secret-token"),
            "stdio MCP must redact configured env secret"
        );
        assert!(
            out.contains("[已隐藏]"),
            "stdio MCP must indicate env secret redaction"
        );
        let start = std::time::Instant::now();
        let timeout = r
            .call_tool("stdio", "echo", json!({"text":"stall-fixture"}))
            .await
            .unwrap_err();
        assert!(
            timeout.contains("操作可能已经") && timeout.contains("隔离进程"),
            "{timeout}"
        );
        // A remote timeout can still have side effects. Retire the worker;
        // the next invocation must not spawn/replay against the same server.
        let retry = r
            .call_tool("stdio", "echo", json!({"text":"must not run"}))
            .await
            .unwrap_err();
        assert!(retry.contains("已经中断"), "{retry}");
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "blocked child was not stopped"
        );
        Ok::<(), String>(())
    }
    .await;
    r.shutdown().await;
    result.unwrap();
}
