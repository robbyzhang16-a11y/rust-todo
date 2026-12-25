//! Task database storage and validation on load.
use super::model::Database;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};
impl Database {
    pub fn load(path: &Path) -> Result<Self, String> {
        match fs::read(path) {
            Ok(bytes) => {
                let db: Self =
                    serde_json::from_slice(&bytes).map_err(|e| format!("数据读取失败：{e}"))?;
                if db.schema_version != 1 {
                    return Err("不支持的数据版本，请保留原文件。".into());
                }
                let mut ids = std::collections::HashSet::new();
                if db.next_id == 0
                    || db
                        .tasks
                        .iter()
                        .any(|t| t.id == 0 || t.id >= db.next_id || !ids.insert(t.id))
                {
                    return Err("数据 ID 异常，请保留原文件。".into());
                }
                Ok(db)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("数据读取失败：{e}")),
        }
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let parent = path.parent().ok_or("无效的存储目录")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(tmp.as_file_mut(), self).map_err(|e| e.to_string())?;
        tmp.flush().map_err(|e| e.to_string())?;
        tmp.as_file().sync_all().map_err(|e| e.to_string())?;
        tmp.persist(path).map_err(|e| format!("保存失败：{e}"))?;
        Ok(())
    }
}
