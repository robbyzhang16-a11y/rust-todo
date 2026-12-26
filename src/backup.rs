//! Local, portable data snapshots. The fixed manifest is deliberately limited to
//! Todo/Note/Project; no configuration, Codex files or chat history are read.
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const FILES: [&str; 3] = ["tasks.json", "notes.json", "projects.json"];
const DRAFTS: [&str; 2] = ["todo-update-draft.json", "projects-recovery.json"];
const JOURNAL: &str = "data-restore-pending.json";
const MAX_FILE: usize = 64 * 1024 * 1024;
// JSON strings may expand when escaped. Limit memory/storage before parsing.
const MAX_BUNDLE: usize = 3 * MAX_FILE * 2 + 4096;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    json: String,
    sha256: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Bundle {
    format_version: u32,
    created_at: chrono::DateTime<Utc>,
    // An explicitly absent database represents a fresh, empty module.
    files: [Option<Entry>; 3],
}

fn read_limited(path: &Path, max: usize) -> Result<Option<Vec<u8>>, String> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("无法读取 {}：{e}", path.display())),
    };
    let mut bytes = Vec::new();
    file.take((max + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("读取失败：{e}"))?;
    if bytes.len() > max {
        return Err(format!("文件超过大小限制：{}", path.display()));
    }
    Ok(Some(bytes))
}

fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("无效的本地数据目录")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    temp.write_all(bytes).map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist(path).map_err(|e| e.to_string())?;
    sync_dir(dir)
}

fn sync_dir(dir: &Path) -> Result<(), String> {
    #[cfg(unix)]
    fs::File::open(dir)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

fn remove_if_present(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => sync_dir(path.parent().ok_or("无效的本地数据目录")?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("无法清理 {}：{e}", path.display())),
    }
}

impl Bundle {
    fn capture(dir: &Path) -> Result<Self, String> {
        let mut files = [None, None, None];
        for (i, name) in FILES.iter().enumerate() {
            if let Some(bytes) = read_limited(&dir.join(name), MAX_FILE)? {
                let json = String::from_utf8(bytes).map_err(|e| format!("{name}：{e}"))?;
                files[i] = Some(Entry {
                    sha256: digest(&json),
                    json,
                });
            }
        }
        let bundle = Self {
            format_version: 1,
            created_at: Utc::now(),
            files,
        };
        bundle.validate()?;
        Ok(bundle)
    }

    pub(crate) fn read(path: &Path) -> Result<Self, String> {
        let bytes = read_limited(path, MAX_BUNDLE)?.ok_or("找不到备份文件")?;
        let bundle: Self =
            serde_json::from_slice(&bytes).map_err(|e| format!("备份格式不正确：{e}"))?;
        bundle.validate()?;
        Ok(bundle)
    }

    fn validate(&self) -> Result<(), String> {
        if self.format_version != 1 {
            return Err("不支持此备份版本。".into());
        }
        // Run the production database validators in a disposable directory so
        // malformed JSON never reaches the real data path or live editors.
        let stage = tempfile::tempdir().map_err(|e| e.to_string())?;
        for (entry, name) in self.files.iter().zip(FILES) {
            if let Some(entry) = entry {
                if entry.json.len() > MAX_FILE || digest(&entry.json) != entry.sha256 {
                    return Err(format!("{name} 超过大小限制或校验失败。"));
                }
                let value: serde_json::Value = serde_json::from_str(&entry.json)
                    .map_err(|e| format!("{name} 格式不正确：{e}"))?;
                if value.get("schema_version").and_then(|v| v.as_u64()) != Some(1) {
                    return Err(format!("{name} 数据版本不正确。"));
                }
                fs::write(stage.path().join(name), entry.json.as_bytes())
                    .map_err(|e| e.to_string())?;
            }
        }
        crate::todo::Database::load(&stage.path().join(FILES[0]))?;
        crate::notes::NoteWorkspace::validate_backup(&stage.path().join(FILES[1]))?;
        crate::project::ProjectPanel::validate_backup(&stage.path().join(FILES[2]))?;
        Ok(())
    }

    fn save(&self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_BUNDLE {
            return Err("备份总大小超过限制。".into());
        }
        atomic_write(path, &bytes)
    }

    pub(crate) fn summary(&self) -> String {
        let counts: Vec<_> = self
            .files
            .iter()
            .zip(["tasks", "notes", "projects"])
            .map(|(entry, key)| {
                entry
                    .as_ref()
                    .and_then(|e| serde_json::from_str::<serde_json::Value>(&e.json).ok())
                    .and_then(|v| v.get(key).and_then(|a| a.as_array()).map(Vec::len))
                    .unwrap_or(0)
            })
            .collect();
        format!(
            "创建于 {}：{} 项任务、{} 篇笔记、{} 个项目节点（含项目公共配置）",
            self.created_at
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S"),
            counts[0],
            counts[1],
            counts[2]
        )
    }

