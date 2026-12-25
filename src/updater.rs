//! Public release updater. It never reads or transmits the user's task file.
#![cfg_attr(not(windows),allow(dead_code))]
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::{Path, PathBuf}, sync::mpsc::{self, Receiver, Sender}, time::Duration};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "robbyzhang16-a11y/rust-todo";
const INSTALLER: &str = "RustTodo-Setup-x64.exe";
const MAX_FILE: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone)]
struct ReleaseAsset { version: String, url: String, size: u64, sha256: String }
#[derive(Deserialize)]
struct Release { tag_name: String, draft: bool, prerelease: bool, assets: Vec<Asset> }
#[derive(Deserialize)]
struct Asset { name: String, browser_download_url: String, size: u64, digest: Option<String>, state: String }

fn parse_version(s: &str) -> Option<[u32; 3]> {
    let s = s.strip_prefix('v').unwrap_or(s);
    let mut v = s.split('.');
    let parse = |x: &str| if x.is_empty() || !x.bytes().all(|b| b.is_ascii_digit()) || (x.len()>1 && x.starts_with('0')) { None } else { x.parse().ok() };
    let a = [parse(v.next()?)?, parse(v.next()?)?, parse(v.next()?)?];
    if v.next().is_some() { None } else { Some(a) }
}
fn select_release(bytes: &[u8], current: &str) -> Result<Option<ReleaseAsset>, String> {
    let release: Release = serde_json::from_slice(bytes).map_err(|_| "版本信息格式错误".to_owned())?;
    if release.draft || release.prerelease { return Ok(None); }
    let newest = parse_version(&release.tag_name).ok_or("发布版本号无效")?;
    let installed = parse_version(current).ok_or("当前版本号无效")?;
    if newest <= installed { return Ok(None); }
    let version = format!("{}.{}.{}", newest[0], newest[1], newest[2]);
    if release.tag_name != format!("v{version}") { return Err("发布标签格式无效".into()); }
    let expected = format!("https://github.com/{REPO}/releases/download/v{version}/{INSTALLER}");
    let mut candidates = release.assets.into_iter().filter(|a| a.name == INSTALLER);
    let a = candidates.next().ok_or("新版本暂未上传安装包")?;
    if candidates.next().is_some() || a.state != "uploaded" || a.size == 0 || a.size > MAX_FILE || a.browser_download_url != expected {
        return Err("安装包地址、大小或状态不符合预期".into());
    }
    let hash = a.digest.as_deref().and_then(|s| s.strip_prefix("sha256:")).filter(|s| valid_hash(s))
        .ok_or("安装包缺少 GitHub SHA-256 校验值")?.to_ascii_lowercase();
    Ok(Some(ReleaseAsset { version, url: expected, size:a.size, sha256:hash }))
}
fn valid_hash(s: &str) -> bool { s.len()==64 && s.bytes().all(|b| b.is_ascii_hexdigit()) }
fn file_sha256(path: &Path) -> Result<String,String> {
    let mut file=fs::File::open(path).map_err(|e|format!("无法读取安装包：{e}"))?;
    let len=file.metadata().map_err(|e|e.to_string())?.len();
    if len==0 || len>MAX_FILE {return Err("安装包大小异常".into());}
    let mut sha=Sha256::new();let mut buf=[0u8;65536];let mut total=0u64;
    loop { let n=file.read(&mut buf).map_err(|e|e.to_string())?;if n==0{break;} total+=n as u64;if total>MAX_FILE {return Err("安装包超过大小限制".into());}sha.update(&buf[..n]); }
    Ok(format!("{:x}",sha.finalize()))
}
fn verify_file(path:&Path,size:u64,expected:&str)->Result<(),String>{
    if fs::metadata(path).map_err(|e|e.to_string())?.len()!=size {return Err("安装包下载不完整".into());}
    if !valid_hash(expected)||file_sha256(path)?!=expected.to_ascii_lowercase(){return Err("安装包 SHA-256 校验失败，已取消更新".into());}
    let mut magic=[0u8;2];fs::File::open(path).and_then(|mut f|f.read_exact(&mut magic)).map_err(|e|e.to_string())?;
    if magic!=*b"MZ" {return Err("下载文件不是 Windows 安装程序".into());} Ok(())
}
#[derive(Debug)]
pub struct Ready { pub version:String, path:PathBuf, size:u64, sha256:String }
pub enum Event { Downloading(String), Ready(Ready), Current, Error(String) }

