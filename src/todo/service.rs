//! Task application services: edit/commit, autosave and upgrade recovery.
use super::{editor::*, model::*, TodoWorkspace};
use crate::storage::{save_update_draft, take_update_draft};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
impl TodoWorkspace {
    pub(crate) fn load(path: PathBuf, font_ok: bool) -> Self {
        let (db, message, load_failed) = match Database::load(&path) {
            Ok(db) => (db, "本地存储 · 已就绪".into(), false),
            Err(e) => (Database::default(), e, true),
        };
        let (draft, quick_add, quick_open) =
            take_update_draft::<TodoRecovery>(&path.with_file_name("todo-update-draft.json"))
                .map(TodoRecovery::restore)
                .unwrap_or_default();
        let message = if draft.is_some() || !quick_add.is_empty() {
            "已恢复升级前的任务草稿".into()
        } else {
            message
        };
        Self {
            db,
            path,
            draft,
            view: View::All,
            status_filter: StatusFilter::default(),
            priority_filter: None,
            sort: Sort::Due,
            message,
            load_failed,
            is_error: load_failed,
            confirm_delete: false,
            preview: false,
            quick_add,
            quick_open,
            font_ok,
            task_recovery_written: false,
        }
    }
    #[cfg(test)]
    pub(crate) fn from_db(path: PathBuf, db: Database) -> Self {
        Self {
            db,
            path,
            draft: None,
            view: View::All,
            status_filter: StatusFilter::default(),
            priority_filter: None,
            sort: Sort::Due,
            message: String::new(),
            load_failed: false,
            is_error: false,
            confirm_delete: false,
            preview: false,
            quick_add: String::new(),
            quick_open: false,
            font_ok: true,
            task_recovery_written: false,
        }
    }
    pub(crate) fn prepare_backup(&mut self, restoring: bool) -> bool {
        (restoring || !self.load_failed)
            && !self.confirm_delete
            && self.quick_add.trim().is_empty()
            && self.save_draft()
    }
    pub(crate) fn backup_dir(&self) -> std::path::PathBuf {
        self.path
            .parent()
            .unwrap_or(std::path::Path::new("."))
            .to_path_buf()
    }
    pub(crate) fn reload_backup(&mut self) {
        *self = Self::load(self.path.clone(), self.font_ok);
    }
    pub(crate) fn has_draft(&self) -> bool {
        self.draft.is_some()
    }
    pub(crate) fn contains(&self, id: u64) -> bool {
        self.db.tasks.iter().any(|t| t.id == id)
    }
    pub(crate) fn deletion_pending(&self) -> bool {
        self.confirm_delete
    }
    pub(crate) fn cancel_update_restart(&mut self) {
        if self.task_recovery_written {
            let _ = std::fs::remove_file(self.path.with_file_name("todo-update-draft.json"));
            self.task_recovery_written = false;
        }
    }
    pub(super) fn error(&mut self, msg: impl Into<String>) {
        self.message = msg.into();
        self.is_error = true
    }
    pub(super) fn okay(&mut self, msg: impl Into<String>) {
        self.message = msg.into();
        self.is_error = false
    }
    pub(crate) fn can_switch(&mut self) -> bool {
        self.save_draft()
    }
    pub(crate) fn open(&mut self, id: u64) {
        if self.draft.as_ref().is_some_and(|d| d.task.id == id) {
            return;
        }
        if self.can_switch() {
            self.draft = self
                .db
                .tasks
                .iter()
                .find(|t| t.id == id)
                .cloned()
                .map(Draft::new);
            self.preview = false;
            self.confirm_delete = false
        }
    }
    pub(crate) fn new_task(&mut self) {
        if !self.load_failed && self.can_switch() {
            let t = Task::blank();
            self.draft = Some(Draft::new(t));
            self.preview = false;
            self.confirm_delete = false
        }
    }
    pub(super) fn commit(&mut self, db: Database) -> bool {
        if self.load_failed {
            self.error("数据读取失败，为保护原文件暂时禁止写入。");
            return false;
        }
        match db.save(&self.path) {
            Ok(()) => {
                self.db = db;
                self.okay("本地存储 · 已保存");
                true
            }
            Err(e) => {
                self.error(e);
                false
            }
        }
    }
    pub(super) fn mark_save_failed(&mut self, msg: impl Into<String>) {
        self.error(msg);
        if let Some(d) = self.draft.as_mut() {
            d.mark_failed()
        }
    }
    // Flush before navigating or exiting, or after the idle delay. Never discard invalid data.
    pub(crate) fn save_draft(&mut self) -> bool {
        let reverted = self
            .draft
            .as_ref()
            .is_some_and(|d| !d.dirty() && d.pending.as_ref().is_some_and(|p| p.failed));
        if reverted {
            if let Some(d) = self.draft.as_mut() {
                d.pending = None;
            }
            self.okay("本地存储 · 已保存");
        }
        let Some(d) = self.draft.as_ref().filter(|d| d.dirty()).cloned() else {
            return true;
        };
        let mut task = d.task.clone();
        match normalize_due(&d.due) {
            Ok(due) => task.due = due,
            Err(e) => {
                self.mark_save_failed(e);
                return false;
            }
        }
        let mut db = self.db.clone();
        let id = match db.upsert(task) {
            Ok(id) => id,
            Err(e) => {
                self.mark_save_failed(e);
                return false;
            }
        };
        if !self.commit(db) {
            if let Some(d) = self.draft.as_mut() {
                d.mark_failed();
            }
            return false;
        }
        // Keep the text and calendar position still being edited. Persist normalized values,
        // update ID/timestamps, and make the raw editor text the clean baseline so no repeat write.
        let mut saved = Draft::new(
            self.db
                .tasks
                .iter()
                .find(|t| t.id == id)
                .expect("saved task")
                .clone(),
        );
        saved.task.title = d.task.title;
        saved.task.assignee = d.task.assignee;
        saved.original = saved.task.clone();
        saved.due = d.due;
        saved.original_due = saved.due.clone();
        saved.calendar_month = d.calendar_month;
        self.draft = Some(saved);
        self.okay("本地存储 · 已自动保存");
        true
    }
    /// Flush actual data; preserve invalid edits and unsent quick-add text as
    /// recovery drafts, instead of waiting for an editor to lose focus.
    pub(crate) fn prepare_update_restart(&mut self) -> Result<(), String> {
        let saved = self.save_draft();
        let draft = if saved {
            None
        } else {
            self.draft.as_ref().map(|d| TaskDraftRecovery {
                task: d.task.clone(),
                original: d.original.clone(),
                due: d.due.clone(),
                original_due: d.original_due.clone(),
            })
        };
        if draft.is_some() || !self.quick_add.is_empty() {
            save_update_draft(
                &self.path.with_file_name("todo-update-draft.json"),
                &TodoRecovery {
                    draft,
                    quick_add: self.quick_add.clone(),
                    quick_open: self.quick_open,
                },
            )
            .map_err(|e| format!("任务草稿保存失败：{e}"))?;
            self.task_recovery_written = true;
        }
        Ok(())
    }
    pub(crate) fn auto_save_at(&mut self, now: Instant) -> Option<Duration> {
        let reverted = self
            .draft
            .as_ref()
            .is_some_and(|d| !d.dirty() && d.pending.as_ref().is_some_and(|p| p.failed));
        let action = self
            .draft
            .as_mut()
            .map_or(AutoSaveAction::Idle, |d| d.observe(now));
        if reverted {
            self.okay("本地存储 · 已保存");
        }
        match action {
            AutoSaveAction::Idle => None,
            AutoSaveAction::Wait(delay) => Some(delay),
            AutoSaveAction::Save => {
                self.save_draft();
                Some(Duration::ZERO)
            }
        }
    }
    pub(super) fn toggle(&mut self, id: u64) {
        if !self.can_switch() {
            return;
        }
        let mut db = self.db.clone();
        if let Some(t) = db.tasks.iter_mut().find(|t| t.id == id) {
            t.set_status(if t.status == Status::Done {
                Status::Todo
            } else {
                Status::Done
            });
            if self.commit(db) && self.draft.as_ref().is_some_and(|d| d.task.id == id) {
                self.draft = self
                    .db
                    .tasks
                    .iter()
                    .find(|t| t.id == id)
                    .cloned()
                    .map(Draft::new)
            }
        }
    }
    pub(super) fn delete(&mut self) {
        let Some(id) = self.draft.as_ref().map(|d| d.task.id) else {
            return;
        };
        if id == 0 {
            self.draft = None;
            return;
        }
        let mut db = self.db.clone();
        db.tasks.retain(|t| t.id != id);
        if self.commit(db) {
            self.draft = None
        }
        self.confirm_delete = false
    }
    pub(super) fn add_quick(&mut self) {
        if self.quick_add.trim().is_empty() {
            return;
        }
        if !self.can_switch() {
            return;
        }
        let mut t = Task::blank();
        t.title = self.quick_add.clone();
        let mut db = self.db.clone();
        match db.upsert(t) {
            Ok(id) => {
                if self.commit(db) {
                    self.quick_add.clear();
                    self.quick_open = false;
                    self.open(id)
                }
            }
            Err(e) => self.error(e),
        }
    }
}
