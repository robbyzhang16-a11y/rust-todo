//! User-operated native PTY for Bash. Intentionally independent of the AI agent:
//! it exposes no tool to the model and launches nothing until a user acts.
use super::{action_button, quiet_button, BG, LINE, MUTED, TEXT};
use eframe::egui::{self, Color32, Context, Frame, RichText, Stroke, TextEdit};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use std::{
    env,
    io::{Read, Write},
    path::PathBuf,
    sync::{mpsc, Arc, Mutex, atomic::{AtomicBool,Ordering}},
    thread,
    time::{Duration, Instant},
};

const SCROLLBACK: usize = 1000;
const MAX_INPUT: usize = 64 * 1024;
const FONT_SIZE: f32 = 13.;
const PROMPT_PREFIX: &str = "[bash:";
const PROMPT_COMMAND: &str = "__rusttodo_status=$?; __rusttodo_prompt=$((${__rusttodo_prompt:-0}+1))";
const PS1: &str = "[bash:${__rusttodo_prompt}:${__rusttodo_status}] \\w \\$ ";

/// Return an existing executable, preferring Git for Windows to the legacy WSL
/// bash.exe shim. Never start candidates, nor search the working directory.
pub fn detect_bash() -> Option<String> {
    let mut candidates = Vec::new();
    #[cfg(windows)]
    {
        for key in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(path) = env::var_os(key) {
                candidates.push(PathBuf::from(path).join("Git").join("bin").join("bash.exe"));
            }
        }
        if let Some(path) = env::var_os("LOCALAPPDATA") {
            candidates.push(PathBuf::from(path).join("Programs").join("Git").join("bin").join("bash.exe"));
        }
    }
    #[cfg(not(windows))]
    {
        candidates.push(PathBuf::from("/bin/bash"));
        candidates.push(PathBuf::from("/usr/bin/bash"));
    }
    if let Some(path) = env::var_os("PATH") {
        let dirs: Vec<_> = env::split_paths(&path).filter(|d| d.is_absolute()).collect();
        #[cfg(windows)]
        {
            // PATH commonly contains only Git/cmd, not Git/bin.
            for dir in &dirs {
                if dir.file_name().is_some_and(|s| s.eq_ignore_ascii_case("cmd")) {
                    if let Some(root) = dir.parent() {
                        if dir.join("git.exe").is_file() {
                            candidates.push(root.join("bin").join("bash.exe"));
                        }
                    }
                }
            }
        }
        for dir in dirs {
            candidates.push(dir.join(if cfg!(windows) {"bash.exe"} else {"bash"}));
        }
    }
    candidates.into_iter().find(|p| p.is_file()).map(|p|p.to_string_lossy().into_owned())
}

fn executable(configured: &str) -> Result<PathBuf, String> {
    if configured.trim().is_empty() {
        return detect_bash().map(PathBuf::from)
            .ok_or("未找到 Bash，请在通用设置中指定 bash.exe 的完整路径。".into());
    }
    let p = PathBuf::from(configured.trim().trim_matches('"'));
    if !p.is_absolute() || !p.is_file() {
        return Err("Bash 路径无效，请指定现有可执行文件的完整路径。".into());
    }
    Ok(p)
}

fn shell_builder(exe: &PathBuf) -> CommandBuilder {
    let mut cmd = CommandBuilder::new(exe);
    // Use a known prompt marker and do not mutate any of the user's rc files.
    // The process inherits the user's environment. Git for Windows bundles
    // many commands in usr/bin and mingw64/bin, often absent from Windows PATH.
    cmd.args(["--noprofile", "--norc", "-i"]);
    cmd.env("TERM", "xterm-256color");
    cmd.env("PS1", PS1);
    cmd.env("PROMPT_COMMAND", PROMPT_COMMAND);
    cmd.env_remove("__rusttodo_prompt");
    cmd.env_remove("__rusttodo_status");
    cmd.env_remove("BASH_ENV");
    // Keep terminal command history in this process only; do not duplicate
    // potentially sensitive note commands in ~/.bash_history.
    cmd.env("HISTFILE","/dev/null");
    #[cfg(windows)]
    if let Some(root) = exe.parent().and_then(|p|p.parent()) {
        if root.join("usr").join("bin").join("bash.exe").is_file() {
            let mut dirs = vec![root.join("mingw64").join("bin"),root.join("usr").join("bin"),root.join("bin")];
            dirs.retain(|d|d.is_dir());
            if let Some(path) = env::var_os("PATH") {
                dirs.extend(env::split_paths(&path));
            }
            if let Ok(path) = env::join_paths(dirs) {
                cmd.env("PATH", path);
            }
        }
    }
    if let Some(home) = env::var_os(if cfg!(windows) {"USERPROFILE"} else {"HOME"}) {
        let path = PathBuf::from(home);
        if path.is_dir() {cmd.cwd(path);}
    }
    cmd
}

