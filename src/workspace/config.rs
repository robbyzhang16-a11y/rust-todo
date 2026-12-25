//! General settings model and atomic local persistence.
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub(super) struct GeneralSettings {
    /// Empty = auto-discover. Explicit values are executable paths, not shell strings.
    pub(super) bash_path: String,
}
impl GeneralSettings {
    pub(super) fn load(path: &Path) -> Result<Self, String> {
        match fs::read(path) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).map_err(|e| format!("通用配置读取失败：{e}"))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("通用配置读取失败：{e}")),
        }
    }
    pub(super) fn save(&self, path: &Path) -> Result<(), String> {
        let parent = path.parent().ok_or("配置路径无效")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(tmp.as_file_mut(), self).map_err(|e| e.to_string())?;
        tmp.flush().map_err(|e| e.to_string())?;
        tmp.as_file().sync_all().map_err(|e| e.to_string())?;
        tmp.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }
}
