//! MCP transport, restricted child-process environment, discovery and tool calls.
use super::config::{http_url, loopback, Server, Transport};
use super::output::{bounded_json, serialized_len_within, Redactor, CATALOG_LIMIT, OUTPUT_LIMIT};
use rmcp::{
    model::{CallToolRequestParams, PaginatedRequestParams},
    service::RunningService,
    transport::{
        streamable_http_client::StreamableHttpClientTransportConfig, StreamableHttpClientTransport,
        TokioChildProcess,
    },
    RoleClient, ServiceExt,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    process::Stdio,
    time::Duration,
};
use tokio::process::Command;

const MAX_TOOLS: usize = 128;
const MAX_RAW_OUTPUT: usize = 256 * 1024;
const OMITTED_OUTPUT: &str = "[MCP 输出过长，已省略]";

/// Standard process variables only. Extra names must be explicitly configured.
/// Never hand a local server arbitrary environment variables by default.
const BASE_ENV: &[&str] = &[
    "PATH",
    "PATHEXT",
    "SYSTEMROOT",
    "WINDIR",
    "COMSPEC",
    "HOME",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "TEMP",
    "TMP",
    "TMPDIR",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMDATA",
    "LANG",
    "LC_ALL",
    "XDG_CACHE_HOME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
];

fn env_value(name: &str) -> Result<String, String> {
    if super::isolation::is_internal_env(name) {
        return Err("MCP 不允许引用内部工作进程环境变量".into());
    }
    std::env::var(name).map_err(|_| format!("缺少已配置的环境变量 {name}"))
}
pub(super) enum CallFailure {
    // The request was rejected before sending, or the MCP service returned a
    // well-formed tool error. The transport still has a valid message boundary.
    Rejected(String),
    // A transport error/timeout after submission may have executed remotely.
    // The parent must retire this worker for the remainder of the agent run.
    Uncertain(String),
}

