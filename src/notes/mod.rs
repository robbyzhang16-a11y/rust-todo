//! Note workspace. Owns the note state, persistence lifecycle and feature API.
mod model;
mod storage;
#[cfg(test)]
mod tests;
mod ui;

use chrono::{Local, Utc};
use eframe::egui::Context;
pub use model::NoteExcerpt;
use model::{note_matches, valid_note_title, NoteDb};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

// Notes use a bounded first-dirty interval, independent of other editors.
const NOTE_AUTOSAVE_INTERVAL: Duration = Duration::from_secs(5);

pub struct NoteWorkspace {
    db: NoteDb,
    path: PathBuf,
    next_save: Option<Instant>,
    dirty: bool,
    error: Option<String>,
    load_failed: bool,
    confirm_delete: Option<u64>,
    focus_body: bool,
    rename_tab: Option<u64>,
    rename_text: String,
    rename_focus: bool,
    search: String,
    wrap_text: bool,
    bash_command: Option<String>,
    ai_excerpt: Option<NoteExcerpt>,
    menu_excerpt: Option<NoteExcerpt>,
}
impl NoteWorkspace {
    pub(crate) fn footer_status(&self) -> (String, bool) {
        (
            format!(
                "{} 个打开的笔记  |  本地存储 · {}",
                self.db.tabs.len(),
                if self.load_failed || self.error.is_some() {
                    "请检查保存状态"
                } else if self.dirty {
                    "自动保存中…"
                } else {
                    "已就绪"
                }
            ),
            self.load_failed || self.error.is_some(),
        )
    }
    pub(crate) fn validate_backup(path: &std::path::Path) -> Result<(), String> {
        NoteDb::load(path).map(|_| ())
    }
    pub(crate) fn prepare_backup(&mut self, restoring: bool) -> bool {
        (restoring || !self.load_failed)
            && self.confirm_delete.is_none()
            && (self.rename_tab.is_none() || valid_note_title(&self.rename_text))
            && self.flush()
    }
    pub fn load(path: PathBuf) -> Self {
        match NoteDb::load(&path) {
            Ok(db) => Self {
                db,
                path,
                next_save: None,
                dirty: false,
                error: None,
                load_failed: false,
                confirm_delete: None,
                focus_body: false,
                rename_tab: None,
                rename_text: String::new(),
                rename_focus: false,
                search: String::new(),
                wrap_text: true,
                bash_command: None,
                ai_excerpt: None,
                menu_excerpt: None,
            },
            Err(e) => Self {
                db: NoteDb::default(),
                path,
                next_save: None,
                dirty: false,
                error: Some(e),
                load_failed: true,
                confirm_delete: None,
                focus_body: false,
                rename_tab: None,
                rename_text: String::new(),
                rename_focus: false,
                search: String::new(),
                wrap_text: true,
                bash_command: None,
                ai_excerpt: None,
                menu_excerpt: None,
            },
        }
    }
    #[cfg(test)]
    pub fn empty(path: PathBuf) -> Self {
        Self {
            db: NoteDb::default(),
            path,
            next_save: None,
            dirty: false,
            error: None,
            load_failed: false,
            confirm_delete: None,
            focus_body: false,
            rename_tab: None,
            rename_text: String::new(),
            rename_focus: false,
            search: String::new(),
            wrap_text: true,
            bash_command: None,
            ai_excerpt: None,
            menu_excerpt: None,
        }
    }
    pub fn take_ai_excerpt(&mut self) -> Option<NoteExcerpt> {
        self.ai_excerpt.take()
    }
    /// Exact original selected text; enqueue only from the user-clicked menu.
    pub fn take_bash_command(&mut self) -> Option<String> {
        self.bash_command.take()
    }
    fn mark_dirty(&mut self, now: Instant) {
        // Do not debounce each keystroke: continuous typing still saves within
        // five seconds of the first uncommitted edit in the current batch.
        self.next_save.get_or_insert(now + NOTE_AUTOSAVE_INTERVAL);
        self.dirty = true;
        self.error = None;
    }
    pub fn flush(&mut self) -> bool {
        // Explicit save, navigation, module switch, exit and upgrade commit a
        // valid rename; an unfinished invalid name never blocks these actions.
        self.finish_rename();
        self.flush_at(Instant::now())
    }
    fn begin_rename(&mut self, id: u64) {
        if self.load_failed || self.confirm_delete.is_some() {
            return;
        }
        self.navigate(Some(id));
        if self.db.active == Some(id) {
            if let Some(note) = self.db.notes.iter().find(|n| n.id == id) {
                self.focus_body = false;
                self.rename_tab = Some(id);
                self.rename_text = note.title.clone();
                self.rename_focus = true;
            }
        }
    }
    fn cancel_rename(&mut self) {
        self.rename_tab = None;
        self.rename_text.clear();
        self.rename_focus = false;
    }
    fn finish_rename(&mut self) {
        if let Some(id) = self.rename_tab {
            if valid_note_title(&self.rename_text) {
                if let Some(note) = self.db.notes.iter_mut().find(|n| n.id == id) {
                    if note.title != self.rename_text {
                        note.title = std::mem::take(&mut self.rename_text);
                        self.edit_changed(id, Instant::now());
                    }
                }
            }
        }
        self.cancel_rename();
    }
    fn flush_at(&mut self, now: Instant) -> bool {
        if !self.dirty {
            self.next_save = None;
            return true;
        }
        if self.load_failed {
            return false;
        }
        match self.db.save(&self.path) {
            Ok(()) => {
                self.next_save = None;
                self.dirty = false;
                self.error = None;
                true
            }
            Err(e) => {
                // Keep all unsaved text and retry at the regular interval,
                // rather than busy-looping or forgetting the pending save.
                self.next_save = Some(now + NOTE_AUTOSAVE_INTERVAL);
                self.error = Some(format!("笔记保存失败：{e}"));
                false
            }
        }
    }
    pub fn auto_save(&mut self, ctx: &Context, now: Instant) {
        if !self.dirty {
            return;
        }
        if let Some(at) = self.next_save {
            if now >= at {
                self.flush_at(now);
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(at - now);
            }
        }
    }
    #[cfg(test)]
    pub fn can_restart(&self) -> bool {
        !self.dirty && self.confirm_delete.is_none()
    }
    pub fn can_leave(&mut self) -> bool {
        self.confirm_delete.is_none() && self.flush()
    }
    // Save the outgoing editor first. Tab metadata is persisted too, so restart
    // (including in-app upgrades) restores the opened notes and active tab.
    fn navigate(&mut self, id: Option<u64>) {
        if self.confirm_delete.is_some() || !self.flush() || self.db.active == id {
            return;
        }
        if let Some(id) = id {
            if !self.db.notes.iter().any(|n| n.id == id) {
                return;
            }
            if !self.db.tabs.contains(&id) {
                self.db.tabs.push(id);
            }
        }
        self.db.active = id;
        self.focus_body = false;
        self.cancel_rename();
        self.mark_dirty(Instant::now());
        self.flush();
    }
    pub fn new_note(&mut self) {
        if self.load_failed || self.confirm_delete.is_some() || !self.flush() {
            return;
        }
        let date = Local::now().format("%Y%m%d").to_string();
        if let Err(e) = self.db.add(&date, None, String::new()) {
            self.error = Some(e);
            return;
        }
        self.focus_body = true;
        self.cancel_rename();
        self.mark_dirty(Instant::now());
        self.flush();
    }
    fn remove_tab(db: &mut NoteDb, id: u64) {
        let Some(index) = db.tabs.iter().position(|&t| t == id) else {
            return;
        };
        db.tabs.remove(index);
        if db.active == Some(id) {
            db.active = db.tabs.get(index).or_else(|| db.tabs.last()).copied();
        }
    }
    fn close_tab(&mut self, id: u64) {
        if self.confirm_delete.is_some() || !self.flush() {
            return;
        }
        if !self.db.tabs.contains(&id) {
            return;
        }
        Self::remove_tab(&mut self.db, id);
        self.focus_body = false;
        self.cancel_rename();
        self.mark_dirty(Instant::now());
        self.flush();
    }
    fn delete(&mut self, id: u64) {
        if self.load_failed || !self.flush() {
            return;
        }
        let mut next = self.db.clone();
        Self::remove_tab(&mut next, id);
        next.notes.retain(|n| n.id != id);
        match next.save(&self.path) {
            Ok(()) => {
                self.db = next;
                self.confirm_delete = None;
                self.error = None;
                if self.rename_tab == Some(id) {
                    self.cancel_rename();
                }
                if self.menu_excerpt.as_ref().is_some_and(|e| e.id == id) {
                    self.menu_excerpt = None;
                }
            }
            Err(e) => {
                self.error = Some(format!("删除笔记失败：{e}"));
                self.confirm_delete = None;
            }
        }
    }
    fn edit_changed(&mut self, id: u64, now: Instant) {
        if let Some(n) = self.db.notes.iter_mut().find(|n| n.id == id) {
            n.updated_at = Utc::now();
            self.mark_dirty(now);
        }
    }

