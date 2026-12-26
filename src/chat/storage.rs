//! Atomic file primitives shared by chat history and settings recovery.
use serde::Serialize;
use std::{fs, io::Write, path::Path};
pub(super) fn atomic_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    atomic_json_impl(path, value, true)
}
pub(super) fn atomic_json_compact<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    atomic_json_impl(path, value, false)
}
fn atomic_json_impl<T: Serialize>(path: &Path, value: &T, pretty: bool) -> Result<(), String> {
    let parent = path.parent().ok_or("无效的本地存储目录")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut t = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    if pretty {
        serde_json::to_writer_pretty(t.as_file_mut(), value)
    } else {
        serde_json::to_writer(t.as_file_mut(), value)
    }
    .map_err(|e| e.to_string())?;
    t.flush().map_err(|e| e.to_string())?;
    t.as_file().sync_all().map_err(|e| e.to_string())?;
    t.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}
pub(super) fn remove_if_present(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// Make prior rename(s) durable before publishing a dependent index. Windows
/// does not expose directory fsync through std; individual files still sync.
pub(super) fn sync_directory(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        match fs::File::open(path) {
            Ok(f) => f.sync_all().map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}