pub struct UpdateUi { receiver:Option<Receiver<Event>>, pending:Option<Ready>, pub status:String, pub busy:bool, pub error:bool, pub installing:bool }
impl Default for UpdateUi {
    fn default()->Self{Self{receiver:None,pending:None,status:"检查更新".into(),busy:false,error:false,installing:false}}
}
impl UpdateUi {
    pub fn start(&mut self,ctx:&eframe::egui::Context){
        if self.busy||self.pending.is_some(){return}
        if !is_installed(){self.status="开发环境 · 不自动更新".into();return}
        self.busy=true;self.error=false;self.status="正在检查更新…".into();
        let (tx,rx)=mpsc::channel();self.receiver=Some(rx);let ctx=ctx.clone();
        std::thread::spawn(move||{
            let result=download_latest(VERSION,&tx,&ctx);
            let event=match result{Ok(Some(ready))=>Event::Ready(ready),Ok(None)=>Event::Current,Err(e)=>Event::Error(e)};
            let _=tx.send(event);ctx.request_repaint();
        });
    }
    pub fn init(&mut self,ctx:&eframe::egui::Context){
        if let Some(result)=read_result(){
            self.status=result.message;self.error=!result.ok;
            if !result.ok{return} // Do not repeatedly retry a failed install without the user asking.
        }
        self.start(ctx);
    }
    pub fn receive(&mut self,ctx:&eframe::egui::Context){
        if let Some(rx)=&self.receiver{
            let mut finished=false;
            loop{let event=match rx.try_recv(){Ok(e)=>e,Err(mpsc::TryRecvError::Empty)=>break,Err(mpsc::TryRecvError::Disconnected)=>{if !finished{self.status="更新服务已停止，点击重试".into();self.error=true;finished=true;}break}};match event{
                Event::Downloading(v)=>self.status=format!("正在下载 v{v}…"),
                Event::Ready(r)=>{self.status=format!("v{} 下载完成，正在保存并重启",r.version);self.pending=Some(r);finished=true;}
                Event::Current=>{self.status="已是最新版".into();finished=true;}
                Event::Error(e)=>{self.status=format!("更新失败：{e}");self.error=true;finished=true;}
            }}
            if finished{self.receiver=None;self.busy=false;}
        }
        if self.busy||self.pending.is_some(){ctx.request_repaint_after(Duration::from_millis(250));}
    }
    pub fn has_pending(&self)->bool{self.pending.is_some()}
    /// A verified package already exists. Preparation is synchronous and never
    /// defers on editor focus or active sessions. A real persistence error is
    /// the only reason preparation can fail; report it and leave the app open.
    pub fn install_pending(&mut self,ctx:&eframe::egui::Context,prepared:Result<(),String>)->bool{
        self.install_pending_with(ctx,prepared,launch_helper)
    }
    fn install_pending_with(&mut self,ctx:&eframe::egui::Context,prepared:Result<(),String>,launch:impl FnOnce(&Ready)->Result<(),String>)->bool{
        let Some(r)=self.pending.take() else{return false};
        self.status=format!("正在升级至 v{}…",r.version);self.busy=true;
        match prepared.and_then(|_|launch(&r)){
            Ok(())=>{
                self.installing=true;
                ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Close);
                true
            },
            Err(e)=>{
                self.status=format!("更新失败：{e}");self.busy=false;self.error=true;
                if let Some(stage)=r.path.parent(){let _=fs::remove_dir_all(stage);}
                false
            }
        }
    }
    pub fn can_check(&self)->bool{!self.busy&&self.pending.is_none()}
}

#[derive(serde::Serialize,Deserialize)]
struct UpdateResult { ok:bool,message:String }
fn result_path()->PathBuf {crate::model::data_path().with_file_name("update-result.json")}
fn read_result()->Option<UpdateResult>{
    let path=result_path();let s=fs::read(&path).ok()?;let r=serde_json::from_slice(&s).ok()?;let _=fs::remove_file(path);Some(r)
}
#[cfg(windows)]
fn write_result(r:&UpdateResult){let path=result_path();if let Some(parent)=path.parent(){let _=fs::create_dir_all(parent);}let _=fs::write(path,serde_json::to_vec(r).unwrap_or_default());}