/// One input line for the interactive shell. ANSI-C quoting prevents embedded
/// newlines, tabs and quotes from becoming separate terminal keystrokes. The
/// decoded original is evaluated by Bash in the current shell (cd/export/etc.
/// persist), not a subprocess. No intermediary files or path interpolation.
fn selected_payload(command: &str) -> Result<Vec<u8>, String> {
    if command.len() > MAX_INPUT {return Err("选中的命令过长（最大 64 KiB）。".into());}
    if command.trim().is_empty(){return Err("没有选中命令。".into());}
    let normalized = command.replace("\r\n", "\n");
    if normalized.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err("选中的文本含有终端控制字符，请检查后重试。".into());
    }
    let mut payload = String::from("eval -- $'");
    for c in normalized.chars() {
        match c {
            '\\' => payload.push_str("\\\\"),
            '\'' => payload.push_str("\\'"),
            '\n' => payload.push_str("\\n"),
            '\t' => payload.push_str("\\t"),
            _ => payload.push(c),
        }
    }
    payload.push_str("'\r");
    Ok(payload.into_bytes())
}

fn manual_payload(command:&str, at_prompt:bool) -> Result<Vec<u8>,String> {
    if command.len()>MAX_INPUT{return Err("命令过长（最大 64 KiB）。".into());}
    if command.contains(['\r','\n']) {
        if at_prompt {return selected_payload(command);}
        return Err("程序正在运行，只能发送单行输入。".into());
    }
    if command.chars().any(|c| c.is_control() && c!='\t'){
        return Err("输入含有终端控制字符。".into());
    }
    let mut bytes=command.as_bytes().to_vec();bytes.push(b'\r');Ok(bytes)
}

fn prompt_number(text: &str) -> Option<u64> {
    let s = text.rsplit_once(PROMPT_PREFIX)?.1;
    let (n, rest) = s.split_once(':')?;
    let (code, _) = rest.split_once(']')?;
    code.parse::<i32>().ok()?;
    n.parse().ok()
}

struct TerminalState {
    parser: vt100::Parser,
    generation: u64,
    prompt: u64,
    size: PtySize,
    status: String,
    closed: bool,
}

impl TerminalState {
    fn new(size: PtySize) -> Self {
        Self {parser: vt100::Parser::new(size.rows,size.cols,SCROLLBACK),generation:1,prompt:0,size,status:"正在启动 Bash…".into(),closed:false}
    }
    fn process(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
        let screen = self.parser.screen().contents();
        if let Some(n)=prompt_number(&screen) {self.prompt=self.prompt.max(n);}
        self.generation=self.generation.wrapping_add(1);
    }
    fn output(&mut self) -> String {
        // Read bounded scrollback from oldest to newest, then viewport. Always
        // restore offset = 0 before processing subsequent bytes.
        self.parser.screen_mut().set_scrollback(SCROLLBACK);
        let mut offset = self.parser.screen().scrollback();
        let rows = usize::from(self.size.rows);
        let mut lines = Vec::with_capacity(offset+rows);
        while offset>0 {
            self.parser.screen_mut().set_scrollback(offset);
            lines.extend(self.parser.screen().rows(0,200).take(offset.min(rows)));
            offset=offset.saturating_sub(rows);
        }
        self.parser.screen_mut().set_scrollback(0);
        lines.extend(self.parser.screen().rows(0,self.size.cols));
        while lines.last().is_some_and(|line|line.is_empty()){lines.pop();}
        lines.join("\n")
    }
    fn finish(&mut self, status:String) {self.status=status;self.closed=true;self.generation=self.generation.wrapping_add(1);}
}

