//! Shared infrastructure: local data location, instance lock and atomic recovery files.
use serde::Serialize;

/// Debounce interval used by local text editors.
pub(crate) const AUTO_SAVE_DELAY: std::time::Duration = std::time::Duration::from_millis(400);
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
/// Atomic local recovery file for editor drafts that cannot be committed yet.
pub fn save_update_draft<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let parent = path.parent().ok_or("无效的草稿目录")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    serde_json::to_writer_pretty(tmp.as_file_mut(), value).map_err(|e| e.to_string())?;
    tmp.flush().map_err(|e| e.to_string())?;
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}
/// Consume only successfully decoded recovery data; never remove a corrupt file.
pub fn take_update_draft<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let data = fs::read(path).ok()?;
    let draft = serde_json::from_slice(&data).ok()?;
    let _ = fs::remove_file(path);
    Some(draft)
}
/// Hold this handle for the entire GUI lifetime, before loading the database.
pub fn lock_instance(data_file: &Path) -> Result<fs::File, String> {
    let parent = data_file.parent().ok_or("无效的存储目录")?;
    fs::create_dir_all(parent).map_err(|e| format!("无法打开任务目录：{e}"))?;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(parent.join("tasks.lock"))
        .map_err(|e| format!("无法打开任务数据锁：{e}"))?;
    file.try_lock().map_err(|e| {
        format!("Rust Todo 已在运行，或无法锁定任务数据。请关闭其他窗口后重试。\n{e}")
    })?;
    Ok(file)
}
pub fn data_path() -> PathBuf {
    let dir = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_DATA_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
        .unwrap_or_else(std::env::temp_dir);
    dir.join("RustTodo").join("tasks.json")
}
