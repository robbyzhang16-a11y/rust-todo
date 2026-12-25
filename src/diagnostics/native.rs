//! Local native diagnostics. Never transmit a dump (even a small dump can hold
//! private stack data). Fail-fast exceptions bypass the filter; the event log
//! snapshot on restart provides the official exception/module/offset instead.
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::SystemTime,
};

const DUMP_DIRECTORY: &str = "crash-dumps";
const DUMP_PREFIX: &str = "rust-todo-";
const EVENTS_FILE: &str = "native-events.log";
const MAX_DUMP_BYTES: u64 = 24 * 1024 * 1024;
const MAX_DUMPS: usize = 4;
const MAX_TOTAL_DUMP_BYTES: u64 = 64 * 1024 * 1024;
const MAX_EVENTS_BYTES: u64 = 16 * 1024;

fn is_owned_dump(name: &str, extension: &str) -> bool {
    name.starts_with(DUMP_PREFIX)
        && name.ends_with(extension)
        && name.len() > DUMP_PREFIX.len() + extension.len()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn dump_files(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            if !is_owned_dump(entry.file_name().to_str()?, ".dmp")
                || !entry.file_type().ok()?.is_file()
            {
                return None;
            }
            let meta = entry.metadata().ok()?;
            Some((entry.path(), meta.len(), meta.modified().ok()?))
        })
        .collect();
    files.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.0.cmp(&a.0)));
    files
}

fn prune(dir: &Path) {
    let mut retained_bytes = 0;
    let mut retained_count = 0;
    for (path, bytes, _) in dump_files(dir) {
        if bytes > MAX_DUMP_BYTES
            || retained_count >= MAX_DUMPS
            || retained_bytes + bytes > MAX_TOTAL_DUMP_BYTES
        {
            let _ = fs::remove_file(path);
        } else {
            retained_bytes += bytes;
            retained_count += 1;
        }
    }
    // A partial dump from a failed write/abrupt termination is not a valid dump.
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry
                .file_name()
                .to_str()
                .is_some_and(|name| is_owned_dump(name, ".part"))
                && entry.file_type().is_ok_and(|t| t.is_file())
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

pub(super) fn summary(dir: &Path) -> String {
    let mut result = String::new();
    if let Ok(file) = fs::File::open(dir.join(EVENTS_FILE)) {
        let mut data = Vec::new();
        if file.take(MAX_EVENTS_BYTES).read_to_end(&mut data).is_ok() && !data.is_empty() {
            result.push_str("\nWindows 原生崩溃事件（最近 14 天）\n");
            result.push_str(&String::from_utf8_lossy(&data));
        }
    }
    let files = dump_files(&dir.join(DUMP_DIRECTORY));
    if !files.is_empty() {
        result.push_str("\n本地崩溃转储：%LOCALAPPDATA%\\RustTodo\\crash-dumps\n");
        for (path, size, _) in files.iter().take(MAX_DUMPS) {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                result.push_str(&format!("  {name} ({size} bytes)\n"));
            }
        }
        result.push_str("转储可能含私密内存数据，未复制或上传；仅在确认后手动分享。\n");
    }
    if !result.is_empty() {
        result.push_str("注：快速失败（如 0xC0000409）可能只能获得 Windows 事件，未必有转储。\n");
    }
    result
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(super) fn install(dir: PathBuf) {
    let dump_dir = dir.join(DUMP_DIRECTORY);
    if fs::create_dir_all(&dump_dir).is_ok() {
        prune(&dump_dir);
        if let Err(error) = windows::install_filter(&dump_dir) {
            super::record_error(&dir, "原生崩溃诊断初始化", &error.to_string(), &[]);
        }
    }
    // The UI doesn't need to wait for event log I/O on startup.
    let _ = std::thread::Builder::new()
        .name("crash-event-log".into())
        .spawn(move || {
            if let Ok(data) = windows::recent_events() {
                let _ = save_events(&dir, &data);
            }
        });
}
#[cfg(not(windows))]
pub(super) fn install(_dir: PathBuf) {}

#[cfg(any(windows, test))]
fn save_events(dir: &Path, data: &str) -> std::io::Result<()> {
    use std::io;
    use std::io::Write;
    fs::create_dir_all(dir)?;
    if data.len() > MAX_EVENTS_BYTES as usize {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "event summary too large",
        ));
    }
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(data.as_bytes())?;
    temp.flush()?;
    temp.persist(dir.join(EVENTS_FILE)).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(any(windows, test))]