type Shared = Arc<Mutex<TerminalState>>;
enum Control {Resize(PtySize),Close}
struct Session {
    shared: Shared,
    input: mpsc::SyncSender<Vec<u8>>,
    control: mpsc::Sender<Control>,
}

impl Session {
    fn start(exe:PathBuf, size:PtySize, ctx:Context)->Self{
        let shared=Arc::new(Mutex::new(TerminalState::new(size)));
        let (input,input_rx)=mpsc::sync_channel::<Vec<u8>>(8);
        let (control,control_rx)=mpsc::channel();
        let state=shared.clone();let replies=input.clone();
        thread::spawn(move|| {
            let res=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{
                run_pty(exe,size,input_rx,replies,control_rx,state.clone(),ctx.clone())
            }));
            let status=match res{
                Ok(Ok(s))=>s,
                Ok(Err(e))=>format!("Bash 启动或运行失败：{e}"),
                Err(_)=>"Bash 终端初始化失败（Windows 需要支持 ConPTY）。".into(),
            };
            if let Ok(mut s)=state.lock(){s.finish(status);}
            ctx.request_repaint();
        });
        Self{shared,input,control}
    }
    fn alive(&self)->bool{self.shared.lock().map(|s|!s.closed).unwrap_or(false)}
}
impl Drop for Session {fn drop(&mut self){let _=self.control.send(Control::Close);}}

fn run_pty(exe:PathBuf,size:PtySize,input:mpsc::Receiver<Vec<u8>>,replies:mpsc::SyncSender<Vec<u8>>,control:mpsc::Receiver<Control>,state:Shared,ctx:Context)->Result<String,String>{
    let pair=native_pty_system().openpty(size).map_err(|e|e.to_string())?;
    let mut reader=pair.master.try_clone_reader().map_err(|e|e.to_string())?;
    let mut writer=pair.master.take_writer().map_err(|e|e.to_string())?;
    // A blocking write or ConPTY cleanup must never stall the UI thread.
    let reader_state=state.clone();let reader_ctx=ctx.clone();
    let quit=Arc::new(AtomicBool::new(false));
    struct QuitOnDrop(Arc<AtomicBool>);
    impl Drop for QuitOnDrop{fn drop(&mut self){self.0.store(true,Ordering::Relaxed);}}
    let _quit_on_drop=QuitOnDrop(quit.clone());
    let read_thread=thread::spawn(move||{
        let mut buf=[0u8;8192]; let mut sequence=Vec::with_capacity(5);
        loop{
            match reader.read(&mut buf){
                Ok(0)=>break,
                Ok(n)=>{
                    if let Ok(mut s)=reader_state.lock(){
                        s.process(&buf[..n]);
                        // Windows ConPTY with INHERIT_CURSOR can query the
                        // terminal position asynchronously. Also handle
                        // Bash/application DSR queries, including split reads.
                        for &b in &buf[..n]{
                            sequence.push(b);
                            if sequence.ends_with(b"\x1b[6n")||sequence.ends_with(b"\x1b[?6n"){
                                let (r,c)=s.parser.screen().cursor_position();
                                let prefix=if sequence.ends_with(b"\x1b[?6n"){"?"}else{""};
                                let reply=format!("\x1b[{prefix}{};{}R",r+1,c+1);
                                let _=replies.try_send(reply.into_bytes());
                            }
                            if sequence.len()>5{sequence.remove(0);}
                        }
                    }
                    reader_ctx.request_repaint();
                }
                Err(e) if e.kind()==std::io::ErrorKind::Interrupted=>continue,
                Err(_)=>break,
            }
        }
    });
    let writer_state=state.clone();let writer_ctx=ctx.clone();let writer_quit=quit.clone();
    thread::spawn(move||{
        while !writer_quit.load(Ordering::Relaxed){
            let bytes=match input.recv_timeout(Duration::from_millis(50)){
                Ok(bytes)=>bytes,
                Err(mpsc::RecvTimeoutError::Timeout)=>continue,
                Err(mpsc::RecvTimeoutError::Disconnected)=>break
            };
            if let Err(e)=writer.write_all(&bytes).and_then(|_|writer.flush()){
                if let Ok(mut s)=writer_state.lock(){if !s.closed{s.status=format!("Bash 写入失败：{e}");s.generation=s.generation.wrapping_add(1);}}
                writer_ctx.request_repaint();break;
            }
        }
    });
    // Start draining both pipe directions before creating the shell; older
    // ConPTY implementations can block on a cursor-position query.
    let mut child=match pair.slave.spawn_command(shell_builder(&exe)){
        Ok(child)=>child,
        Err(e)=>{quit.store(true,Ordering::Relaxed);return Err(e.to_string());}
    };
    drop(pair.slave);
    if let Ok(mut s)=state.lock(){s.status="Bash 已连接".into();}
    ctx.request_repaint();
    let status=loop{
        if let Some(code)=child.try_wait().map_err(|e|e.to_string())?{
            break format!("Bash 已退出 · {code}");
        }
        match control.recv_timeout(Duration::from_millis(50)){
            Ok(Control::Resize(next))=>{
                // Update the parser before applying the PTY size so output from
                // the shell's resize handler is interpreted at the new size.
                if let Ok(mut s)=state.lock(){
                    s.parser.screen_mut().set_size(next.rows,next.cols);s.size=next;s.generation=s.generation.wrapping_add(1);
                }
                if let Err(e)=pair.master.resize(next){if let Ok(mut s)=state.lock(){s.status=format!("终端尺寸调整失败：{e}");}}
                ctx.request_repaint();
            }
            Ok(Control::Close)|Err(mpsc::RecvTimeoutError::Disconnected)=>{
                let _=child.kill();
                let until=Instant::now()+Duration::from_secs(1);
                while Instant::now()<until{
                    if !matches!(child.try_wait(),Ok(None)){break;}
                    thread::sleep(Duration::from_millis(20));
                }
                break "Bash 已断开".into();
            }
            Err(mpsc::RecvTimeoutError::Timeout)=>{}
        }
    };
    // The reader stays live while the pseudoconsole is being closed (important
    // on older Windows builds, where closing can wait for output to drain).
    quit.store(true,Ordering::Relaxed);
    drop(pair.master);
    // Do not join indefinitely if a deliberately backgrounded process holds
    // the Unix slave open. The reader owns no GUI state outside this session.
    if read_thread.is_finished(){let _=read_thread.join();}
    Ok(status)
}

