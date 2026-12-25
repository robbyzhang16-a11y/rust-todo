//! Bash executable resolution and safe terminal command encoding.
use portable_pty::CommandBuilder;
use std::{env, path::PathBuf};

const MAX_INPUT: usize = 64 * 1024;
const PROMPT_PREFIX: &str = "[bash:";
const PROMPT_COMMAND: &str =
    "__rusttodo_status=$?; __rusttodo_prompt=$((${__rusttodo_prompt:-0}+1))";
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
            candidates.push(
                PathBuf::from(path)
                    .join("Programs")
                    .join("Git")
                    .join("bin")
                    .join("bash.exe"),
            );
        }
    }
    #[cfg(not(windows))]
    {
        candidates.push(PathBuf::from("/bin/bash"));
        candidates.push(PathBuf::from("/usr/bin/bash"));
    }
    if let Some(path) = env::var_os("PATH") {
        let dirs: Vec<_> = env::split_paths(&path)
            .filter(|d| d.is_absolute())
            .collect();
        #[cfg(windows)]
        {
            // PATH commonly contains only Git/cmd, not Git/bin.
            for dir in &dirs {
                if dir
                    .file_name()
                    .is_some_and(|s| s.eq_ignore_ascii_case("cmd"))
                {
                    if let Some(root) = dir.parent() {
                        if dir.join("git.exe").is_file() {
                            candidates.push(root.join("bin").join("bash.exe"));
                        }
                    }
                }
            }
        }
        for dir in dirs {
            candidates.push(dir.join(if cfg!(windows) { "bash.exe" } else { "bash" }));
        }
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

pub(super) fn executable(configured: &str) -> Result<PathBuf, String> {
    if configured.trim().is_empty() {
        return detect_bash()
            .map(PathBuf::from)
            .ok_or("未找到 Bash，请在通用设置中指定 bash.exe 的完整路径。".into());
    }
    let p = PathBuf::from(configured.trim().trim_matches('"'));
    if !p.is_absolute() || !p.is_file() {
        return Err("Bash 路径无效，请指定现有可执行文件的完整路径。".into());
    }
    Ok(p)
}

pub(super) fn shell_builder(exe: &PathBuf) -> CommandBuilder {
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
    cmd.env("HISTFILE", "/dev/null");
    #[cfg(windows)]
    if let Some(root) = exe.parent().and_then(|p| p.parent()) {
        if root.join("usr").join("bin").join("bash.exe").is_file() {
            let mut dirs = vec![
                root.join("mingw64").join("bin"),
                root.join("usr").join("bin"),
                root.join("bin"),
            ];
            dirs.retain(|d| d.is_dir());
            if let Some(path) = env::var_os("PATH") {
                dirs.extend(env::split_paths(&path));
            }
            if let Ok(path) = env::join_paths(dirs) {
                cmd.env("PATH", path);
            }
        }
    }
    if let Some(home) = env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
        let path = PathBuf::from(home);
        if path.is_dir() {
            cmd.cwd(path);
        }
    }
    cmd
}

/// One input line for the interactive shell. ANSI-C quoting prevents embedded
/// newlines, tabs and quotes from becoming separate terminal keystrokes. The
/// decoded original is evaluated by Bash in the current shell (cd/export/etc.
/// persist), not a subprocess. No intermediary files or path interpolation.
pub(super) fn selected_payload(command: &str) -> Result<Vec<u8>, String> {
    if command.len() > MAX_INPUT {
        return Err("选中的命令过长（最大 64 KiB）。".into());
    }
    if command.trim().is_empty() {
        return Err("没有选中命令。".into());
    }
    let normalized = command.replace("\r\n", "\n");
    if normalized
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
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

pub(super) fn manual_payload(command: &str, at_prompt: bool) -> Result<Vec<u8>, String> {
    if command.len() > MAX_INPUT {
        return Err("命令过长（最大 64 KiB）。".into());
    }
    if command.contains(['\r', '\n']) {
        if at_prompt {
            return selected_payload(command);
        }
        return Err("程序正在运行，只能发送单行输入。".into());
    }
    if command.chars().any(|c| c.is_control() && c != '\t') {
        return Err("输入含有终端控制字符。".into());
    }
    let mut bytes = command.as_bytes().to_vec();
    bytes.push(b'\r');
    Ok(bytes)
}

pub(super) fn prompt_number(text: &str) -> Option<u64> {
    let s = text.rsplit_once(PROMPT_PREFIX)?.1;
    let (n, rest) = s.split_once(':')?;
    let (code, _) = rest.split_once(']')?;
    code.parse::<i32>().ok()?;
    n.parse().ok()
}