    fn apply(&self, dir: &Path) -> Result<(), String> {
        for (entry, name) in self.files.iter().zip(FILES) {
            let path = dir.join(name);
            match entry {
                Some(entry) => atomic_write(&path, entry.json.as_bytes())?,
                None => remove_if_present(&path)?,
            }
        }
        Ok(())
    }
}

fn create_named(dir: &Path, bundle: &Bundle, prefix: &str) -> Result<PathBuf, String> {
    let folder = dir.join("Backups");
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f");
    let bytes = serde_json::to_vec(bundle).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_BUNDLE {
        return Err("备份总大小超过限制。".into());
    }
    // persist_noclobber preserves previous backups even at the same timestamp.
    let mut temp = tempfile::NamedTempFile::new_in(&folder).map_err(|e| e.to_string())?;
    temp.write_all(&bytes).map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    let suffix = tempfile::Builder::new()
        .prefix(&format!("{prefix}-{stamp}-"))
        .suffix(".json")
        .tempfile_in(&folder)
        .map_err(|e| e.to_string())?;
    // Reserve an unused random file name, remove the empty placeholder and
    // then atomically install without clobbering any existing destination.
    let path = suffix.path().to_path_buf();
    suffix.close().map_err(|e| e.to_string())?;
    temp.persist_noclobber(&path).map_err(|e| e.to_string())?;
    sync_dir(&folder)?;
    Ok(path)
}

fn preserve_raw_before_restore(dir: &Path) -> Result<PathBuf, String> {
    let folder = dir.join("Backups");
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let raw = tempfile::Builder::new()
        .prefix("BeforeRestore-Raw-")
        .tempdir_in(&folder)
        .map_err(|e| e.to_string())?;
    for name in FILES {
        let mut source = match fs::File::open(dir.join(name)) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("无法保护恢复前原始数据：{e}")),
        };
        let mut dest = fs::File::create(raw.path().join(name)).map_err(|e| e.to_string())?;
        std::io::copy(&mut source, &mut dest).map_err(|e| e.to_string())?;
        dest.sync_all().map_err(|e| e.to_string())?;
    }
    atomic_write(
        &raw.path().join("README.txt"),
        "恢复前原始文件因格式异常，无法生成有效备份。保留原字节供人工修复。".as_bytes(),
    )?;
    sync_dir(raw.path())?;
    let path = raw.keep();
    sync_dir(&folder)?;
    Ok(path)
}