pub struct TerminalPanel {
    session:Option<Session>,
    size:PtySize,
    output:String,
    generation:u64,
    sent_prompt:u64,
    pending:Option<Vec<u8>>,
    started:Option<Instant>,
    input:String,
    history:Vec<String>,
    history_pos:Option<usize>,
    notice:String,
    focus_input:bool,
    input_ime:bool,
}
impl Default for TerminalPanel{
    fn default()->Self{
        Self{session:None,size:PtySize::default(),output:String::new(),generation:0,sent_prompt:0,pending:None,started:None,input:String::new(),history:vec![],history_pos:None,notice:String::new(),focus_input:false,input_ime:false}
    }
}

impl TerminalPanel{
    pub fn is_connected(&self)->bool{self.session.as_ref().is_some_and(Session::alive)}
    fn connect(&mut self,bash_path:&str,ctx:&Context)->bool{
        if self.is_connected(){return true;}
        match executable(bash_path){
            Ok(exe)=>{
                self.session=Some(Session::start(exe,self.size,ctx.clone()));
                self.generation=0;self.sent_prompt=0;self.output.clear();
                self.started=Some(Instant::now());self.notice.clear();self.focus_input=true;
                true
            }
            Err(e)=>{self.notice=e;false}
        }
    }
    pub fn stop_for_update(&mut self){
        self.refresh();
        self.pending=None;
        if let Some(session)=self.session.take(){
            // Interrupt the shell immediately, not when its current command
            // finishes. Give the worker a bounded moment to terminate it.
            let _=session.control.send(Control::Close);
            let until=Instant::now()+Duration::from_millis(200);
            while session.alive()&&Instant::now()<until{thread::sleep(Duration::from_millis(10));}
        }
        self.started=None;
        self.notice="Bash 因应用升级已中断。".into();
    }
    fn disconnect(&mut self){
        self.refresh();
        self.pending=None;self.session=None;self.started=None;self.notice="Bash 已断开。".into();
    }
    fn prompt(&self)->u64{
        self.session.as_ref().and_then(|s|s.shared.lock().ok().map(|st|st.prompt)).unwrap_or(0)
    }
    fn ready(&self)->bool{self.is_connected()&&self.prompt()>self.sent_prompt}
    fn send_bytes(&mut self,bytes:Vec<u8>, consumes_prompt:bool)->bool{
        let Some(session)=&self.session else{return false};
        let prompt=self.prompt();
        match session.input.try_send(bytes){
            Ok(())=>{
                if consumes_prompt {self.sent_prompt=self.sent_prompt.max(prompt);}
                self.notice.clear();true
            }
            Err(mpsc::TrySendError::Full(_))=>{self.notice="终端输入队列已满，请稍后重试。".into();false}
            Err(mpsc::TrySendError::Disconnected(_))=>{self.notice="Bash 连接已关闭。".into();false}
        }
    }
    /// Called only after the user's explicit note context-menu selection.
    pub fn execute(&mut self,command:&str,bash_path:&str,ctx:&Context){
        let payload=match selected_payload(command){Ok(p)=>p,Err(e)=>{self.notice=e;return}};
        let connected=self.is_connected();
        if connected&&!self.ready(){
            if self.started.is_some()&&self.prompt()==0&&self.pending.is_none(){
                self.pending=Some(payload);self.notice="等待 Bash 启动后执行所选命令…".into();
            }else{
                self.notice="Bash 正在执行命令，请等待完成或先中断，再执行选中的命令。".into();
            }
            return;
        }
        if !self.input.is_empty(){
            self.notice="输入框中还有未发送的命令，请清空或发送后重试。".into();
            return;
        }
        if !self.connect(bash_path,ctx){return;}
        if self.ready(){let _=self.send_bytes(payload,true);}
        else{self.pending=Some(payload);self.notice="等待 Bash 启动后执行所选命令…".into();}
        self.focus_input=true;
        ctx.request_repaint();
    }
    fn interrupt(&mut self){
        if self.pending.take().is_some(){self.notice="已取消等待执行的命令。".into();}
        if self.is_connected(){let _=self.send_bytes(vec![3],true);}
        self.focus_input=true;
    }
    fn refresh(&mut self){
        if let Some(session)=&self.session {
            if let Ok(mut s)=session.shared.lock() {
                if self.generation!=s.generation{
                    self.output=s.output();self.generation=s.generation;
                    if s.closed{
                        self.pending=None;self.started=None;
                        self.notice=s.status.clone();
                    }else if s.status.contains("失败"){
                        self.notice=s.status.clone();
                    }
                }
            }
        }
    }
    fn tick(&mut self,ctx:&Context){
        self.refresh();
        if self.ready(){
            self.started=None;
            if let Some(payload)=self.pending.take(){self.send_bytes(payload,true);}
        }else if self.started.is_some_and(|t|t.elapsed()>Duration::from_secs(20)){
            self.pending=None;self.started=None;
            self.notice="Bash 未返回预期提示符，已取消自动提交。请检查路径或通过输入框操作。".into();
        }
        if self.is_connected(){ctx.request_repaint_after(Duration::from_millis(100));}
    }
    fn resize(&mut self,w:f32,h:f32,ui:&egui::Ui){
        let font=egui::FontId::monospace(FONT_SIZE);
        let cell=ui.fonts(|f|f.glyph_width(&font,'M')).max(6.);
        let row=ui.fonts(|f|f.row_height(&font)).max(14.);
        let next=PtySize{cols:((w-20.)/cell).floor().clamp(16.,200.) as u16,rows:((h-12.)/row).floor().clamp(4.,100.) as u16,pixel_width:w.max(0.).min(u16::MAX as f32) as u16,pixel_height:h.max(0.).min(u16::MAX as f32) as u16};
        if next.cols!=self.size.cols||next.rows!=self.size.rows{
            self.size=next;if let Some(s)=&self.session{let _=s.control.send(Control::Resize(next));}
        }
    }
    fn submit_manual(&mut self,bash_path:&str,ctx:&Context){
        if !self.is_connected(){
            if !self.connect(bash_path,ctx){return;}
            if self.input.trim().is_empty(){return;}
            let cmd=self.input.clone();
            match selected_payload(&cmd){
                Ok(payload)=>{self.pending=Some(payload);self.remember(cmd);self.input.clear();}
                Err(e)=>{self.notice=e;}
            }
            return;
        }
        if self.pending.is_some(){self.notice="等待 Bash 启动，请稍候。".into();return;}
        let at_prompt=self.ready();
        match manual_payload(&self.input,at_prompt){
            Ok(bytes)=>{if self.send_bytes(bytes,true){
                let cmd=std::mem::take(&mut self.input);
                // Do not record input fed to interactive programs (e.g. a
                // password prompt) as local command history.
                if at_prompt{self.remember(cmd);}
            }}
            Err(e)=>self.notice=e,
        }
        self.history_pos=None;self.focus_input=true;
    }
    fn remember(&mut self,cmd:String){
        if cmd.is_empty()||self.history.last()==Some(&cmd){return}
        if self.history.len()>=100{self.history.remove(0);}
        self.history.push(cmd);self.history_pos=None;
    }
    pub fn show(&mut self,ui:&mut egui::Ui,ctx:&Context,bash_path:&str){
        self.tick(ctx);
        let mut connect=false;let mut disconnect=false;let mut interrupt=false;
        ui.horizontal_wrapped(|ui|{
            ui.label(RichText::new(if self.is_connected(){"已连接"}else{"未连接"}).size(12.).color(if self.is_connected(){Color32::from_rgb(52,128,85)}else{MUTED}));
            if self.is_connected(){
                interrupt=ui.add(quiet_button("中断 Ctrl+C")).clicked();
                disconnect=ui.add(quiet_button("断开")).clicked();
            }else{connect=ui.add(action_button("连接 Bash")).clicked();}
            if ui.add_enabled(!self.output.is_empty(),quiet_button("复制输出")).clicked(){ctx.copy_text(self.output.clone());}
        });
        if connect{self.connect(bash_path,ctx);}
        if interrupt{self.interrupt();}
        if disconnect{self.disconnect();}
        if !self.notice.is_empty(){ui.label(RichText::new(&self.notice).size(12.).color(MUTED));}
        ui.add_space(5.);
        let output_h=(ui.available_height()-106.).max(60.);
        let w=ui.available_width();
        self.resize(w,output_h,ui);
        Frame::new().fill(Color32::from_rgb(28,32,38)).corner_radius(5).inner_margin(8).show(ui,|ui|{
            ui.set_min_width((w-16.).max(10.));
            ui.set_max_width((w-16.).max(10.));
            egui::ScrollArea::both().id_salt("bash-screen").max_height((output_h-16.).max(44.)).min_scrolled_height((output_h-16.).max(44.)).auto_shrink([false,false]).stick_to_bottom(true).show(ui,|ui|{
                let text=if self.output.is_empty(){if self.is_connected(){"正在连接 Bash…"}else{"连接 Bash 后可输入命令。\n也可在笔记中选中文字，右键「在 Bash 中执行」。"}}else{&self.output};
                ui.add(egui::Label::new(RichText::new(text).monospace().size(FONT_SIZE).color(Color32::from_rgb(232,234,237))).wrap_mode(egui::TextWrapMode::Extend).selectable(true));
            });
        });
        ui.add_space(6.);
        let id=ui.make_persistent_id("bash-command");
        let focused=ui.memory(|m|m.has_focus(id));
        let mut send=false;
        let mut ime=self.input_ime;
        let mut ime_event=false;
        let enter=ui.input(|i|{
            for ev in &i.events{
                if focused{if let egui::Event::Ime(event)=ev{
                    ime_event=true;
                    match event{
                        egui::ImeEvent::Enabled=>ime=true,
                        egui::ImeEvent::Preedit(s)=>ime=!s.is_empty(),
                        egui::ImeEvent::Commit(_)|egui::ImeEvent::Disabled=>ime=false
                    }
                }}
            }
            i.events.iter().any(|ev|matches!(ev,egui::Event::Key{key:egui::Key::Enter,pressed:true,repeat:false,modifiers,..} if !modifiers.shift&&!modifiers.alt))
        });
        self.input_ime=focused&&ime;
        if focused{
            if ui.input_mut(|i|i.consume_key(egui::Modifiers::CTRL,egui::Key::C)){self.interrupt();}
            if self.is_connected()&&self.input.is_empty()&&ui.input_mut(|i|i.consume_key(egui::Modifiers::CTRL,egui::Key::D)){self.send_bytes(vec![4],true);}
            if self.ready()&&ui.input_mut(|i|i.consume_key(egui::Modifiers::NONE,egui::Key::ArrowUp)){
                if !self.history.is_empty(){let n=self.history_pos.unwrap_or(self.history.len()).saturating_sub(1);self.history_pos=Some(n);self.input=self.history[n].clone();}
            }
            if self.ready()&&ui.input_mut(|i|i.consume_key(egui::Modifiers::NONE,egui::Key::ArrowDown)){
                if let Some(n)=self.history_pos{if n+1<self.history.len(){self.history_pos=Some(n+1);self.input=self.history[n+1].clone();}else{self.history_pos=None;self.input.clear();}}
            }
        }
        Frame::new().fill(BG).stroke(Stroke::new(1_f32,LINE)).inner_margin(egui::Margin::symmetric(8,4)).corner_radius(5).show(ui,|ui|{
            ui.horizontal(|ui|{
                let edit=ui.add(TextEdit::multiline(&mut self.input).id(id).return_key(egui::KeyboardShortcut::new(egui::Modifiers::SHIFT,egui::Key::Enter)).desired_rows(2).font(egui::FontId::monospace(FONT_SIZE)).desired_width((ui.available_width()-78.).max(32.)).frame(false).text_color(TEXT).hint_text("输入命令或程序输入…"));
                if self.focus_input{edit.request_focus();self.focus_input=false;}
                send=edit.has_focus()&&enter&&!ime&&!ime_event;
                send|=ui.add(action_button("执行")).clicked();
            });
        });
        if send{self.submit_manual(bash_path,ctx);}
        ui.label(RichText::new("Enter 执行 · Shift+Enter 换行 · Ctrl+C 中断 · ↑↓ 历史").size(11.).color(MUTED));
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn selection_preserves_multiline_quotes_and_continuation(){
        let command="printf '%s\\n' 'hello' \\\r\n 'world'\r\nprintf '%s' \"中文\"";
        let payload=selected_payload(command).unwrap();
        let text=String::from_utf8(payload).unwrap();
        assert!(text.starts_with("eval -- $'"));
        assert!(text.contains("\\\\\\n"));
        assert!(text.contains("中文"));
        assert!(text.ends_with("'\r"));
        assert!(!text[..text.len()-1].contains(['\r','\n']));
        assert!(selected_payload("bad\u{1b}").is_err());
    }
    #[test]
    fn prompt_marker_and_terminal_output(){
        let mut s=TerminalState::new(PtySize{rows:4,cols:40,pixel_width:0,pixel_height:0});
        s.process(b"first\r\nsecond\r\nthird\r\nfourth\r\nfifth\r\nsixth\r\nseventh\r\neighth\r\nninth\r\ntenth\r\n");
        s.process(b"\x1b[31m[bash:2:0] ~ $ \x1b[0m");
        assert_eq!(s.prompt,2);
        let output=s.output();assert!(output.contains("first")&&output.contains("fifth")&&output.contains("tenth"));
        assert!(!output.contains('\u{1b}'));
        assert_eq!(prompt_number("[bash:xyz:0] $"),None);
    }
    fn check_interrupt(panel:&mut TerminalPanel,bash:&str,ctx:&Context){
        let prompt=panel.prompt();
        panel.input="sleep 30".into();panel.submit_manual(bash,ctx);
        let wait=Instant::now()+Duration::from_secs(2);
        while Instant::now()<wait{
            panel.tick(ctx);
            if panel.output.contains("sleep 30"){break;}
            thread::sleep(Duration::from_millis(25));
        }
        thread::sleep(Duration::from_millis(150));
        assert_eq!(panel.prompt(),prompt,"sleep must be running before interrupt");
        panel.interrupt();
        let end=Instant::now()+Duration::from_secs(8);
        while Instant::now()<end{
            panel.tick(ctx);
            if panel.ready()&&panel.prompt()>prompt{break;}
            thread::sleep(Duration::from_millis(20));
        }
        assert!(panel.ready()&&panel.prompt()>prompt,"Ctrl+C did not interrupt foreground command: {}",panel.output);
    }
    fn check_update_stop(panel:&mut TerminalPanel,bash:&str,ctx:&Context){
        let prompt=panel.prompt();
        panel.input="sleep 30".into();panel.submit_manual(bash,ctx);
        thread::sleep(Duration::from_millis(150));panel.tick(ctx);
        assert_eq!(panel.prompt(),prompt,"command must still be running");
        let now=Instant::now();panel.stop_for_update();
        assert!(now.elapsed()<Duration::from_secs(2),"update must not wait for command completion");
        assert!(!panel.is_connected());assert!(panel.notice.contains("升级"));
    }
    #[cfg(windows)]
    #[test]
    fn windows_conpty_git_bash_smoke(){
        let Some(bash)=detect_bash() else{
            assert!(std::env::var_os("GITHUB_ACTIONS").is_none(),"Git Bash should be installed on Windows CI");
            return;
        };
        let ctx=Context::default();let mut panel=TerminalPanel::default();
        panel.execute("cd /\nprintf '%s\\n' 'RUSTTODO_PTY_OK'\npwd",&bash,&ctx);
        let end=Instant::now()+Duration::from_secs(20);
        while Instant::now()<end{
            panel.tick(&ctx);
            if panel.ready()&&panel.sent_prompt>0&&panel.output.contains("RUSTTODO_PTY_OK"){break;}
            thread::sleep(Duration::from_millis(25));
        }
        assert!(panel.ready()&&panel.sent_prompt>0,"{}\n{}",panel.notice,panel.output);
        assert!(panel.output.lines().any(|line|line.trim()=="RUSTTODO_PTY_OK"),"{}",panel.output);
        let before=panel.prompt();
        panel.input="pwd".into();panel.submit_manual(&bash,&ctx);
        let end=Instant::now()+Duration::from_secs(5);
        while Instant::now()<end&&panel.prompt()<=before{panel.tick(&ctx);thread::sleep(Duration::from_millis(20));}
        panel.tick(&ctx);
        assert!(panel.prompt()>before,"{}",panel.output);
        assert!(panel.output.lines().filter(|line|line.trim()=="/").count()>=2,"{}",panel.output);
        check_interrupt(&mut panel,&bash,&ctx);
        check_update_stop(&mut panel,&bash,&ctx);
        assert!(!panel.is_connected());
    }

    #[cfg(unix)]
    #[test]
    fn real_bash_pty_executes_note_and_preserves_working_directory(){
        let dir=tempfile::tempdir().unwrap();
        let ctx=Context::default();
        let mut panel=TerminalPanel::default();
        let cmd=format!("cd '{}'\nprintf '%s\\n' '中文 test'\npwd",dir.path().display());
        panel.execute(&cmd,"/bin/bash",&ctx);
        let end=Instant::now()+Duration::from_secs(10);
        while Instant::now()<end{
            panel.tick(&ctx);
            if panel.ready()&&panel.sent_prompt>0&&panel.output.contains("中文 test"){break;}
            thread::sleep(Duration::from_millis(25));
        }
        assert!(panel.ready()&&panel.sent_prompt>0,"{}",panel.output);
        assert!(panel.output.contains("中文 test"));
        assert!(panel.output.contains(&dir.path().display().to_string()));
        let before=panel.prompt();
        panel.input="pwd".into();panel.submit_manual("/bin/bash",&ctx);
        let until=Instant::now()+Duration::from_secs(5);
        while Instant::now()<until&&panel.prompt()<=before{panel.tick(&ctx);thread::sleep(Duration::from_millis(20));}
        assert!(panel.prompt()>before);
        panel.tick(&ctx);
        // The directory appears in actual pwd output twice (in addition to the command echo).
        assert!(panel.output.matches(&dir.path().display().to_string()).count()>=2);
        check_interrupt(&mut panel,"/bin/bash",&ctx);
        check_update_stop(&mut panel,"/bin/bash",&ctx);
        assert!(!panel.is_connected());
    }
}
