//! Asynchronous native PTY / ConPTY session and bounded VT100 screen state.
use super::shell::{prompt_number, shell_builder};
use eframe::egui::Context;
use portable_pty::{native_pty_system, PtySize};
use std::{
    io::{Read, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

const SCROLLBACK: usize = 1000;

pub(super) struct TerminalState {
    parser: vt100::Parser,
    pub(super) generation: u64,
    pub(super) prompt: u64,
    size: PtySize,
    pub(super) status: String,
    pub(super) closed: bool,
}

impl TerminalState {
    pub(super) fn new(size: PtySize) -> Self {
        Self {
            parser: vt100::Parser::new(size.rows, size.cols, SCROLLBACK),
            generation: 1,
            prompt: 0,
            size,
            status: "正在启动 Bash…".into(),
            closed: false,
        }
    }
    pub(super) fn process(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
        let screen = self.parser.screen().contents();
        if let Some(n) = prompt_number(&screen) {
            self.prompt = self.prompt.max(n);
        }
        self.generation = self.generation.wrapping_add(1);
    }
    pub(super) fn output(&mut self) -> String {
        // Read bounded scrollback from oldest to newest, then viewport. Always
        // restore offset = 0 before processing subsequent bytes.
        self.parser.screen_mut().set_scrollback(SCROLLBACK);
        let mut offset = self.parser.screen().scrollback();
        let rows = usize::from(self.size.rows);
        let mut lines = Vec::with_capacity(offset + rows);
        while offset > 0 {
            self.parser.screen_mut().set_scrollback(offset);
            lines.extend(self.parser.screen().rows(0, 200).take(offset.min(rows)));
            offset = offset.saturating_sub(rows);
        }
        self.parser.screen_mut().set_scrollback(0);
        lines.extend(self.parser.screen().rows(0, self.size.cols));
        while lines.last().is_some_and(|line| line.is_empty()) {
            lines.pop();
        }
        lines.join("\n")
    }
    fn finish(&mut self, status: String) {
        self.status = status;
        self.closed = true;
        self.generation = self.generation.wrapping_add(1);
    }
}

pub(super) type Shared = Arc<Mutex<TerminalState>>;
pub(super) enum Control {
    Resize(PtySize),
    Close,
}
pub(super) struct Session {
    pub(super) shared: Shared,
    pub(super) input: mpsc::SyncSender<Vec<u8>>,
    pub(super) control: mpsc::Sender<Control>,
}

impl Session {
    pub(super) fn start(exe: PathBuf, size: PtySize, ctx: Context) -> Self {
        let shared = Arc::new(Mutex::new(TerminalState::new(size)));
        let (input, input_rx) = mpsc::sync_channel::<Vec<u8>>(8);
        let (control, control_rx) = mpsc::channel();
        let state = shared.clone();
        let replies = input.clone();
        thread::spawn(move || {
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_pty(
                    exe,
                    size,
                    input_rx,
                    replies,
                    control_rx,
                    state.clone(),
                    ctx.clone(),
                )
            }));
            let status = match res {
                Ok(Ok(s)) => s,
                Ok(Err(e)) => format!("Bash 启动或运行失败：{e}"),
                Err(_) => "Bash 终端初始化失败（Windows 需要支持 ConPTY）。".into(),
            };
            if let Ok(mut s) = state.lock() {
                s.finish(status);
            }
            ctx.request_repaint();
        });
        Self {
            shared,
            input,
            control,
        }
    }
    pub(super) fn alive(&self) -> bool {
        self.shared.lock().map(|s| !s.closed).unwrap_or(false)
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.control.send(Control::Close);
    }
}

