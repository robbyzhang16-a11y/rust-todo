//! Process boundary for all MCP transports. The GUI/agent process never
//! handles the MCP server's stdio pipes; it speaks bounded, authenticated
//! framed JSON only over a private IPv4 loopback socket.
mod process;
use super::{
    config::Server,
    mcp::{CallFailure, Connection},
    output::serialized_len_within,
};
use process::{random_token, WorkerProcess, PORT_ENV, TOKEN_ENV, WORKER_FLAG};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    io,
    net::{Ipv4Addr, SocketAddrV4},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

const TOKEN_BYTES: usize = 64;
const IPC_STARTUP: Duration = Duration::from_secs(10);
const IPC_GRACE: Duration = Duration::from_secs(1);
const CONTROL_TIMEOUT: Duration = Duration::from_secs(3);
// Upper bound for 1 MiB validated config, allowing worst-case JSON escaping.
const REQUEST_LIMIT: usize = 8 * 1024 * 1024;
// Native responses already have a ~64 KiB content budget, but JSON escaping
// may multiply byte length. Stay below a fixed transport limit.
const REPLY_LIMIT: usize = 512 * 1024;

#[derive(Serialize, Deserialize)]
enum Request {
    Open {
        server: Box<Server>,
        timeout: Duration,
    },
    Catalog {
        needs_confirmation: bool,
    },
    Call {
        tool: String,
        args: Map<String, Value>,
        timeout: Duration,
    },
    Close,
    #[cfg(test)]
    Crash,
}
type Reply = Result<String, String>;

#[derive(Serialize, Deserialize)]
enum WireReply {
    Ok(String),
    Rejected(String),
    Uncertain(String),
}

async fn send<T: Serialize>(
    stream: &mut (impl AsyncWrite + Unpin),
    value: &T,
    limit: usize,
) -> io::Result<()> {
    let n = serialized_len_within(value, limit)
        .ok_or_else(|| io::Error::other("IPC frame exceeds limit"))?;
    let data = serde_json::to_vec(value).map_err(|_| io::Error::other("IPC encoding failed"))?;
    if n != data.len() {
        return Err(io::Error::other("IPC frame changed"));
    }
    stream.write_u32(n as u32).await?;
    stream.write_all(&data).await?;
    stream.flush().await
}
async fn receive<T: DeserializeOwned>(
    stream: &mut (impl AsyncRead + Unpin),
    limit: usize,
) -> io::Result<T> {
    let n = stream.read_u32().await? as usize;
    if n == 0 || n > limit {
        return Err(io::Error::other("invalid IPC frame length"));
    }
    let mut data = vec![0; n];
    stream.read_exact(&mut data).await?;
    serde_json::from_slice(&data).map_err(|_| io::Error::other("invalid IPC frame"))
}

pub(super) struct IsolatedConnection {
    server: String,
    // Take/drop on broken IPC. A dead connection remains in the runtime's
    // map, so an unconfirmed external side effect is never replayed.
    process: Option<WorkerProcess>,
    stream: Option<TcpStream>,
    in_flight: bool,
}
impl IsolatedConnection {
    pub(super) async fn open(server: &Server, timeout: Duration) -> Result<Self, String> {
        let name = &server.name;
        let token = random_token().map_err(|_| "无法生成 MCP 本地连接认证".to_owned())?;
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| "无法创建 MCP 本地连接".to_owned())?;
        let port = listener
            .local_addr()
            .map_err(|_| "无法获取 MCP 本地端口".to_owned())?
            .port();
        let mut process = WorkerProcess::spawn(port, &token)
            .map_err(|_| format!("MCP {name}：无法启动隔离进程或创建进程清理边界"))?;
        let authenticated = tokio::time::timeout(IPC_STARTUP, async {
            loop {
                let (mut peer, addr) = listener.accept().await?;
                if !addr.ip().is_loopback() {
                    continue;
                }
                let mut actual = [0u8; TOKEN_BYTES];
                if tokio::time::timeout(Duration::from_millis(500), peer.read_exact(&mut actual))
                    .await
                    .is_ok_and(|r| r.is_ok())
                    && actual
                        .iter()
                        .zip(token.bytes())
                        .fold(0u8, |diff, (a, b)| diff | (a ^ b))
                        == 0
                {
                    return Ok::<_, io::Error>(peer);
                }
            }
        })
        .await;
        let stream = match authenticated {
            Ok(Ok(stream)) => stream,
            _ => {
                return Err(format!(
                    "MCP {name}：隔离进程启动失败{}",
                    process
                        .exit_code()
                        .map(|c| format!("（{c}）"))
                        .unwrap_or_default()
                ))
            }
        };
        drop(listener);
        let mut connection = Self {
            server: name.clone(),
            process: Some(process),
            stream: Some(stream),
            in_flight: false,
        };
        connection
            .rpc(
                Request::Open {
                    server: Box::new(server.clone()),
                    timeout,
                },
                timeout + IPC_GRACE,
            )
            .await?;
        Ok(connection)
    }
    fn failed(&mut self, reason: &str) -> String {
        // EOF may reach us just before the worker's kernel exit status becomes
        // observable. Include code if available, never a raw credential/path.
        let code = self
            .process
            .as_mut()
            .map(|process| {
                let pid = process.id();
                match process.exit_code() {
                    Some(code) => format!("（PID {pid}，{code}）"),
                    None => format!("（PID {pid}）"),
                }
            })
            .unwrap_or_default();
        self.stream.take();
        self.process.take();
        self.in_flight = false;
        format!("MCP {}：隔离进程{reason}{code}；主程序继续运行。本次工具操作可能已执行，请先核实，不要自动重试。", self.server)
    }
    async fn rpc(&mut self, request: Request, timeout: Duration) -> Reply {
        if self.in_flight || self.stream.is_none() {
            return Err(self.failed("已经中断"));
        }
        self.in_flight = true;
        let result = tokio::time::timeout(timeout, async {
            let stream = self.stream.as_mut().expect("checked stream");
            send(stream, &request, REQUEST_LIMIT).await?;
            receive::<WireReply>(stream, REPLY_LIMIT).await
        })
        .await;
        self.in_flight = false;
        match result {
            Ok(Ok(WireReply::Ok(reply))) => Ok(reply),
            Ok(Ok(WireReply::Rejected(error))) => Err(error),
            Ok(Ok(WireReply::Uncertain(error))) => {
                Err(format!("{error}；{}", self.failed("已中断")))
            }
            Ok(Err(_)) => Err(self.failed("通信失败或异常退出")),
            Err(_) => Err(self.failed("超时")),
        }
    }
    pub(super) async fn catalog(&mut self, needs_confirmation: bool) -> Reply {
        self.rpc(Request::Catalog { needs_confirmation }, CONTROL_TIMEOUT)
            .await
    }
    pub(super) async fn call_tool(
        &mut self,
        tool: &str,
        args: Map<String, Value>,
        timeout: Duration,
    ) -> Reply {
        self.rpc(
            Request::Call {
                tool: tool.to_owned(),
                args,
                timeout,
            },
            timeout + IPC_GRACE,
        )
        .await
    }
    pub(super) async fn close(mut self) {
        if !self.in_flight && self.stream.is_some() {
            let _ = self.rpc(Request::Close, CONTROL_TIMEOUT + IPC_GRACE).await;
        }
        // Dropping the process guard always terminates remaining descendants,
        // including a blocked native stdio read.
    }
}

