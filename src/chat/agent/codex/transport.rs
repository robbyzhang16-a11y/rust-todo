//! A small isolated stdio relay. The GUI process never reads Windows child pipes.
use super::process::{random_token, WorkerProcess, PORT_ENV, TOKEN_ENV, WORKER_FLAG};
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};
const LIMIT: usize = 16 * 1024 * 1024;
fn read_line(reader: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let n = reader
        .take((LIMIT + 1) as u64)
        .read_until(b'\n', &mut line)?;
    if n == 0 {
        return Ok(None);
    }
    if n > LIMIT || !line.ends_with(b"\n") {
        return Err(io::Error::other("Codex frame too large or incomplete"));
    }
    Ok(Some(line))
}
fn write_json(stream: &mut impl Write, value: &Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    if bytes.len() >= LIMIT {
        return Err(io::Error::other("Codex request exceeds frame limit"));
    }
    stream.write_all(&bytes)?;
    stream.write_all(b"\n")?;
    stream.flush()
}
pub(super) struct Transport {
    process: WorkerProcess,
    stream: TcpStream,
    pub(super) rx: Receiver<Result<Value, String>>,
}
impl Transport {
    pub(super) fn open(path: &Path, cwd: &Path) -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let token = random_token().map_err(|e| e.to_string())?;
        let process = WorkerProcess::spawn(
            listener.local_addr().map_err(|e| e.to_string())?.port(),
            &token,
        )
        .map_err(|e| format!("无法启动 Codex 隔离进程：{e}"))?;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut stream = loop {
            if Instant::now() >= deadline {
                return Err("Codex 隔离进程启动超时".into());
            }
            match listener.accept() {
                Ok((mut peer, addr)) if addr.ip().is_loopback() => {
                    // Winsock accept inherits the listener's non-blocking mode.
                    // Switch the connected socket to blocking before reading frames.
                    peer.set_nonblocking(false).map_err(|e| e.to_string())?;
                    peer.set_read_timeout(Some(Duration::from_millis(500)))
                        .map_err(|e| e.to_string())?;
                    let mut actual = [0; 64];
                    if peer.read_exact(&mut actual).is_ok()
                        && actual
                            .iter()
                            .zip(token.bytes())
                            .fold(0u8, |d, (a, b)| d | (a ^ b))
                            == 0
                    {
                        break peer;
                    }
                }
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Err(e) => return Err(e.to_string()),
            }
        };
        stream.set_read_timeout(None).map_err(|e| e.to_string())?;
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .map_err(|e| e.to_string())?;
        write_json(&mut stream, &json!({"path":path,"cwd":cwd})).map_err(|e| e.to_string())?;
        let mut incoming = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
        let (tx, rx) = mpsc::sync_channel(16);
        std::thread::Builder::new()
            .name("codex-ipc-reader".into())
            .spawn(move || loop {
                let value = match read_line(&mut incoming) {
                    Ok(Some(bytes)) => serde_json::from_slice::<Value>(&bytes)
                        .map_err(|_| "Codex 返回无效 JSON".to_owned()),
                    Ok(None) => Err("Codex 连接关闭".into()),
                    Err(e) => Err(format!("Codex 连接中断：{e}")),
                };
                let failed = value.is_err();
                if tx.send(value).is_err() || failed {
                    break;
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            process,
            stream,
            rx,
        })
    }
    pub(super) fn send(&mut self, msg: Value) -> Result<(), String> {
        write_json(&mut self.stream, &msg).map_err(|e| format!("Codex 通信失败：{e}"))
    }
    // Normal completion gives the native server time to flush its rollout
    // after closing stdin; crashes/cancel still have bounded process cleanup.
    pub(super) fn finish(&mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Write);
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            match self.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(Ok(_)) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                _ => break,
            }
        }
    }
    pub(super) fn failure(&mut self, reason: &str) -> String {
        let pid = self.process.id();
        let code = self.process.exit_code().unwrap_or_default();
        format!("{reason}（Codex 隔离进程 PID {pid} {code}）。已执行的操作可能生效，请核实，不会自动重试。")
    }
}
impl Drop for Transport {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

pub(crate) fn handle_command_line() -> bool {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new(WORKER_FLAG)) {
        return false;
    }
    let _ = relay();
    true
}
pub(super) fn relay() -> io::Result<()> {
    let port = std::env::var(PORT_ENV)
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .ok_or_else(|| io::Error::other("missing port"))?;
    let token = std::env::var(TOKEN_ENV).map_err(io::Error::other)?;
    if token.len() != 64 {
        return Err(io::Error::other("invalid token"));
    }
    std::env::remove_var(PORT_ENV);
    std::env::remove_var(TOKEN_ENV);
    let mut socket = TcpStream::connect(("127.0.0.1", port))?;
    socket.write_all(token.as_bytes())?;
    let mut reader = BufReader::new(socket.try_clone()?);
    let config: Value = serde_json::from_slice(
        &read_line(&mut reader)?.ok_or_else(|| io::Error::other("missing start"))?,
    )
    .map_err(io::Error::other)?;
    let path = config["path"]
        .as_str()
        .ok_or_else(|| io::Error::other("missing path"))?;
    let cwd = config["cwd"]
        .as_str()
        .ok_or_else(|| io::Error::other("missing cwd"))?;
    #[cfg(test)]
    if Path::new(path) == std::env::current_exe()?.as_path() {
        return super::tests::fixture(reader, socket);
    }
    let mut cmd = Command::new(path);
    cmd.args(["app-server", "--listen", "stdio://"])
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            write_json(
                &mut socket,
                &json!({"bridge":"error","message":format!("无法启动 Codex CLI：{e}")}),
            )?;
            return Ok(());
        }
    };
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("missing stdin"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("missing stdout"))?;
    write_json(&mut socket, &json!({"bridge":"ready"}))?;
    let output = std::thread::spawn(move || -> io::Result<()> {
        let result = (|| {
            let mut stdout = BufReader::new(stdout);
            while let Some(line) = read_line(&mut stdout)? {
                socket.write_all(&line)?;
            }
            Ok(())
        })();
        let _ = socket.shutdown(std::net::Shutdown::Both);
        result
    });
    while let Ok(Some(line)) = read_line(&mut reader) {
        if stdin.write_all(&line).and_then(|_| stdin.flush()).is_err() {
            break;
        }
    }
    drop(stdin);
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        if child.try_wait()?.is_some() {
            break;
        }
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = output.join();
    Ok(())
}
