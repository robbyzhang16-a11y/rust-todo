//! Atomic on-disk project storage and restart recovery sidecar.
use super::{
    model::{ProjectDb, GLOBAL},
    Dialog, PropertyDraft,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const MAX_FILE: usize = 64 * 1024 * 1024;

impl ProjectDb {
    pub(super) fn load(path: &Path) -> Result<Self, String> {
        let mut file = match fs::File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.to_string()),
        };
        let mut bytes = Vec::new();
        Read::by_ref(&mut file)
            .take((MAX_FILE + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > MAX_FILE {
            return Err("项目配置文件超过 64 MB。".into());
        }
        let mut db: Self = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        db.validate()?;
        if db.selected != GLOBAL && !db.projects.iter().any(|n| n.id == db.selected) {
            db.selected = GLOBAL;
        }
        let ids: HashSet<_> = db.projects.iter().map(|n| n.id).collect();
        db.expanded.retain(|id| ids.contains(id));
        Ok(db)
    }
    pub(super) fn save(&self, path: &Path) -> Result<(), String> {
        self.validate()?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_FILE {
            return Err("项目配置文件达到大小限制；请减少内容。".into());
        }
        let parent = path.parent().ok_or("项目文件目录无效")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        tmp.write_all(&bytes).map_err(|e| e.to_string())?;
        tmp.as_file().sync_all().map_err(|e| e.to_string())?;
        tmp.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Recovery {
    pub(super) draft: Option<PropertyDraft>,
    pub(super) dialog: Option<Dialog>,
}
impl Recovery {
    pub(super) fn is_empty(&self) -> bool {
        self.draft.is_none() && self.dialog.is_none()
    }
    pub(super) fn path(path: &Path) -> PathBuf {
        path.with_file_name("projects-recovery.json")
    }
    pub(super) fn load(path: &Path) -> Result<Option<Self>, String> {
        let mut file = match fs::File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let mut bytes = Vec::new();
        Read::by_ref(&mut file)
            .take((MAX_FILE + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > MAX_FILE {
            return Err("项目恢复文件超出大小限制。".into());
        }
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| e.to_string())
    }
    pub(super) fn save(&self, path: &Path) -> Result<(), String> {
        if self.is_empty() {
            return match fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e.to_string()),
            };
        }
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_FILE {
            return Err("未保存的内容过大，无法安全恢复。".into());
        }
        let parent = path.parent().ok_or("恢复目录无效")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        tmp.write_all(&bytes).map_err(|e| e.to_string())?;
        tmp.as_file().sync_all().map_err(|e| e.to_string())?;
        tmp.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }
}
