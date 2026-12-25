//! Bounded, local diagnostic log. No telemetry, prompts or successful tool payloads.
mod native;
use aho_corasick::{AhoCorasick, MatchKind};
use regex::Regex;
use std::{
    backtrace::Backtrace,
    fs::{self, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    sync::{Mutex, OnceLock, TryLockError},
};
const LOG_FILE: &str = "ai-errors.log";
const MAX_LOG_BYTES: u64 = 512 * 1024;
const MAX_ENTRY_BYTES: usize = 24 * 1024;
static LOG_LOCK: Mutex<()> = Mutex::new(());

fn patterns() -> &'static Vec<(Regex, &'static str)> {
    static PATTERNS: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        [
            // Entire authorization/cookie values, including quoted strings.
            (r#"(?i)(\b(?:proxy-authorization|authorization)\b["']?\s*[:=]\s*)(?:\[已隐藏\]|"[^"\r\n]*"|'[^'\r\n]*'|(?:Bearer\s+|Basic\s+)?[^\s,;"'\r\n}\]]+)"#, "${1}[已隐藏]"),
            (r#"(?i)(\b(?:set-cookie|cookie)\b["']?\s*[:=]\s*)(?:\[已隐藏\]|"[^"\r\n]*"|'[^'\r\n]*'|[^\r\n]+)"#, "${1}[已隐藏]"),
            (r#"(?i)(\b(?:x-api-key|api[_-]?key|access[_-]?token|refresh[_-]?token|password|passwd|client[_-]?secret|secret|token)\b["']?\s*[:=]\s*)(?:\[已隐藏\]|"[^"\r\n]*"|'[^'\r\n]*'|[^\s,;&}"'\]]+)"#, "${1}[已隐藏]"),
            (r"(?i)\b(Bearer|Basic)\s+[^\s,;\x22\x27\r\n}\]]+", "${1} [已隐藏]"),
            (r"\b(?:sk-[A-Za-z0-9_-]{8,}|gh[pousr]_[A-Za-z0-9_]{10,}|github_pat_[A-Za-z0-9_]{10,}|xox[baprs]-[A-Za-z0-9-]{8,})", "[已隐藏]"),
            (r"\beyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+", "[已隐藏]"),
            (r"(?i)(https?://)[^/\s:@]+:[^/\s@]+@", "${1}[已隐藏]@"),
        ]
        .into_iter()
        .filter_map(|(p, r)| Regex::new(p).ok().map(|p| (p, r)))
        .collect()
    })
}
pub(crate) fn redact(detail: &str, secrets: &[&str]) -> String {
    let mut secrets: Vec<_> = secrets.iter().copied().filter(|s| !s.is_empty()).collect();
    secrets.sort_unstable();
    secrets.dedup();
    let mut sanitized = if secrets.is_empty() {
        detail.to_owned()
    } else {
        // Simultaneous replacement avoids recursive expansion with duplicate or
        // overlapping secrets; no unredacted fallback if building the matcher fails.
        match AhoCorasick::builder()
            .match_kind(MatchKind::LeftmostLongest)
            .build(&secrets)
        {
            Ok(matcher) => matcher.replace_all(detail, &vec!["[已隐藏]"; secrets.len()]),
            Err(_) => "[日志无法安全脱敏，已隐藏]".to_owned(),
        }
    };
    for (pattern, replacement) in patterns() {
        sanitized = pattern.replace_all(&sanitized, *replacement).into_owned();
    }
    sanitized
}
fn truncate_utf8(s: &mut String, limit: usize) {
    if s.len() <= limit {
        return;
    }
    let mut end = limit;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s.truncate(end);
    s.push_str("\n[日志条目过长，已截断]");
}
fn read_tail(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    let mut file = fs::File::open(path)?;
    let len = file.metadata()?.len();
    let start = len.saturating_sub(limit);
    file.seek(SeekFrom::Start(start))?;
    let mut b = Vec::new();
    file.take(limit).read_to_end(&mut b)?;
    if start > 0 {
        if let Some(nl) = b.iter().position(|b| *b == b'\n') {
            b.drain(..=nl);
        }
    }
    Ok(b)
}
fn write_entry(dir: &Path, category: &str, detail: &str, secrets: &[&str]) -> std::io::Result<()> {
    let mut detail = redact(detail, secrets);
    truncate_utf8(&mut detail, MAX_ENTRY_BYTES);
    let mut category = redact(category, secrets);
    truncate_utf8(&mut category, 200);
    let entry = format!(
        "\n[{}] Rust Todo {} | {}\n{}\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S %:z"),
        env!("CARGO_PKG_VERSION"),
        category.replace(['\r', '\n'], " "),
        detail
    );
    fs::create_dir_all(dir)?;
    let path = dir.join(LOG_FILE);
    if fs::metadata(&path).map(|m| m.len()).unwrap_or(0) + entry.len() as u64 > MAX_LOG_BYTES {
        let retained = read_tail(&path, MAX_LOG_BYTES / 2).unwrap_or_default();
        // Replace atomically during rotation, leaving the prior file intact on failure.
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(&retained)?;
        temp.write_all(entry.as_bytes())?;
        temp.flush()?;
        temp.as_file().sync_data()?;
        temp.persist(&path).map_err(|e| e.error)?;
    } else {
        let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
        file.write_all(entry.as_bytes())?;
        file.flush()?;
        file.sync_data()?;
    }
    Ok(())
}
/// Diagnostics must never cause a failure in the feature that reports an error.
pub(crate) fn record_error(dir: &Path, category: &str, detail: &str, secrets: &[&str]) {
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _ = write_entry(dir, category, detail, secrets);
}
pub(crate) fn read_log(dir: &Path) -> String {
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut result = match read_tail(&dir.join(LOG_FILE), MAX_LOG_BYTES) {
        Ok(b) => redact(&String::from_utf8_lossy(&b), &[]),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => format!("读取错误日志失败：{e}"),
    };
    result.push_str(&native::summary(dir));
    result
}
/// Panic payloads can contain private tool data, so the process-wide hook records
/// only the caller location and backtrace. The isolated worker may additionally
/// report a redacted diagnostic. Do not lock recursively if logger itself panics.
pub(crate) fn install_panic_hook(dir: std::path::PathBuf) {
    native::install(dir.clone());
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".into());
        let detail = format!(
            "Rust panic at {location}\nThread: {}\n{}",
            std::thread::current().name().unwrap_or("unnamed"),
            Backtrace::force_capture()
        );
        match LOG_LOCK.try_lock() {
            Ok(_guard) => {
                let _ = write_entry(&dir, "程序异常 (panic)", &detail, &[]);
            }
            Err(TryLockError::Poisoned(e)) => {
                let _guard = e.into_inner();
                let _ = write_entry(&dir, "程序异常 (panic)", &detail, &[]);
            }
            Err(TryLockError::WouldBlock) => {}
        }
        if cfg!(debug_assertions) {
            default_hook(info);
        }
    }));
}
/// Contain panics from application-side tool handlers, without retrying a
/// possibly already-completed write. The worker receives an ordinary tool error.
pub(crate) fn guard_tool<T>(
    dir: &Path,
    key: &str,
    operation: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(operation)) {
        Ok(Err(error)) => {
            record_error(dir, "本地 AI 工具", &error, &[key]);
            Err(redact(&error, &[key]))
        }
        Ok(Ok(value)) => Ok(value),
        Err(_) => {
            let message = "本地工具执行异常，已终止该调用。操作可能已部分完成，请核实后再试。";
            record_error(dir, "本地 AI 工具 panic", message, &[key]);
            Err(message.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credentials_are_redacted_in_saved_and_copied_log() {
        assert_eq!(patterns().len(), 7);
        let dir = tempfile::tempdir().unwrap();
        let raw = "HTTP 401: authorization: Bearer very-secret-bearer\n{\"api_key\":\"another key\",\"password\":\"secret password\"}\nkey fancy-raw-secret\nhttps://user:secret@host/path?access_token=private-token&ok=1\nsk-testkey123456789\nCookie: session=private-session; other=extra-cookie";
        record_error(dir.path(), "模型请求", raw, &["fancy-raw-secret"]);
        let disk = fs::read_to_string(dir.path().join(LOG_FILE)).unwrap();
        let copied = read_log(dir.path());
        for secret in [
            "very-secret-bearer",
            "another key",
            "secret password",
            "fancy-raw-secret",
            "user:secret",
            "private-token",
            "sk-testkey123456789",
            "private-session",
            "extra-cookie",
        ] {
            assert!(!disk.contains(secret), "disk leak: {secret}");
            assert!(!copied.contains(secret), "copy leak: {secret}");
        }
        assert!(copied.contains("HTTP 401") && copied.contains("模型请求"));
    }
    #[test]
    fn overlapping_secrets_are_replaced_once_and_redaction_is_bounded() {
        let text = "秘密 abcabc abcdefghi";
        let result = redact(text, &["abc", "abcabc", "abc", "abcdefghi", "已隐藏"]);
        assert_eq!(result, "秘密 [已隐藏] [已隐藏]");
        let raw = "authorization: Bearer access-secret";
        let once = redact(raw, &[]);
        assert_eq!(redact(&once, &[]), once);
    }
    #[test]
    fn repeated_log_entries_are_bounded_and_recent_event_remains() {
        let dir = tempfile::tempdir().unwrap();
        for _ in 0..40 {
            record_error(dir.path(), "test", &"测".repeat(20000), &[]);
        }
        record_error(dir.path(), "latest", "finally", &[]);
        assert!(fs::metadata(dir.path().join(LOG_FILE)).unwrap().len() <= MAX_LOG_BYTES);
        let copied = read_log(dir.path());
        assert!(copied.contains("finally"));
        assert!(copied.contains("[日志条目过长"));
    }
    #[test]
    fn local_tool_panic_returns_error_and_does_not_retry() {
        let dir = tempfile::tempdir().unwrap();
        let mut executions = 0;
        let result: Result<(), String> = guard_tool(dir.path(), "test", || {
            executions += 1;
            panic!("private payload not copied");
        });
        assert!(result.unwrap_err().contains("请核实"));
        assert_eq!(executions, 1);
        assert!(read_log(dir.path()).contains("本地 AI 工具 panic"));
        assert!(!read_log(dir.path()).contains("private payload"));
    }
}
