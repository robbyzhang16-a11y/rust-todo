//! One lazy native Codex app-server per ChatPanel. Codex owns the agent loop
//! and durable threads. This worker manages only process/transport lifecycle.
use super::protocol::Runtime;
use crate::chat::{
    agent::bridge::{Bridge, WorkerEvent},
    config::Settings,
};
use std::{
    panic::AssertUnwindSafe,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};
use tokio::sync::oneshot;

pub(in crate::chat::agent) struct RunJob {
    pub settings: Settings,
    pub dir: PathBuf,
    pub thread: Option<String>,
    pub fork_before: Option<String>,
    pub prompt: String,
    pub bridge: Bridge,
    pub stop: oneshot::Receiver<()>,
    pub steer: mpsc::Receiver<String>,
}
pub(in crate::chat) struct CodexService {
    sender: mpsc::Sender<RunJob>,
    connected: Arc<AtomicBool>,
    #[cfg(test)]
    launches: Arc<AtomicUsize>,
}
impl CodexService {
    pub(in crate::chat::agent) fn spawn() -> Result<Self, String> {
        let (sender, receiver) = mpsc::channel::<RunJob>();
        let connected = Arc::new(AtomicBool::new(false));
        let state = connected.clone();
        let launches = Arc::new(AtomicUsize::new(0));
        let counter = launches.clone();
        std::thread::Builder::new()
            .name("todo-codex-service".into())
            .spawn(move || {
                let mut runtime = None;
                let mut last_context: Option<eframe::egui::Context> = None;
                let mut last_dir: Option<PathBuf> = None;
                loop {
                    match receiver.recv_timeout(Duration::from_millis(100)) {
                        Ok(job) => {
                            last_context = Some(job.bridge.ctx.clone());
                            last_dir = Some(job.dir.clone());
                            let bridge = job.bridge.clone();
                            let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
                                execute(&mut runtime, job, &state, &counter)
                            }));
                            let error = match outcome {
                                Ok(Ok(error)) => error,
                                Ok(Err(error)) => {
                                    runtime.take();
                                    state.store(false, Ordering::Release);
                                    Some(error)
                                }
                                Err(_) => {
                                    runtime.take();
                                    state.store(false, Ordering::Release);
                                    Some("Codex 适配线程异常；操作可能已执行，请核实。".into())
                                }
                            };
                            bridge.emit(WorkerEvent::RunDiagnostic(
                                crate::chat::run_diagnostics::RunDiagnosticEvent::finished(
                                    error.as_deref(),
                                ),
                            ));
                            bridge.emit(WorkerEvent::Done(error));
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if let Some(error) = runtime
                                .as_mut()
                                .and_then(|rt: &mut Runtime| rt.idle().err())
                            {
                                if let Some(dir) = &last_dir {
                                    crate::diagnostics::record_error(
                                        dir,
                                        "Codex 空闲连接",
                                        &error,
                                        &[],
                                    );
                                }
                                runtime.take();
                                state.store(false, Ordering::Release);
                                if let Some(ctx) = &last_context {
                                    ctx.request_repaint();
                                }
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
                state.store(false, Ordering::Release);
                if let Some(rt) = runtime {
                    rt.close();
                }
            })
            .map_err(|e| format!("无法启动 Codex 服务线程：{e}"))?;
        Ok(Self {
            sender,
            connected,
            #[cfg(test)]
            launches,
        })
    }
    pub(in crate::chat::agent) fn submit(
        &self,
        job: RunJob,
    ) -> Result<(), mpsc::SendError<RunJob>> {
        self.sender.send(job)
    }
    pub(in crate::chat) fn connected(&self) -> bool {
        self.connected.load(Ordering::Acquire)
    }
    #[cfg(test)]
    pub(in crate::chat) fn launches(&self) -> usize {
        self.launches.load(Ordering::Acquire)
    }
}
fn ensure_runtime(
    runtime: &mut Option<Runtime>,
    job: &mut RunJob,
    state: &AtomicBool,
    launches: &AtomicUsize,
) -> Result<(), String> {
    if runtime
        .as_ref()
        .is_some_and(|rt| !rt.matches(&job.settings))
    {
        state.store(false, Ordering::Release);
        if let Some(old) = runtime.take() {
            old.close();
        }
    }
    if runtime.as_mut().is_some_and(|rt| rt.idle().is_err()) {
        runtime.take();
        state.store(false, Ordering::Release);
    }
    if runtime.is_none() {
        *runtime = Some(Runtime::open(&job.settings, &job.dir, &mut job.stop)?);
        launches.fetch_add(1, Ordering::Relaxed);
        state.store(true, Ordering::Release);
        job.bridge.ctx.request_repaint();
    }
    Ok(())
}
fn execute(
    runtime: &mut Option<Runtime>,
    mut job: RunJob,
    state: &AtomicBool,
    launches: &AtomicUsize,
) -> Result<Option<String>, String> {
    ensure_runtime(runtime, &mut job, state, launches)?;
    let prepared = runtime.as_mut().unwrap().prepare(
        &job.settings,
        job.thread.as_deref(),
        job.fork_before.as_deref(),
        &mut job.stop,
    );
    if let Err(e) = prepared {
        // Only preparation is eligible for reconnect: no turn/start has been
        // sent, hence no model call or business tool can have executed.
        if !runtime.as_ref().is_some_and(Runtime::broken) {
            return Err(e);
        }
        runtime.take();
        state.store(false, Ordering::Release);
        ensure_runtime(runtime, &mut job, state, launches)?;
        runtime.as_mut().unwrap().prepare(
            &job.settings,
            job.thread.as_deref(),
            job.fork_before.as_deref(),
            &mut job.stop,
        )?;
    }
    // After entering turn() ANY uncertain error ends the job. Never resend
    // automatically; the next explicit user message resumes the native ID
    // using a fresh process if necessary.
    runtime
        .as_mut()
        .unwrap()
        .turn(job.prompt, &job.bridge, &mut job.stop, job.steer)
}