/// Handle helper mode before GUI setup, singleton lock, or local history
/// access. Worker mode only receives its specific validated server over IPC.
pub(crate) fn handle_command_line() -> bool {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new(WORKER_FLAG)) {
        worker_entry();
        std::process::exit(0);
    }
    false
}
pub(super) fn is_internal_env(name: &str) -> bool {
    name.eq_ignore_ascii_case(PORT_ENV) || name.eq_ignore_ascii_case(TOKEN_ENV)
}
fn worker_entry() {
    let Some(port) = std::env::var(PORT_ENV)
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|p| *p != 0)
    else {
        return;
    };
    let Ok(token) = std::env::var(TOKEN_ENV) else {
        return;
    };
    // Child MCP environment is always explicitly constructed (see mcp.rs);
    // its dynamic/static env references cannot use these reserved names.
    // Do not mutate the process-wide environment, even in the test harness.
    if token.len() != TOKEN_BYTES || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return;
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::{SetErrorMode, SEM_NOGPFAULTERRORBOX};
        // Worker failure is surfaced by the parent, not a crash dialog.
        SetErrorMode(SEM_NOGPFAULTERRORBOX);
    }
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    else {
        return;
    };
    let _ = runtime.block_on(worker(port, &token));
    runtime.shutdown_timeout(Duration::from_millis(100));
}
async fn worker(port: u16, token: &str) -> io::Result<()> {
    let stream = TcpStream::connect(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)).await?;
    let (mut reader, mut writer) = stream.into_split();
    writer.write_all(token.as_bytes()).await?;
    let Request::Open { server, timeout } = receive(&mut reader, REQUEST_LIMIT).await? else {
        return Err(io::Error::other("missing Open request"));
    };
    if !server.enabled || server.issue.is_some() {
        return Err(io::Error::other("invalid server"));
    }
    // The parent sends exactly one request at a time. Watch peer closure
    // while waiting on external I/O so an orphan cannot remain indefinitely.
    let opened = tokio::select! {
        _ = reader.read_u8() => return Ok(()),
        result = tokio::time::timeout(timeout, Connection::open(&server)) => result,
    };
    let mut conn = match opened {
        Ok(Ok(conn)) => conn,
        error => {
            let error = match error {
                Ok(Err(e)) => e,
                _ => format!("MCP {}：连接超时", server.name),
            };
            send(&mut writer, &WireReply::Rejected(error), REPLY_LIMIT).await?;
            return Ok(());
        }
    };
    send(&mut writer, &WireReply::Ok(String::new()), REPLY_LIMIT).await?;
    loop {
        let Ok(request) = receive::<Request>(&mut reader, REQUEST_LIMIT).await else {
            break;
        };
        let result = match request {
            Request::Catalog { needs_confirmation } => {
                WireReply::Ok(conn.catalog(needs_confirmation))
            }
            Request::Call {
                tool,
                args,
                timeout,
            } => {
                if tool.len() > 128
                    || !server.allows_tool(&tool)
                    || serialized_len_within(&args, 64 * 1024).is_none()
                {
                    WireReply::Rejected("MCP 工具未启用或参数无效".into())
                } else {
                    match tokio::select! {
                        _ = reader.read_u8() => break,
                        result = conn.call_tool(&server.name, &tool, args, timeout) => result,
                    } {
                        Ok(text) => WireReply::Ok(text),
                        Err(CallFailure::Rejected(text)) => WireReply::Rejected(text),
                        Err(CallFailure::Uncertain(text)) => WireReply::Uncertain(text),
                    }
                }
            }
            Request::Close => break,
            Request::Open { .. } => break,
            #[cfg(test)]
            Request::Crash => std::process::abort(),
        };
        let uncertain = matches!(&result, WireReply::Uncertain(_));
        if send(&mut writer, &result, REPLY_LIMIT).await.is_err() || uncertain {
            break;
        }
    }
    conn.close().await;
    let _ = send(&mut writer, &WireReply::Ok(String::new()), REPLY_LIMIT).await;
    Ok(())
}

#[cfg(test)]
mod tests;
