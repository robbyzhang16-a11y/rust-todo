//! Installer helper, parent-process shutdown, rollback and restart.
#[cfg(windows)]
use super::release::{parse_version, verify_file, INSTALLER};
use super::{Ready, VERSION};
use serde::Deserialize;
use std::fs;
#[cfg(windows)]
use std::path::Path;
use std::path::PathBuf;

#[derive(serde::Serialize, Deserialize)]
pub(super) struct UpdateResult {
    pub(super) ok: bool,
    pub(super) message: String,
}
fn result_path() -> PathBuf {
    crate::storage::data_path().with_file_name("update-result.json")
}
pub(super) fn read_result() -> Option<UpdateResult> {
    let path = result_path();
    let s = fs::read(&path).ok()?;
    let r = serde_json::from_slice(&s).ok()?;
    let _ = fs::remove_file(path);
    Some(r)
}
#[cfg(windows)]
fn write_result(r: &UpdateResult) {
    let path = result_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, serde_json::to_vec(r).unwrap_or_default());
}

pub(super) fn is_installed() -> bool {
    #[cfg(windows)]
    {
        return std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .is_some_and(|p| p.join("Uninstall.exe").is_file());
    }
    #[cfg(not(windows))]
    {
        false
    }
}
#[cfg(windows)]
pub(super) fn launch_helper(ready: &Ready) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let helper = ready
        .path
        .parent()
        .ok_or("更新目录异常")?
        .join("update-helper.exe");
    fs::copy(&exe, &helper).map_err(|e| format!("无法启动更新：{e}"))?;
    Command::new(&helper)
        .creation_flags(0x08000000)
        .arg("--apply-update")
        .arg(std::process::id().to_string())
        .arg(&exe)
        .arg(&ready.path)
        .arg(&ready.version)
        .arg(ready.size.to_string())
        .arg(&ready.sha256)
        .spawn()
        .map_err(|e| format!("无法启动更新程序：{e}"))?;
    Ok(())
}
#[cfg(not(windows))]
pub(super) fn launch_helper(_: &Ready) -> Result<(), String> {
    Err("自动更新仅支持 Windows".into())
}

/// A second invocation of the *same* program takes the helper path, before
/// instance locking or loading application data. With no replace/install
/// step, there is no need to copy the executable or use a shell.
#[cfg(windows)]
pub(super) fn launch_restart() -> Result<(), String> {
    use std::{os::windows::process::CommandExt, process::Command};
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Command::new(exe)
        .creation_flags(0x08000000)
        .arg("--restart-parent")
        .arg(std::process::id().to_string())
        .spawn()
        .map_err(|e| format!("无法启动重启程序：{e}"))?;
    Ok(())
}
#[cfg(not(windows))]
pub(super) fn launch_restart() -> Result<(), String> {
    Err("重启功能仅支持 Windows".into())
}

