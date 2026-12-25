//! Strict GitHub release selection, download and installer verification.
use serde::Deserialize;
use sha2::{Digest, Sha256};
#[cfg(windows)]
use std::time::Duration;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::mpsc::Sender,
};

pub(super) const REPO: &str = "robbyzhang16-a11y/rust-todo";
pub(super) const INSTALLER: &str = "RustTodo-Setup-x64.exe";
pub(super) const MAX_FILE: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone)]
pub(super) struct ReleaseAsset {
    pub(super) version: String,
    pub(super) url: String,
    pub(super) size: u64,
    pub(super) sha256: String,
}
#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
    state: String,
}

pub(super) fn parse_version(s: &str) -> Option<[u32; 3]> {
    let s = s.strip_prefix('v').unwrap_or(s);
    let mut v = s.split('.');
    let parse = |x: &str| {
        if x.is_empty()
            || !x.bytes().all(|b| b.is_ascii_digit())
            || (x.len() > 1 && x.starts_with('0'))
        {
            None
        } else {
            x.parse().ok()
        }
    };
    let a = [parse(v.next()?)?, parse(v.next()?)?, parse(v.next()?)?];
    if v.next().is_some() {
        None
    } else {
        Some(a)
    }
}
pub(super) fn select_release(bytes: &[u8], current: &str) -> Result<Option<ReleaseAsset>, String> {
    let release: Release =
        serde_json::from_slice(bytes).map_err(|_| "版本信息格式错误".to_owned())?;
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let newest = parse_version(&release.tag_name).ok_or("发布版本号无效")?;
    let installed = parse_version(current).ok_or("当前版本号无效")?;
    if newest <= installed {
        return Ok(None);
    }
    let version = format!("{}.{}.{}", newest[0], newest[1], newest[2]);
    if release.tag_name != format!("v{version}") {
        return Err("发布标签格式无效".into());
    }
    let expected = format!("https://github.com/{REPO}/releases/download/v{version}/{INSTALLER}");
    let mut candidates = release.assets.into_iter().filter(|a| a.name == INSTALLER);
    let a = candidates.next().ok_or("新版本暂未上传安装包")?;
    if candidates.next().is_some()
        || a.state != "uploaded"
        || a.size == 0
        || a.size > MAX_FILE
        || a.browser_download_url != expected
    {
        return Err("安装包地址、大小或状态不符合预期".into());
    }
    let hash = a
        .digest
        .as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| valid_hash(s))
        .ok_or("安装包缺少 GitHub SHA-256 校验值")?
        .to_ascii_lowercase();
    Ok(Some(ReleaseAsset {
        version,
        url: expected,
        size: a.size,
        sha256: hash,
    }))
}
fn valid_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
pub(super) fn file_sha256(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| format!("无法读取安装包：{e}"))?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    if len == 0 || len > MAX_FILE {
        return Err("安装包大小异常".into());
    }
    let mut sha = Sha256::new();
    let mut buf = [0u8; 65536];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > MAX_FILE {
            return Err("安装包超过大小限制".into());
        }
        sha.update(&buf[..n]);
    }
    Ok(format!("{:x}", sha.finalize()))
}
pub(super) fn verify_file(path: &Path, size: u64, expected: &str) -> Result<(), String> {
    if fs::metadata(path).map_err(|e| e.to_string())?.len() != size {
        return Err("安装包下载不完整".into());
    }
    if !valid_hash(expected) || file_sha256(path)? != expected.to_ascii_lowercase() {
        return Err("安装包 SHA-256 校验失败，已取消更新".into());
    }
    let mut magic = [0u8; 2];
    fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .map_err(|e| e.to_string())?;
    if magic != *b"MZ" {
        return Err("下载文件不是 Windows 安装程序".into());
    }
    Ok(())
}
#[derive(Debug)]
pub struct Ready {
    pub version: String,
    pub(super) path: PathBuf,
    pub(super) size: u64,
    pub(super) sha256: String,
}
pub enum Event {
    Downloading(String),
    Ready(Ready),
    Current,
    Error(String),
}

#[cfg(windows)]
fn curl_download(
    url: &str,
    out: &Path,
    max: u64,
    timeout: &str,
    accept: &str,
) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let system = std::env::var_os("SystemRoot").ok_or("未找到 Windows 系统目录")?;
    let curl = PathBuf::from(system).join("System32").join("curl.exe");
    let status = Command::new(curl)
        .creation_flags(0x08000000)
        .args([
            "-q",
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--max-redirs",
            "5",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "10",
            "--max-time",
            timeout,
            "--max-filesize",
            &max.to_string(),
            "--user-agent",
            concat!("RustTodo/", env!("CARGO_PKG_VERSION")),
            "--header",
            accept,
            "--output",
        ])
        .arg(out)
        .arg("--")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|_| "无法启动系统 HTTPS 下载工具 curl.exe".to_owned())?;
    if !status.success() {
        return Err(format!(
            "GitHub 网络请求失败（curl {}）",
            status.code().unwrap_or(-1)
        ));
    }
    if fs::metadata(out).map_err(|e| e.to_string())?.len() > max {
        return Err("下载文件超过大小限制".into());
    }
    Ok(())
}
#[cfg(windows)]
pub(super) fn download_latest(
    current: &str,
    tx: &Sender<Event>,
    ctx: &eframe::egui::Context,
) -> Result<Option<Ready>, String> {
    let root = crate::storage::data_path().with_file_name("updates");
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    // Remove only old staging directories created by this application.
    if let Ok(entries) = fs::read_dir(&root) {
        for e in entries.flatten() {
            if !e.file_name().to_string_lossy().starts_with("rusttodo-") {
                continue;
            }
            if e.metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > Duration::from_secs(7 * 86400))
            {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }
    let stage = tempfile::Builder::new()
        .prefix("rusttodo-")
        .tempdir_in(root)
        .map_err(|e| e.to_string())?;
    let meta = stage.path().join("release.json");
    curl_download(
        &format!("https://api.github.com/repos/{REPO}/releases/latest"),
        &meta,
        1024 * 1024,
        "30",
        "Accept: application/vnd.github+json",
    )?;
    let Some(release) = select_release(&fs::read(meta).map_err(|e| e.to_string())?, current)?
    else {
        return Ok(None);
    };
    let _ = tx.send(Event::Downloading(release.version.clone()));
    ctx.request_repaint();
    let installer = stage.path().join(INSTALLER);
    curl_download(
        &release.url,
        &installer,
        MAX_FILE,
        "120",
        "Accept: application/octet-stream",
    )?;
    verify_file(&installer, release.size, &release.sha256)?;
    let path = stage.keep().join(INSTALLER);
    Ok(Some(Ready {
        version: release.version,
        path,
        size: release.size,
        sha256: release.sha256,
    }))
}
#[cfg(not(windows))]
pub(super) fn download_latest(
    _: &str,
    _: &Sender<Event>,
    _: &eframe::egui::Context,
) -> Result<Option<Ready>, String> {
    Err("自动更新仅支持 Windows 安装版本".into())
}