fn is_installed()->bool{
    #[cfg(windows)] {return std::env::current_exe().ok().and_then(|p|p.parent().map(Path::to_path_buf)).is_some_and(|p|p.join("Uninstall.exe").is_file());}
    #[cfg(not(windows))] {false}
}
#[cfg(windows)]
fn curl_download(url:&str,out:&Path,max:u64,timeout:&str,accept:&str)->Result<(),String>{
    use std::os::windows::process::CommandExt;
    use std::process::{Command,Stdio};
    let system=std::env::var_os("SystemRoot").ok_or("未找到 Windows 系统目录")?;
    let curl=PathBuf::from(system).join("System32").join("curl.exe");
    let status=Command::new(curl).creation_flags(0x08000000).args([
        "-q","--fail","--silent","--show-error","--location","--max-redirs","5","--proto","=https","--proto-redir","=https",
        "--connect-timeout","10","--max-time",timeout,"--max-filesize",&max.to_string(),
        "--user-agent",concat!("RustTodo/",env!("CARGO_PKG_VERSION")),"--header",accept,
        "--output"
    ]).arg(out).arg("--").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status()
      .map_err(|_|"无法启动系统 HTTPS 下载工具 curl.exe".to_owned())?;
    if !status.success(){return Err(format!("GitHub 网络请求失败（curl {}）",status.code().unwrap_or(-1)));}
    if fs::metadata(out).map_err(|e|e.to_string())?.len()>max{return Err("下载文件超过大小限制".into());}
    Ok(())
}
#[cfg(windows)]
fn download_latest(current:&str,tx:&Sender<Event>,ctx:&eframe::egui::Context)->Result<Option<Ready>,String>{
    let root=crate::model::data_path().with_file_name("updates");fs::create_dir_all(&root).map_err(|e|e.to_string())?;
    // Remove only old staging directories created by this application.
    if let Ok(entries)=fs::read_dir(&root){for e in entries.flatten(){
        if !e.file_name().to_string_lossy().starts_with("rusttodo-"){continue}
        if e.metadata().ok().and_then(|m|m.modified().ok()).and_then(|t|t.elapsed().ok()).is_some_and(|age|age>Duration::from_secs(7*86400)){let _=fs::remove_dir_all(e.path());}
    }}
    let stage=tempfile::Builder::new().prefix("rusttodo-").tempdir_in(root).map_err(|e|e.to_string())?;
    let meta=stage.path().join("release.json");
    curl_download(&format!("https://api.github.com/repos/{REPO}/releases/latest"),&meta,1024*1024,"30","Accept: application/vnd.github+json")?;
    let Some(release)=select_release(&fs::read(meta).map_err(|e|e.to_string())?,current)? else{return Ok(None)};
    let _=tx.send(Event::Downloading(release.version.clone()));ctx.request_repaint();
    let installer=stage.path().join(INSTALLER);
    curl_download(&release.url,&installer,MAX_FILE,"120","Accept: application/octet-stream")?;
    verify_file(&installer,release.size,&release.sha256)?;
    let path=stage.keep().join(INSTALLER);
    Ok(Some(Ready{version:release.version,path,size:release.size,sha256:release.sha256}))
}
#[cfg(not(windows))]
fn download_latest(_: &str,_:&Sender<Event>,_:&eframe::egui::Context)->Result<Option<Ready>,String>{Err("自动更新仅支持 Windows 安装版本".into())}

#[cfg(windows)]
fn launch_helper(ready:&Ready)->Result<(),String>{
    use std::process::Command;
    use std::os::windows::process::CommandExt;
    let exe=std::env::current_exe().map_err(|e|e.to_string())?;
    let helper=ready.path.parent().ok_or("更新目录异常")?.join("update-helper.exe");
    fs::copy(&exe,&helper).map_err(|e|format!("无法启动更新：{e}"))?;
    Command::new(&helper).creation_flags(0x08000000).arg("--apply-update")
        .arg(std::process::id().to_string()).arg(&exe).arg(&ready.path).arg(&ready.version).arg(ready.size.to_string()).arg(&ready.sha256)
        .spawn().map_err(|e|format!("无法启动更新程序：{e}"))?;
    Ok(())
}
#[cfg(not(windows))]
fn launch_helper(_: &Ready)->Result<(),String>{Err("自动更新仅支持 Windows".into())}