fn require_clean_recovery(dir: &Path) -> Result<(), String> {
    for file in DRAFTS {
        match dir.join(file).try_exists() {
            Ok(false) => {}
            Ok(true) => return Err("存在未处理的恢复草稿，请先完成编辑后再操作。".into()),
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

pub(crate) fn create(dir: &Path) -> Result<PathBuf, String> {
    require_clean_recovery(dir)?;
    create_named(dir, &Bundle::capture(dir)?, "RustTodo")
}

/// Stage the verified replacement only after preserving current data. Once the
/// journal is published nothing may write live data except recovery, until all
/// files have been applied and the journal removed under the instance lock.
pub(crate) fn restore(dir: &Path, bundle: &Bundle) -> Result<PathBuf, String> {
    require_clean_recovery(dir)?;
    if pending(dir) {
        return Err("已有恢复操作待完成，请重新启动程序。".into());
    }
    bundle.validate()?;
    let safety = match Bundle::capture(dir) {
        Ok(before) => create_named(dir, &before, "BeforeRestore")?,
        // The app's primary recovery case: if existing files cannot be
        // decoded, preserve their exact bytes separately before replacement.
        // This folder is forensic data, not a verified importable bundle.
        Err(_) => preserve_raw_before_restore(dir)?,
    };
    bundle.save(&dir.join(JOURNAL))?;
    recover(dir)?;
    Ok(safety)
}

pub(crate) fn pending(dir: &Path) -> bool {
    // Uncertain filesystem state is treated as pending to prevent stale writes.
    dir.join(JOURNAL).try_exists().unwrap_or(true)
}

/// Startup must call this while holding the instance lock and before loading
/// any workspace. Interrupted restores are idempotently rolled forward.
pub(crate) fn recover(dir: &Path) -> Result<(), String> {
    if !pending(dir) {
        return Ok(());
    }
    let path = dir.join(JOURNAL);
    let bundle = Bundle::read(&path)?;
    require_clean_recovery(dir)?;
    bundle.apply(dir)?;
    // Data is already committed. Treat removal as the commit point. A failed
    // directory fsync can allow idempotent journal replay after power loss,
    // but must not leave the old in-memory state active after a successful unlink.
    fs::remove_file(&path).map_err(|e| format!("无法清理恢复日志：{e}"))?;
    let _ = sync_dir(dir);
    Ok(())
}

#[derive(Default)]
pub(crate) struct BackupUi {
    path: String,
    preview: Option<(PathBuf, Bundle, String)>,
    message: String,
    error: bool,
    action: Option<Action>,
}

pub(crate) enum Action {
    Create,
    Restore(Bundle),
}

impl BackupUi {
    pub(crate) fn take_action(&mut self) -> Option<Action> {
        self.action.take()
    }

    pub(crate) fn result(&mut self, result: Result<PathBuf, String>, restored: bool) {
        match result {
            Ok(path) => {
                self.error = false;
                if !restored {
                    self.path = path.to_string_lossy().into_owned();
                }
                self.message = format!(
                    "{}：{}",
                    if restored && path.is_dir() {
                        "恢复成功，原始损坏数据已单独保留（不能直接导入）"
                    } else if restored {
                        "恢复成功，恢复前备份已保存"
                    } else {
                        "备份成功"
                    },
                    path.display()
                );
            }
            Err(e) => {
                self.error = true;
                self.message = e;
            }
        }
    }

    pub(crate) fn show(&mut self, ui: &mut eframe::egui::Ui, busy: bool) {
        use crate::theme::{heading, MUTED, RED, TEXT};
        use eframe::egui::{RichText, TextEdit};
        ui.separator();
        ui.label(
            RichText::new("本地备份与恢复")
                .font(heading(15.))
                .color(TEXT),
        );
        ui.label(
            "备份 Todo、Note、Project 数据。不会包含 AI 配置、API 密钥配置或 Codex 会话历史。",
        );
        ui.label(
            RichText::new("备份为本地明文文件；项目键值和笔记可能包含敏感信息，请妥善保管。")
                .color(MUTED),
        );
        if busy {
            ui.label(RichText::new("AI 会话正在运行，完成或停止后才能备份和恢复。").color(MUTED));
        }
        if ui
            .add_enabled(!busy, eframe::egui::Button::new("一键备份"))
            .clicked()
        {
            self.action = Some(Action::Create);
            self.preview = None;
        }
        ui.label("恢复文件路径");
        if ui
            .add(
                TextEdit::singleline(&mut self.path)
                    .desired_width(f32::INFINITY)
                    .hint_text("粘贴备份 JSON 文件的完整路径"),
            )
            .changed()
        {
            self.preview = None;
        }
        if ui
            .add_enabled(
                !busy && !self.path.trim().is_empty(),
                eframe::egui::Button::new("验证备份"),
            )
            .clicked()
        {
            let path = PathBuf::from(self.path.trim().trim_matches('"'));
            match Bundle::read(&path) {
                Ok(bundle) => {
                    let summary = bundle.summary();
                    self.preview = Some((path, bundle, summary));
                    self.message.clear();
                }
                Err(e) => {
                    self.preview = None;
                    self.error = true;
                    self.message = e;
                }
            }
        }
        if let Some((path, _, summary)) = &self.preview {
            ui.label(summary);
            ui.label(path.display().to_string());
            ui.label(RichText::new("恢复将替换当前全部任务、笔记和项目（含公共配置），而非合并。先自动备份现有数据（若损坏则保留原始文件）；AI 和应用设置保持不变。").color(RED));
            let mut confirm = false;
            let mut cancel = false;
            ui.horizontal(|ui| {
                confirm = ui
                    .add_enabled(!busy, eframe::egui::Button::new("确认替换并恢复"))
                    .clicked();
                cancel = ui.button("取消").clicked();
            });
            if confirm {
                if let Some((_, bundle, _)) = self.preview.take() {
                    self.action = Some(Action::Restore(bundle));
                }
            } else if cancel {
                self.preview = None;
            }
        }
        if !self.message.is_empty() {
            ui.label(RichText::new(&self.message).color(if self.error { RED } else { TEXT }));
        }
    }

    pub(crate) fn cancel_preview(&mut self) {
        self.preview = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(dir: &Path, label: &str) {
        let now = "2026-12-25T00:00:00Z";
        let data = [
            json!({"schema_version":1,"next_id":2,"tasks":[{"id":1,"title":label,"description":"task","status":"Todo","priority":"Medium","created_at":now,"updated_at":now,"completed_at":null,"due":null}]}),
            json!({"schema_version":1,"next_id":2,"notes":[{"id":1,"title":label,"body":"memo","created_at":now,"updated_at":now}],"tabs":[1],"active":1}),
            json!({"schema_version":1,"next_id":2,"projects":[{"id":1,"parent":null,"name":label,"properties":{"value":"project"}}],"global":{"shared":"public"},"selected":1}),
        ];
        for (name, data) in FILES.iter().zip(data) {
            fs::write(dir.join(name), serde_json::to_vec(&data).unwrap()).unwrap();
        }
    }

    #[test]
    fn restore_replaces_all_data_and_preserves_unrelated_files() {
        let d = tempfile::tempdir().unwrap();
        fixture(d.path(), "old");
        fs::write(d.path().join("settings.json"), "secret").unwrap();
        fs::write(d.path().join("chat-history.json"), "chat").unwrap();
        let backup = create(d.path()).unwrap();
        assert!(!fs::read_to_string(&backup).unwrap().contains("secret"));
        fixture(d.path(), "new");
        let safety = restore(d.path(), &Bundle::read(&backup).unwrap()).unwrap();
        assert!(!pending(d.path()));
        for name in FILES {
            assert!(fs::read_to_string(d.path().join(name))
                .unwrap()
                .contains("old"));
        }
        assert!(Bundle::read(&safety).unwrap().files.iter().all(|v| v
            .as_ref()
            .unwrap()
            .json
            .contains("new")));
        assert_eq!(
            fs::read_to_string(d.path().join("settings.json")).unwrap(),
            "secret"
        );
        assert_eq!(
            fs::read_to_string(d.path().join("chat-history.json")).unwrap(),
            "chat"
        );
    }

    #[test]
    fn rejects_checksum_even_if_json_is_valid_and_rejects_valid_hash_with_invalid_schema() {
        let d = tempfile::tempdir().unwrap();
        fixture(d.path(), "existing");
        let mut b = Bundle::capture(d.path()).unwrap();
        b.files[0].as_mut().unwrap().json.push(' ');
        assert!(b.validate().is_err());
        let mut b = Bundle::capture(d.path()).unwrap();
        let e = b.files[0].as_mut().unwrap();
        e.json = r#"{"schema_version":1,"next_id":0,"tasks":[]}"#.into();
        e.sha256 = digest(&e.json);
        assert!(restore(d.path(), &b).is_err());
        assert!(!pending(d.path()));
        assert!(fs::read_to_string(d.path().join(FILES[0]))
            .unwrap()
            .contains("existing"));
    }

    #[test]
    fn startup_finishes_interrupted_restore_idempotently() {
        let d = tempfile::tempdir().unwrap();
        fixture(d.path(), "incoming");
        let b = Bundle::capture(d.path()).unwrap();
        fixture(d.path(), "before");
        b.save(&d.path().join(JOURNAL)).unwrap();
        atomic_write(
            &d.path().join(FILES[0]),
            b.files[0].as_ref().unwrap().json.as_bytes(),
        )
        .unwrap();
        assert!(pending(d.path()));
        recover(d.path()).unwrap();
        recover(d.path()).unwrap();
        for name in FILES {
            assert!(fs::read_to_string(d.path().join(name))
                .unwrap()
                .contains("incoming"));
        }
    }

    #[test]
    fn valid_backup_can_replace_corrupt_data_without_destroying_original_bytes() {
        let d = tempfile::tempdir().unwrap();
        fixture(d.path(), "incoming");
        let b = Bundle::capture(d.path()).unwrap();
        let bad = [0xff, 0, 1];
        fs::write(d.path().join(FILES[0]), bad).unwrap();
        let safety = restore(d.path(), &b).unwrap();
        assert!(safety.is_dir());
        assert_eq!(fs::read(safety.join(FILES[0])).unwrap(), bad);
        assert!(fs::read_to_string(d.path().join(FILES[0]))
            .unwrap()
            .contains("incoming"));
    }

    #[test]
    fn empty_backup_clears_existing_modules_but_drafts_prevent_restore() {
        let d = tempfile::tempdir().unwrap();
        let empty = Bundle::capture(d.path()).unwrap();
        fixture(d.path(), "new");
        fs::write(d.path().join(DRAFTS[0]), "draft").unwrap();
        assert!(restore(d.path(), &empty).is_err());
        fs::remove_file(d.path().join(DRAFTS[0])).unwrap();
        let safety = restore(d.path(), &empty).unwrap();
        assert!(safety.exists());
        assert!(FILES.iter().all(|name| !d.path().join(name).exists()));
    }
}