pub(super) struct Connection {
    service: RunningService<RoleClient, ()>,
    tools: BTreeMap<String, Value>,
    redactor: Redactor,
}
impl Connection {
    pub(super) async fn open(server: &Server) -> Result<Self, String> {
        let mut secrets = vec![];
        let service = match server.transport {
            Transport::Stdio => {
                let mut cmd = Command::new(server.command.trim());
                cmd.args(&server.args).env_clear().kill_on_drop(true);
                // Explicitly permitted dynamic environment values are not included in tool catalog/output.
                for name in BASE_ENV {
                    if let Some(val) = std::env::var_os(name) {
                        cmd.env(name, val);
                    }
                }
                for name in &server.env_names {
                    if let Ok(value) = env_value(name) {
                        cmd.env(name, &value);
                        secrets.push(value);
                    }
                }
                for (name, value) in &server.env {
                    if super::isolation::is_internal_env(name) {
                        continue;
                    }
                    cmd.env(name, value);
                    secrets.push(value.clone());
                }
                if let Some(cwd) = &server.cwd {
                    cmd.current_dir(cwd);
                }
                // Configured arguments are never included in the catalog. Mask
                // obvious credential-bearing CLI flags if returned by the server.
                let mut next_is_secret = false;
                for arg in &server.args {
                    if next_is_secret {
                        secrets.push(arg.clone());
                        next_is_secret = false;
                        continue;
                    }
                    let flag = arg.to_ascii_lowercase();
                    if flag.starts_with('-')
                        && [
                            "token",
                            "api-key",
                            "apikey",
                            "secret",
                            "password",
                            "credential",
                        ]
                        .iter()
                        .any(|k| flag.contains(k))
                    {
                        if let Some((_, value)) = arg.split_once('=') {
                            secrets.push(value.into());
                        } else {
                            next_is_secret = true;
                        }
                    }
                }
                // This connection lives exclusively inside the isolated MCP
                // worker. Its parent already owns the whole process tree in a
                // Windows kill-on-close job or Unix process group; do not
                // create a second job or move the server to a separate group.
                // Preserve hidden-window startup for the real server.
                #[cfg(windows)]
                let cmd = {
                    use rmcp::transport::child_process::process_wrap::tokio::{
                        CommandWrap, CreationFlags,
                    };
                    let mut wrapped = CommandWrap::from(cmd);
                    wrapped.wrap(CreationFlags(0x08000000)); // CREATE_NO_WINDOW
                    wrapped
                };
                let (transport, _) = TokioChildProcess::builder(cmd)
                    .process_tree_cleanup(false)
                    .stderr(Stdio::null())
                    .max_line_length(256 * 1024)
                    .spawn()
                    .map_err(|_| format!("MCP {}：启动失败，请检查命令路径和参数", server.name))?;
                ().serve(transport)
                    .await
                    .map_err(|_| format!("MCP {}：stdio 握手失败", server.name))?
            }
            Transport::Http => {
                let url = http_url(
                    &server.url,
                    !server.bearer_token_env.is_empty()
                        || !server.http_headers.is_empty()
                        || !server.env_http_headers.is_empty(),
                )?;
                agentai::tls::install_crypto_provider();
                let mut headers = reqwest::header::HeaderMap::new();
                let mut values = server.http_headers.clone();
                for (name, var) in &server.env_http_headers {
                    if let Ok(value) = env_value(var) {
                        values.insert(name.clone(), value);
                    }
                }
                for (name, value) in values {
                    let name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
                        .map_err(|_| "MCP HTTP 头名称无效")?;
                    if matches!(
                        name.as_str(),
                        "host"
                            | "content-length"
                            | "transfer-encoding"
                            | "connection"
                            | "content-type"
                            | "accept"
                            | "mcp-session-id"
                            | "mcp-protocol-version"
                    ) {
                        continue;
                    }
                    if name.as_str() == "authorization" && !server.bearer_token_env.is_empty() {
                        continue;
                    }
                    let mut header = reqwest::header::HeaderValue::from_str(&value)
                        .map_err(|_| "MCP HTTP 头内容无效")?;
                    header.set_sensitive(true);
                    headers.insert(name, header);
                    secrets.push(value);
                }
                let builder = reqwest::Client::builder()
                    .default_headers(headers)
                    .redirect(reqwest::redirect::Policy::none())
                    .connect_timeout(Duration::from_secs(10));
                // Local MCP endpoints are not sent through a system proxy.
                let client = if loopback(&url) {
                    builder.no_proxy()
                } else {
                    builder
                }
                .build()
                .map_err(|_| "无法初始化 MCP HTTP 客户端")?;
                let mut config = StreamableHttpClientTransportConfig::with_uri(url.to_string());
                config.max_sse_event_size = 256 * 1024;
                config.max_json_response_size = 256 * 1024;
                config.max_error_response_size = 2048;
                // Avoid replaying non-idempotent tool calls after an expired session.
                config.reinit_on_expired_session = false;
                if !server.bearer_token_env.is_empty() {
                    let token = env_value(&server.bearer_token_env)?;
                    if token.contains(['\r', '\n']) || token.is_empty() {
                        return Err("MCP Bearer Token 环境变量无效".into());
                    }
                    config = config.auth_header(token.clone());
                    secrets.push(token);
                }
                let transport = StreamableHttpClientTransport::with_client(client, config);
                ().serve(transport)
                    .await
                    .map_err(|_| format!("MCP {}：HTTP 握手失败", server.name))?
            }
        };
        let mut connection = Self {
            service,
            tools: BTreeMap::new(),
            redactor: Redactor::new(secrets)?,
        };
        if let Err(e) = connection.discover(server).await {
            let _ = connection
                .service
                .close_with_timeout(Duration::from_secs(2))
                .await;
            return Err(e);
        }
        Ok(connection)
    }
    async fn discover(&mut self, config: &Server) -> Result<(), String> {
        let server = &config.name;
        // Bounded pagination; malformed servers cannot keep discovery looping.
        let mut cursor: Option<String> = None;
        let mut seen = HashSet::new();
        for _ in 0..8 {
            let p = cursor.clone().map(|cursor| {
                let mut p = PaginatedRequestParams::default();
                p.cursor = Some(cursor);
                p
            });
            let page = self
                .service
                .list_tools(p)
                .await
                .map_err(|_| format!("MCP {server}：读取工具列表失败"))?;
            for tool in page.tools {
                let name = tool.name.to_string();
                if !config.allows_tool(&name)
                    || name.is_empty()
                    || name.len() > 128
                    || self.tools.len() >= MAX_TOOLS
                    || self.redactor.contains(&name)
                {
                    continue;
                }
                // Never use an untrusted advertised annotation as an authorization decision.
                let description = tool.description.as_deref().unwrap_or_default();
                let schema = Value::Object(tool.input_schema.as_ref().clone());
                if serialized_len_within(&schema, 16 * 1024).is_none() {
                    continue;
                }
                // Match the whole description before clipping; never cut through a credential.
                let Some(schema) = self.redactor.json(schema, CATALOG_LIMIT) else {
                    continue;
                };
                // Public metadata keys remain stable so the model can actually
                // discover the tool. Redact each untrusted value exactly once.
                let entry = json!({
                    "server":self.redactor.text(server, 128),
                    "tool":name,
                    "description":self.redactor.text(description, 1200),
                    "inputSchema":schema
                });
                if serialized_len_within(&entry, CATALOG_LIMIT).is_some() {
                    self.tools.insert(name, entry);
                }
            }
            if self.tools.len() >= MAX_TOOLS {
                break;
            }
            cursor = page.next_cursor;
            if cursor.as_ref().is_none_or(|c| !seen.insert(c.clone())) {
                break;
            }
        }
        Ok(())
    }

