//! Validation, legacy compatibility and atomic JSON storage for notes.
use super::model::NoteDb;
use std::{
    collections::HashSet,
    fs,
    io::{self, Write},
    path::Path,
};

impl NoteDb {
    pub(super) fn load(path: &Path) -> Result<Self, String> {
        let bytes = match fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("笔记读取失败：{e}")),
        };
        let mut db: Self =
            serde_json::from_slice(&bytes).map_err(|e| format!("笔记读取失败：{e}"))?;
        let mut ids = HashSet::new();
        if db.schema_version != 1
            || db.next_id == 0
            || db
                .notes
                .iter()
                .any(|n| n.id == 0 || n.id >= db.next_id || !ids.insert(n.id))
        {
            return Err("笔记文件版本或 ID 异常，请保留原文件。".into());
        }
        let mut seen = HashSet::new();
        db.tabs.retain(|id| ids.contains(id) && seen.insert(*id));
        if db.active.is_some_and(|id| !db.tabs.contains(&id)) {
            db.active = None;
        }
        Ok(db)
    }
    pub(super) fn save(&self, path: &Path) -> Result<(), String> {
        let parent = path.parent().ok_or("无效的笔记目录")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(temp.as_file_mut(), self).map_err(|e| e.to_string())?;
        temp.flush().map_err(|e| e.to_string())?;
        temp.as_file().sync_all().map_err(|e| e.to_string())?;
        temp.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }
}