    pub fn agent_list(&mut self, query: &str) -> Result<serde_json::Value, String> {
        if self.load_failed || !self.flush_at(Instant::now()) {
            return Err("笔记尚未成功保存或不能读取".into());
        }
        let q = query.trim().to_lowercase();
        let mut notes: Vec<_> = self
            .db
            .notes
            .iter()
            .filter(|n| note_matches(n, &q))
            .collect();
        notes.sort_by_key(|n| std::cmp::Reverse(n.updated_at));
        let total = notes.len();
        let items:Vec<_>=notes.into_iter().take(100).map(|n|serde_json::json!({"id":n.id,"title":n.name(),"summary":n.body.chars().take(120).collect::<String>(),"updated_at":n.updated_at})).collect();
        Ok(serde_json::json!({"total":total,"notes":items}))
    }
    pub fn agent_read(&mut self, id: u64) -> Result<serde_json::Value, String> {
        if self.load_failed || !self.flush_at(Instant::now()) {
            return Err("笔记尚未成功保存或不能读取".into());
        }
        let n = self
            .db
            .notes
            .iter()
            .find(|n| n.id == id)
            .ok_or("找不到笔记")?;
        Ok(
            serde_json::json!({"id":n.id,"title":n.name(),"body":n.body.chars().take(30000).collect::<String>(),"truncated":n.body.chars().nth(30000).is_some()}),
        )
    }
    pub fn agent_write(
        &mut self,
        id: Option<u64>,
        title: Option<String>,
        body: Option<String>,
    ) -> Result<serde_json::Value, String> {
        if self.load_failed || !self.can_leave() {
            return Err("请先完成正在编辑或删除的笔记".into());
        }
        if title
            .as_ref()
            .is_some_and(|s| s.chars().count() > 200 || s.contains(['\u{0}', '\n', '\r']))
            || body.as_ref().is_some_and(|s| s.len() > 1024 * 1024)
        {
            return Err("笔记标题或内容超出限制".into());
        }
        let mut next = self.db.clone();
        let id = if let Some(id) = id {
            let n = next
                .notes
                .iter_mut()
                .find(|n| n.id == id)
                .ok_or("找不到笔记")?;
            if let Some(t) = title {
                n.title = t;
            }
            if let Some(b) = body {
                n.body = b;
            }
            n.updated_at = Utc::now();
            id
        } else {
            next.add(
                &Local::now().format("%Y%m%d").to_string(),
                title,
                body.unwrap_or_default(),
            )?
        };
        next.save(&self.path)?;
        self.db = next;
        self.error = None;
        let n = self.db.notes.iter().find(|n| n.id == id).unwrap();
        Ok(serde_json::json!({"id":id,"title":n.name(),"saved":true}))
    }
}