#[cfg(windows)]
fn wait_for_parent(pid:u32)->Result<(),String>{
    use windows_sys::Win32::{Foundation::{CloseHandle,GetLastError},System::Threading::{OpenProcess,WaitForSingleObject}};
    if pid==0 || pid==std::process::id(){return Err("更新进程 ID 无效".into());}
    unsafe{
        let handle=OpenProcess(0x00100000,0,pid); // SYNCHRONIZE only, no permission to modify the old process.
        if handle.is_null(){if GetLastError()==87{return Ok(())}return Err("无法等待应用退出".into());}
        let result=WaitForSingleObject(handle,120_000);CloseHandle(handle);
        if result!=0{return Err("应用未正常退出，已取消更新".into());}Ok(())
    }
}
#[cfg(windows)]
fn apply_update(exe:&Path,installer:&Path,version:&str,size:u64,digest:&str)->Result<(),String>{
    use std::{process::Command,os::windows::process::CommandExt};
    let here=std::env::current_exe().map_err(|e|e.to_string())?;
    if here.file_name().and_then(|s|s.to_str())!=Some("update-helper.exe")
       || installer.parent()!=here.parent() || installer.file_name().and_then(|s|s.to_str())!=Some(INSTALLER)
       || exe.file_name().and_then(|s|s.to_str())!=Some("rust-todo.exe")
       || !exe.parent().is_some_and(|p|p.join("Uninstall.exe").is_file())
       || !parse_version(version).zip(parse_version(VERSION)).is_some_and(|(a,b)|a>=b) {
       return Err("更新参数无效，已取消安装".into())
    }
    verify_file(installer,size,digest)?;
    let parent=exe.parent().ok_or("原安装目录异常")?;
    let backup=here.parent().ok_or("更新目录异常")?.join("previous.exe");
    fs::copy(exe,&backup).map_err(|e|format!("无法备份旧版程序：{e}"))?;
    // NSIS requires /D= as the last raw argument; the path is the known installed application directory.
    let mut install=Command::new(installer);
    install.creation_flags(0x08000000).arg("/S").raw_arg(format!("/D={}",parent.display()));
    let ok=install.status().is_ok_and(|s|s.success())
        && Command::new(exe).creation_flags(0x08000000).arg("--verify-version").arg(version).status().is_ok_and(|s|s.success());
    if !ok{
        fs::copy(&backup,exe).map_err(|e|format!("更新失败且无法恢复旧版：{e}；请手动覆盖安装"))?;
        return Err("新版安装失败，已恢复旧版".into())
    }
    let _=fs::remove_file(backup);let _=fs::remove_file(installer);
    Ok(())
}
/// Internal helper entry point, before the GUI initializes.
pub fn handle_command_line()->bool{
    let a:Vec<_>=std::env::args_os().skip(1).collect();
    if a.first().is_some_and(|s|s=="--verify-version"){
        std::process::exit(if a.len()==2&&a[1]==VERSION{0}else{1});
    }
    #[cfg(windows)] if a.first().is_some_and(|s|s=="--apply-update"){
        use std::{process::Command,os::windows::process::CommandExt};
        if a.len()!=7{std::process::exit(2)}
        let Some(pid)=a[1].to_str().and_then(|s|s.parse().ok()) else{std::process::exit(2)};
        let exe=PathBuf::from(&a[2]);let installer=PathBuf::from(&a[3]);
        let version=a[4].to_string_lossy();let Some(size)=a[5].to_str().and_then(|s|s.parse().ok())else{std::process::exit(2)};
        let hash=a[6].to_string_lossy();
        // Wait before starting the installer or restarting the UI. If the parent is still alive, leave it alone.
        let waited=wait_for_parent(pid);
        let parent_exited=waited.is_ok();
        let result=waited.and_then(|_|apply_update(&exe,&installer,&version,size,&hash));
        let log=match &result{Ok(())=>UpdateResult{ok:true,message:format!("已更新至 v{version}")},Err(e)=>UpdateResult{ok:false,message:e.clone()}};
        write_result(&log);
        // Restart only the identified installed app, not arbitrary executables supplied on the command line.
        if parent_exited && exe.file_name().and_then(|s|s.to_str())==Some("rust-todo.exe") && exe.parent().is_some_and(|p|p.join("Uninstall.exe").is_file()){
            let _=Command::new(&exe).creation_flags(0x08000000).spawn();
        }
        std::process::exit(if result.is_ok(){0}else{1});
    }
    false
}