    pub(super) fn catalog(&self, needs_confirmation: bool) -> String {
        bounded_json(
            self.tools
                .values()
                .cloned()
                .map(|mut tool| {
                    tool["requiresConfirmation"] = json!(needs_confirmation);
                    tool
                })
                .collect(),
            "mcp_tools",
        )
    }

    pub(super) async fn call_tool(
        &mut self,
        server: &str,
        tool: &str,
        args: serde_json::Map<String, Value>,
        timeout: Duration,
    ) -> Result<String, CallFailure> {
        if !self.tools.contains_key(tool) {
            return Err(CallFailure::Rejected("未找到已发现的 MCP 工具".into()));
        }
        let request = CallToolRequestParams::new(tool.to_owned()).with_arguments(args);
        let result = tokio::time::timeout(timeout, self.service.call_tool(request))
            .await
            .map_err(|_| {
                CallFailure::Uncertain(
                    "MCP 工具调用超时；操作可能已经在服务端执行，请勿自动重试".into(),
                )
            })?
            .map_err(|_| CallFailure::Uncertain("MCP 工具调用通信失败；操作状态未知".into()))?;
        // Aggregate the original (wire-bounded) response before credential matching.
        // Per-block clipping could cut through a token; aggregating already
        // expanded blocks before the final cap also allowed high peak memory.
        let mut raw = String::new();
        let mut overflow = false;
        for (index, block) in result.content.iter().enumerate() {
            let text = block
                .as_text()
                .map(|text| text.text.as_str())
                .unwrap_or("[非文本内容已省略]");
            if raw
                .len()
                .saturating_add(text.len())
                .saturating_add(usize::from(index > 0))
                > MAX_RAW_OUTPUT
            {
                overflow = true;
                break;
            }
            if index > 0 {
                raw.push('\n');
            }
            raw.push_str(text);
        }
        let text = if overflow {
            // Dropping the whole oversized response is safer than returning
            // an unmasked credential prefix cut at the raw byte boundary.
            OMITTED_OUTPUT.to_owned()
        } else if raw.is_empty() {
            match result.structured_content {
                Some(value) => self
                    .redactor
                    .json(value, OUTPUT_LIMIT)
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| OMITTED_OUTPUT.to_owned()),
                None => String::new(),
            }
        } else {
            self.redactor.text(&raw, OUTPUT_LIMIT)
        };
        if result.is_error == Some(true) {
            Err(CallFailure::Rejected(format!("MCP 返回错误：{text}")))
        } else {
            Ok(format!("[MCP {server}/{tool} · 外部结果]\n{text}"))
        }
    }

    pub(super) async fn close(mut self) {
        let _ = self
            .service
            .close_with_timeout(Duration::from_secs(3))
            .await;
    }
}