#[cfg(windows)]
fn wait_for_parent(pid: u32) -> Result<(), String> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, GetLastError},
        System::Threading::{OpenProcess, WaitForSingleObject},
    };
    if pid == 0 || pid == std::process::id() {
        return Err("父进程 ID 无效".into());
    }
    unsafe {
        let handle = OpenProcess(0x00100000, 0, pid); // SYNCHRONIZE only, no permission to modify the old process.
        if handle.is_null() {
            if GetLastError() == 87 {
                return Ok(());
            }
            return Err("无法等待应用退出".into());
        }
        let result = WaitForSingleObject(handle, 120_000);
        CloseHandle(handle);
        if result != 0 {
            return Err("应用未正常退出，已取消操作".into());
        }
        Ok(())
    }
}
#[cfg(windows)]
fn apply_update(
    exe: &Path,
    installer: &Path,
    version: &str,
    size: u64,
    digest: &str,
) -> Result<(), String> {
    use std::{os::windows::process::CommandExt, process::Command};
    let here = std::env::current_exe().map_err(|e| e.to_string())?;
    if here.file_name().and_then(|s| s.to_str()) != Some("update-helper.exe")
        || installer.parent() != here.parent()
        || installer.file_name().and_then(|s| s.to_str()) != Some(INSTALLER)
        || exe.file_name().and_then(|s| s.to_str()) != Some("rust-todo.exe")
        || !exe
            .parent()
            .is_some_and(|p| p.join("Uninstall.exe").is_file())
        || !parse_version(version)
            .zip(parse_version(VERSION))
            .is_some_and(|(a, b)| a >= b)
    {
        return Err("更新参数无效，已取消安装".into());
    }
    verify_file(installer, size, digest)?;
    let parent = exe.parent().ok_or("原安装目录异常")?;
    let backup = here.parent().ok_or("更新目录异常")?.join("previous.exe");
    fs::copy(exe, &backup).map_err(|e| format!("无法备份旧版程序：{e}"))?;
    // NSIS requires /D= as the last raw argument; the path is the known installed application directory.
    let mut install = Command::new(installer);
    install
        .creation_flags(0x08000000)
        .arg("/S")
        .raw_arg(format!("/D={}", parent.display()));
    let ok = install.status().is_ok_and(|s| s.success())
        && Command::new(exe)
            .creation_flags(0x08000000)
            .arg("--verify-version")
            .arg(version)
            .status()
            .is_ok_and(|s| s.success());
    if !ok {
        fs::copy(&backup, exe)
            .map_err(|e| format!("更新失败且无法恢复旧版：{e}；请手动覆盖安装"))?;
        return Err("新版安装失败，已恢复旧版".into());
    }
    let _ = fs::remove_file(backup);
    let _ = fs::remove_file(installer);
    Ok(())
}
/// Internal helper entry point, before the GUI initializes.
pub fn handle_command_line() -> bool {
    let a: Vec<_> = std::env::args_os().skip(1).collect();
    if a.first().is_some_and(|s| s == "--verify-version") {
        std::process::exit(if a.len() == 2 && a[1] == VERSION {
            0
        } else {
            1
        });
    }
    #[cfg(windows)]
    if a.first().is_some_and(|s| s == "--restart-parent") {
        use std::{os::windows::process::CommandExt, process::Command};
        if a.len() != 2 {
            std::process::exit(2);
        }
        let Some(pid) = a[1].to_str().and_then(|s| s.parse().ok()) else {
            std::process::exit(2);
        };
        // Wait for the OS to signal termination, ensuring all editor handles
        // and the singleton lock were released before opening the new GUI.
        // This helper never accepts an executable path from the caller.
        let result = wait_for_parent(pid).and_then(|_| {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            Command::new(exe)
                .creation_flags(0x08000000)
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("无法重新打开 Rust Todo：{e}"))
        });
        if let Err(error) = &result {
            // The GUI might already have closed. Leave the reason in a local
            // status file so it is available the next time the app is opened.
            write_result(&UpdateResult {
                ok: false,
                message: format!("重启失败：{error}"),
            });
        }
        std::process::exit(if result.is_ok() { 0 } else { 1 });
    }
    #[cfg(windows)]
    if a.first().is_some_and(|s| s == "--apply-update") {
        use std::{os::windows::process::CommandExt, process::Command};
        if a.len() != 7 {
            std::process::exit(2)
        }
        let Some(pid) = a[1].to_str().and_then(|s| s.parse().ok()) else {
            std::process::exit(2)
        };
        let exe = PathBuf::from(&a[2]);
        let installer = PathBuf::from(&a[3]);
        let version = a[4].to_string_lossy();
        let Some(size) = a[5].to_str().and_then(|s| s.parse().ok()) else {
            std::process::exit(2)
        };
        let hash = a[6].to_string_lossy();
        // Wait before starting the installer or restarting the UI. If the parent is still alive, leave it alone.
        let waited = wait_for_parent(pid);
        let parent_exited = waited.is_ok();
        let result = waited.and_then(|_| apply_update(&exe, &installer, &version, size, &hash));
        let log = match &result {
            Ok(()) => UpdateResult {
                ok: true,
                message: format!("已更新至 v{version}"),
            },
            Err(e) => UpdateResult {
                ok: false,
                message: e.clone(),
            },
        };
        write_result(&log);
        // Restart only the identified installed app, not arbitrary executables supplied on the command line.
        if parent_exited
            && exe.file_name().and_then(|s| s.to_str()) == Some("rust-todo.exe")
            && exe
                .parent()
                .is_some_and(|p| p.join("Uninstall.exe").is_file())
        {
            let _ = Command::new(&exe).creation_flags(0x08000000).spawn();
        }
        std::process::exit(if result.is_ok() { 0 } else { 1 });
    }
    false
}