#[cfg(test)]
mod tests{
    use super::*;
    fn metadata(tag:&str,url:&str,hash:&str,size:u64,pre:bool)->Vec<u8>{
        serde_json::to_vec(&serde_json::json!({"tag_name":tag,"draft":false,"prerelease":pre,
            "assets":[{"name":INSTALLER,"browser_download_url":url,"digest":format!("sha256:{hash}"),"size":size,"state":"uploaded"}]})).unwrap()
    }
    #[test] fn versions_and_strict_release_metadata(){
        let hash="a".repeat(64);let tag="v1.0.10";let url=format!("https://github.com/{REPO}/releases/download/{tag}/{INSTALLER}");
        let good=metadata(tag,&url,&hash,1000,false);let selected=select_release(&good,"1.0.9").unwrap().unwrap();
        assert_eq!(selected.version,"1.0.10");assert_eq!(selected.url,url);assert_eq!(selected.size,1000);assert_eq!(selected.sha256,hash);
        assert!(select_release(&good,"1.0.10").unwrap().is_none());assert!(select_release(&good,"1.1.0").unwrap().is_none());
        assert!(select_release(&metadata(tag,"https://evil.invalid/x.exe",&hash,1000,false),"1.0.9").is_err());
        assert!(select_release(&metadata(tag,&url,"not-a-hash",1000,false),"1.0.9").is_err());
        assert!(select_release(&metadata(tag,&url,&hash,MAX_FILE+1,false),"1.0.9").is_err());
        assert!(select_release(&metadata(tag,&url,&hash,1000,true),"1.0.9").unwrap().is_none());
        assert!(parse_version("1.0.1-beta").is_none());assert!(parse_version("01.0.0").is_none());
    }
    #[test] fn checksum_and_pe_mismatch_are_rejected(){
        let d=tempfile::tempdir().unwrap();let p=d.path().join("file.exe");let bytes=b"MZfixture";
        fs::write(&p,bytes).unwrap();let hash=format!("{:x}",Sha256::digest(bytes));
        assert!(verify_file(&p,bytes.len() as u64,&hash).is_ok());
        assert!(verify_file(&p,bytes.len() as u64+1,&hash).is_err());
        fs::write(&p,b"MZchanged").unwrap();assert!(verify_file(&p,bytes.len() as u64,&hash).is_err());
        fs::write(&p,b"not an exe").unwrap();let digest=file_sha256(&p).unwrap();assert!(verify_file(&p,10,&digest).is_err());
    }
    #[test] fn pending_update_only_blocks_on_persistence_error(){
        let dir=tempfile::tempdir().unwrap();let installer=dir.path().join(INSTALLER);
        fs::write(&installer,b"MZfixture").unwrap();
        let mut ui=UpdateUi::default();
        ui.pending=Some(Ready{version:"99.0.0".into(),path:installer.clone(),size:9,sha256:"a".repeat(64)});
        let ctx=eframe::egui::Context::default();
        ui.receive(&ctx);
        assert!(ui.has_pending());
        assert!(!ui.install_pending(&ctx,Err("草稿保存失败".into())));
        assert!(ui.error && ui.can_check() && !ui.installing);
        assert!(ui.status.contains("草稿保存失败"));
    }
    #[test] fn verified_download_restarts_immediately_after_persistence(){
        let dir=tempfile::tempdir().unwrap();let installer=dir.path().join(INSTALLER);
        let mut ui=UpdateUi::default();let ctx=eframe::egui::Context::default();
        let (tx,rx)=mpsc::channel();ui.receiver=Some(rx);ui.busy=true;
        tx.send(Event::Ready(Ready{version:"99.0.0".into(),path:installer,size:9,sha256:"a".repeat(64)})).unwrap();
        let mut launched=false;
        let out=ctx.run(eframe::egui::RawInput::default(),|ctx|{
            ui.receive(ctx);
            assert!(ui.has_pending());
            assert!(ui.install_pending_with(ctx,Ok(()),|asset|{
                assert_eq!(asset.version,"99.0.0");launched=true;Ok(())
            }));
        });
        assert!(launched&&ui.installing&&!ui.has_pending());
        assert!(out.viewport_output.get(&eframe::egui::ViewportId::ROOT).unwrap().commands.iter().any(|c|matches!(c,eframe::egui::ViewportCommand::Close)));
    }
    #[cfg(windows)]
    #[test] fn live_public_release_download(){
        if std::env::var("TODO_TEST_LIVE_RELEASE").as_deref()!=Ok("1"){return}
        let (tx,_rx)=mpsc::channel();let ctx=eframe::egui::Context::default();
        // No installer is executed; validate an actual public older release end-to-end.
        let ready=download_latest("1.0.0",&tx,&ctx).expect("public HTTPS download").expect("published release");
        verify_file(&ready.path,ready.size,&ready.sha256).unwrap();
        fs::remove_dir_all(ready.path.parent().unwrap()).unwrap();
    }
}