fn event_summary(xml: &str) -> Option<String> {
    // Only allow specific scalar fields from our own process. Do not include
    // XML paths, user names, report attachment lists, raw descriptions, etc.
    let data = |name: &str| -> Option<String> {
        let pattern = format!(r#"<Data\s+Name=['"]{name}['"]>([^<]{{1,128}})</Data>"#);
        let re = regex::Regex::new(&pattern).ok()?;
        let value = re.captures(xml)?.get(1)?.as_str();
        value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-:+".contains(&b))
            .then(|| value.to_owned())
    };
    let time = regex::Regex::new(r#"SystemTime=['"]([0-9TtZz:.+\-]{1,64})['"]"#)
        .ok()?
        .captures(xml)?
        .get(1)?
        .as_str();
    if data("AppName").is_some_and(|n| n.eq_ignore_ascii_case("rust-todo.exe")) {
        return Some(format!(
            "{time} | 应用 {} | 模块 {} {} | 异常 0x{} | 偏移 0x{}\n",
            data("AppVersion")?,
            data("ModuleName")?,
            data("ModuleVersion").unwrap_or_else(|| "?".into()),
            data("ExceptionCode")?.trim_start_matches("0x"),
            data("FaultingOffset")?.trim_start_matches("0x"),
        ));
    }
    // Report 1001 for BEX64 adds FAST_FAIL's subcode, whose meaning is
    // different from the exception code itself. Don't guess field mappings
    // for other WER event types.
    if data("P1").is_some_and(|n| n.eq_ignore_ascii_case("rust-todo.exe"))
        && data("EventName").as_deref() == Some("BEX64")
    {
        return Some(format!(
            "{time} | WER BEX64 | 应用 {} | 模块 {} {} | 异常 0x{} | 偏移 0x{} | 附加代码 0x{}\n",
            data("P2")?,
            data("P4")?,
            data("P5").unwrap_or_else(|| "?".into()),
            data("P8")?.trim_start_matches("0x"),
            data("P7")?.trim_start_matches("0x"),
            data("P9")?.trim_start_matches("0x"),
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_events_are_filtered_to_application_and_scalars() {
        let event = r#"<Event><System><TimeCreated SystemTime="2026-12-25T06:40:55.123Z"/></System><EventData><Data Name="AppName">rust-todo.exe</Data><Data Name="AppVersion">1.6.1.0</Data><Data Name="ModuleName">rust-todo.exe</Data><Data Name="ModuleVersion">1.6.1.0</Data><Data Name="ExceptionCode">c0000409</Data><Data Name="FaultingOffset">0000000000ce75b5</Data><Data Name="AppPath">C:\Users\PRIVATE\rust-todo.exe</Data></EventData></Event>"#;
        let result = event_summary(event).unwrap();
        assert!(result.contains("1.6.1.0"));
        assert!(result.contains("0xc0000409"));
        assert!(result.contains("0x0000000000ce75b5"));
        assert!(!result.contains("PRIVATE"));
        assert!(event_summary(&event.replace("rust-todo.exe", "other.exe")).is_none());
        let wer = r#"<Event><System><TimeCreated SystemTime="2026-12-25T06:41:04.123Z"/></System><EventData><Data Name="EventName">BEX64</Data><Data Name="P1">rust-todo.exe</Data><Data Name="P2">1.6.1.0</Data><Data Name="P4">rust-todo.exe</Data><Data Name="P5">1.6.1.0</Data><Data Name="P7">0000000000ce75b5</Data><Data Name="P8">c0000409</Data><Data Name="P9">0000000000000007</Data><Data Name="StorePath">PRIVATE</Data></EventData></Event>"#;
        let text = event_summary(wer).unwrap();
        assert!(text.contains("0xc0000409"));
        assert!(text.contains("0x0000000000000007"));
        assert!(!text.contains("PRIVATE"));
    }
    #[test]
    fn dump_retention_leaves_unrelated_files_and_summary_does_not_copy_memory() {
        let dir = tempfile::tempdir().unwrap();
        let dumps = dir.path().join(DUMP_DIRECTORY);
        fs::create_dir_all(&dumps).unwrap();
        for i in 0..8 {
            fs::write(
                dumps.join(format!("rust-todo-1.6.3-{i}.dmp")),
                b"PRIVATE-MEMORY",
            )
            .unwrap();
        }
        fs::write(dumps.join("rust-todo-partial.part"), b"partial").unwrap();
        fs::write(dumps.join("unrelated.dmp"), b"keep").unwrap();
        prune(&dumps);
        assert_eq!(dump_files(&dumps).len(), MAX_DUMPS);
        assert!(dumps.join("unrelated.dmp").is_file());
        assert!(!dumps.join("rust-todo-partial.part").exists());
        save_events(dir.path(), "0xc0000409\n").unwrap();
        let text = summary(dir.path());
        assert!(text.contains("0xc0000409") && text.contains("crash-dumps"));
        assert!(!text.contains("PRIVATE-MEMORY") && !text.contains("unrelated.dmp"));
    }
    #[test]
    fn copied_error_log_includes_windows_crashes_without_rust_log() {
        let dir = tempfile::tempdir().unwrap();
        save_events(dir.path(), "2026-12-25T06:40:55Z | 应用 1.6.1.0 | 模块 rust-todo.exe | 异常 0xc0000409 | 偏移 0x0000000000ce75b5\n").unwrap();
        assert!(!dir.path().join("ai-errors.log").exists());
        let copied = crate::diagnostics::read_log(dir.path());
        assert!(copied.contains("0xc0000409"));
        assert!(copied.contains("0x0000000000ce75b5"));
        assert!(copied.contains("1.6.1.0"));
        // Cache replacement is idempotent, not repeated log append.
        save_events(dir.path(), "2026-12-25T06:40:55Z | 应用 1.6.1.0 | 模块 rust-todo.exe | 异常 0xc0000409 | 偏移 0x0000000000ce75b5\n").unwrap();
        assert_eq!(crate::diagnostics::read_log(dir.path()), copied);
    }
    #[test]
    fn oversized_dumps_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rust-todo-oversize.dmp");
        fs::File::create(&path)
            .unwrap()
            .set_len(MAX_DUMP_BYTES + 1)
            .unwrap();
        prune(dir.path());
        assert!(!path.exists());
    }
}