fn run_pty(
    exe: PathBuf,
    size: PtySize,
    input: mpsc::Receiver<Vec<u8>>,
    replies: mpsc::SyncSender<Vec<u8>>,
    control: mpsc::Receiver<Control>,
    state: Shared,
    ctx: Context,
) -> Result<String, String> {
    let pair = native_pty_system()
        .openpty(size)
        .map_err(|e| e.to_string())?;
    let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    let mut writer = pair.master.take_writer().map_err(|e| e.to_string())?;
    // A blocking write or ConPTY cleanup must never stall the UI thread.
    let reader_state = state.clone();
    let reader_ctx = ctx.clone();
    let quit = Arc::new(AtomicBool::new(false));
    struct QuitOnDrop(Arc<AtomicBool>);
    impl Drop for QuitOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
    let _quit_on_drop = QuitOnDrop(quit.clone());
    let read_thread = thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut sequence = Vec::with_capacity(5);
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if let Ok(mut s) = reader_state.lock() {
                        s.process(&buf[..n]);
                        // Windows ConPTY with INHERIT_CURSOR can query the
                        // terminal position asynchronously. Also handle
                        // Bash/application DSR queries, including split reads.
                        for &b in &buf[..n] {
                            sequence.push(b);
                            if sequence.ends_with(b"\x1b[6n") || sequence.ends_with(b"\x1b[?6n") {
                                let (r, c) = s.parser.screen().cursor_position();
                                let prefix = if sequence.ends_with(b"\x1b[?6n") {
                                    "?"
                                } else {
                                    ""
                                };
                                let reply = format!("\x1b[{prefix}{};{}R", r + 1, c + 1);
                                let _ = replies.try_send(reply.into_bytes());
                            }
                            if sequence.len() > 5 {
                                sequence.remove(0);
                            }
                        }
                    }
                    reader_ctx.request_repaint();
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    });
    let writer_state = state.clone();
    let writer_ctx = ctx.clone();
    let writer_quit = quit.clone();
    thread::spawn(move || {
        while !writer_quit.load(Ordering::Relaxed) {
            let bytes = match input.recv_timeout(Duration::from_millis(50)) {
                Ok(bytes) => bytes,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            if let Err(e) = writer.write_all(&bytes).and_then(|_| writer.flush()) {
                if let Ok(mut s) = writer_state.lock() {
                    if !s.closed {
                        s.status = format!("Bash 写入失败：{e}");
                        s.generation = s.generation.wrapping_add(1);
                    }
                }
                writer_ctx.request_repaint();
                break;
            }
        }
    });
    // Start draining both pipe directions before creating the shell; older
    // ConPTY implementations can block on a cursor-position query.
    let mut child = match pair.slave.spawn_command(shell_builder(&exe)) {
        Ok(child) => child,
        Err(e) => {
            quit.store(true, Ordering::Relaxed);
            return Err(e.to_string());
        }
    };
    drop(pair.slave);
    if let Ok(mut s) = state.lock() {
        s.status = "Bash 已连接".into();
    }
    ctx.request_repaint();
    let status = loop {
        if let Some(code) = child.try_wait().map_err(|e| e.to_string())? {
            break format!("Bash 已退出 · {code}");
        }
        match control.recv_timeout(Duration::from_millis(50)) {
            Ok(Control::Resize(next)) => {
                // Update the parser before applying the PTY size so output from
                // the shell's resize handler is interpreted at the new size.
                if let Ok(mut s) = state.lock() {
                    s.parser.screen_mut().set_size(next.rows, next.cols);
                    s.size = next;
                    s.generation = s.generation.wrapping_add(1);
                }
                if let Err(e) = pair.master.resize(next) {
                    if let Ok(mut s) = state.lock() {
                        s.status = format!("终端尺寸调整失败：{e}");
                    }
                }
                ctx.request_repaint();
            }
            Ok(Control::Close) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                let _ = child.kill();
                let until = Instant::now() + Duration::from_secs(1);
                while Instant::now() < until {
                    if !matches!(child.try_wait(), Ok(None)) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(20));
                }
                break "Bash 已断开".into();
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    };
    // The reader stays live while the pseudoconsole is being closed (important
    // on older Windows builds, where closing can wait for output to drain).
    quit.store(true, Ordering::Relaxed);
    drop(pair.master);
    // Do not join indefinitely if a deliberately backgrounded process holds
    // the Unix slave open. The reader owns no GUI state outside this session.
    if read_thread.is_finished() {
        let _ = read_thread.join();
    }
    Ok(status)
}
