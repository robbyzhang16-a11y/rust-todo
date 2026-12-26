//! Project workspace controller: editor state, commands, and durable transitions.
mod clipboard;
mod context;
mod model;
mod storage;
#[cfg(test)]
mod tests;
mod ui;

use crate::storage::AUTO_SAVE_DELAY;
use context::excerpt;
pub use context::ProjectExcerpt;
use eframe::egui::Context;
use model::{Area, ProjectClip, ProjectDb, Target};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf, time::Instant};
use storage::Recovery;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PropertyDraft {
    target: Target,
    saved_key: Option<String>,
    saved_value: String,
    key: String,
    value: String,
    focus: bool,
}
impl PropertyDraft {
    fn new(target: Target, old: Option<(String, String)>) -> Self {
        let (saved_key, saved_value) = old.map(|(k, v)| (Some(k), v)).unwrap_or_default();
        let key = saved_key.clone().unwrap_or_default();
        let value = saved_value.clone();
        Self {
            target,
            saved_key,
            saved_value,
            key,
            value,
            focus: true,
        }
    }
    fn dirty(&self) -> bool {
        self.key != self.saved_key.as_deref().unwrap_or("") || self.value != self.saved_value
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
enum Dialog {
    CreateProject { name: String },
    AddNode { parent: Target, name: String },
    Rename { target: Target, name: String },
    Delete { target: Target },
}
impl Dialog {
    fn recoverable(&self) -> bool {
        !matches!(self, Self::Delete { .. })
    }
    fn valid_target(&self, db: &ProjectDb) -> bool {
        match self {
            Self::CreateProject { .. } => true,
            Self::AddNode { parent, .. } => {
                parent.area == Area::Projects && db.node(*parent).is_some()
            }
            Self::Rename { target, .. } => {
                target.area == Area::Projects && db.node(*target).is_some()
            }
            Self::Delete { .. } => false,
        }
    }
}
enum TreeAction {
    Select(Target),
    Toggle(Target),
    Add(Target),
    Rename(Target),
    Delete(Target),
    Attach(u64),
    Copy(Target),
    CopyText(Target),
    Paste(Option<u64>),
}
enum PropAction {
    Edit(String, String),
    Add,
    Override(String),
    Delete(String),
    PublicReference(String, bool),
}

pub struct ProjectPanel {
    db: ProjectDb,
    path: PathBuf,
    load_failed: bool,
    dirty: bool,
    next_save: Option<Instant>,
    error: Option<String>,
    show_inherited: bool,
    // Presentation-only state; never writes registry data or affects AI resolution.
    property_columns: [f32; 2],
    selected_property: Option<(Target, String)>,
    clipboard: Option<ProjectClip>,
    clipboard_notice: String,
    paste_press_seen: bool,
    recovery_active: bool,
    recovery_blocked: bool,
    update_recovery_written: bool,
    draft: Option<PropertyDraft>,
    dialog: Option<Dialog>,
    dialog_error: String,
}
impl ProjectPanel {
    pub(crate) fn footer_status(&self) -> (String, bool) {
        let target = self.selected(Area::Projects);
        let status = if self.error.is_some() {
            "请检查保存状态"
        } else if self.dirty || self.draft.as_ref().is_some_and(PropertyDraft::dirty) {
            "自动保存中…"
        } else {
            "已就绪"
        };
        (
            format!("当前节点：{}  |  本地存储 · {status}", self.db.path(target)),
            self.error.is_some(),
        )
    }
    pub(crate) fn validate_backup(path: &std::path::Path) -> Result<(), String> {
        ProjectDb::load(path).map(|_| ())
    }
    pub(crate) fn prepare_backup(&mut self, restoring: bool) -> bool {
        (restoring || !self.load_failed)
            && !self.recovery_blocked
            && self.dialog.is_none()
            && self.flush()
    }
    pub fn load(dir: PathBuf) -> Self {
        let path = dir.join("projects.json");
        let (db, load_failed, error) = match ProjectDb::load(&path) {
            Ok(db) => (db, false, None),
            Err(e) => (
                ProjectDb::default(),
                true,
                Some(format!("项目读取失败：{e}")),
            ),
        };
        let mut panel = Self {
            db,
            path,
            load_failed,
            dirty: false,
            next_save: None,
            error,
            show_inherited: false,
            property_columns: [0.28, 0.78],
            selected_property: None,
            clipboard: None,
            clipboard_notice: String::new(),
            paste_press_seen: false,
            recovery_active: false,
            recovery_blocked: false,
            update_recovery_written: false,
            draft: None,
            dialog: None,
            dialog_error: String::new(),
        };
        match Recovery::load(&Recovery::path(&panel.path)) {
            Ok(Some(mut recovery)) => {
                if load_failed
                    || recovery.draft.as_ref().is_some_and(|d| {
                        d.target.area != Area::Projects || !panel.db.exists(d.target)
                    })
                    || recovery
                        .dialog
                        .as_ref()
                        .is_some_and(|d| !d.valid_target(&panel.db))
                {
                    panel.recovery_blocked = true;
                    panel.error =
                        Some("项目恢复文件与现有节点不匹配，已保留原文件，暂不覆盖。".into());
                } else {
                    if let Some(d) = recovery.draft.as_mut() {
                        d.focus = true;
                        panel.db.selected = d.target.id;
                        let mut parent = panel.db.node(d.target).and_then(|n| n.parent);
                        while let Some(id) = parent {
                            panel.db.expanded.insert(id);
                            parent = panel.db.node(Target::project(id)).and_then(|n| n.parent);
                        }
                    }
                    panel.draft = recovery.draft;
                    panel.dialog = recovery.dialog;
                    panel.recovery_active = true;
                    panel.error = Some("已恢复更新前尚未保存的项目编辑。".into());
                }
            }
            Ok(None) => {}
            Err(e) => {
                panel.recovery_blocked = true;
                panel.error = Some(format!("项目恢复文件读取失败，已保留原文件：{e}"));
            }
        }
        panel
    }
    #[cfg(test)]
    pub fn empty(dir: PathBuf) -> Self {
        Self::load(dir)
    }
    fn mark_dirty(&mut self, now: Instant) {
        self.dirty = true;
        self.next_save = Some(now + AUTO_SAVE_DELAY);
        self.error = None;
    }
    fn observe_draft(&mut self) {
        self.next_save = Some(Instant::now() + AUTO_SAVE_DELAY);
        self.error = None;
    }
    pub fn flush(&mut self) -> bool {
        let draft_dirty = self.draft.as_ref().is_some_and(PropertyDraft::dirty);
        if !self.dirty && !draft_dirty {
            return true;
        }
        if self.load_failed {
            return false;
        }
        self.next_save = None;
        let mut next = self.db.clone();
        let mut saved = None;
        if let Some(d) = self.draft.as_ref().filter(|d| d.dirty()) {
            match next.set_prop(d.target, d.saved_key.as_deref(), &d.key, &d.value) {
                Ok(pair) => saved = Some(pair),
                Err(e) => {
                    self.error = Some(e);
                    return false;
                }
            }
        }
        match next.save(&self.path) {
            Ok(()) => {
                self.db = next;
                self.dirty = false;
                self.error = None;
                if let (Some(d), Some((key, value))) = (&mut self.draft, saved) {
                    d.key = key.clone();
                    d.saved_key = Some(key);
                    d.saved_value = value;
                }
                if self.recovery_active && self.dialog.is_none() {
                    self.sync_recovery()
                } else {
                    true
                }
            }
            Err(e) => {
                self.error = Some(format!("项目保存失败：{e}"));
                false
            }
        }
    }
    pub fn auto_save(&mut self, ctx: &Context, now: Instant) {
        if let Some(at) = self.next_save {
            if now >= at {
                self.flush();
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(at - now);
            }
        }
    }
    /// Intentional navigation cancels an invalid *uncommitted* property draft.
    /// Valid drafts still autosave, and actual storage failures still block
    /// navigation so that user data cannot be silently lost.
    fn finish_for_navigation(&mut self) -> bool {
        let invalid = self.draft.as_ref().is_some_and(|d| {
            d.dirty()
                && self
                    .db
                    .clone()
                    .set_prop(d.target, d.saved_key.as_deref(), &d.key, &d.value)
                    .is_err()
        });
        if !invalid || self.load_failed {
            return self.flush();
        }

        // Never turn invalid text into a key or overwrite the last saved value.
        // A recovered invalid draft may also have a sidecar; clear that only
        // after saving other pending changes successfully.
        let draft = self.draft.take();
        self.next_save = None;
        self.error = None;
        if self.flush() && (!self.recovery_active || self.sync_recovery()) {
            true
        } else {
            self.draft = draft;
            false
        }
    }

    pub fn can_leave(&mut self) -> bool {
        self.dialog.is_none() && self.finish_for_navigation()
    }
    fn recovery_snapshot(&self) -> Recovery {
        Recovery {
            draft: self.draft.clone().filter(PropertyDraft::dirty),
            dialog: self.dialog.clone().filter(Dialog::recoverable),
        }
    }
    fn sync_recovery(&mut self) -> bool {
        let snapshot = self.recovery_snapshot();
        if self.recovery_blocked {
            if snapshot.is_empty() {
                return true;
            }
            self.error = Some("已有无法读取的项目恢复文件，为避免覆盖，暂不能安全重启。".into());
            return false;
        }
        if !self.recovery_active && snapshot.is_empty() {
            return true;
        }
        let empty = snapshot.is_empty();
        match snapshot.save(&Recovery::path(&self.path)) {
            Ok(()) => {
                self.recovery_active = !empty;
                true
            }
            Err(e) => {
                self.error = Some(format!("项目恢复保存失败：{e}"));
                false
            }
        }
    }
    pub fn has_pending_recovery(&self) -> bool {
        self.recovery_active
    }
    /// Flush valid edits; preserve invalid or partially entered text in a local
    /// atomic recovery file. A pending deletion confirmation is always canceled.
    pub fn prepare_update_restart(&mut self) -> bool {
        if matches!(self.dialog, Some(Dialog::Delete { .. })) {
            self.dialog = None;
            self.dialog_error.clear();
        }
        let existed = self.recovery_active;
        let saved = self.flush();
        if !saved && self.recovery_snapshot().is_empty() {
            return false;
        }
        let ok = self.sync_recovery();
        if ok && !existed && self.recovery_active {
            self.update_recovery_written = true;
        }
        ok
    }
    /// A failed updater launch leaves the existing editor untouched. Remove
    /// only the temporary recovery sidecar produced by this restart attempt;
    /// a sidecar restored from an older run remains protected.
    pub fn cancel_update_restart(&mut self) -> bool {
        if !self.update_recovery_written {
            return true;
        }
        match Recovery::default().save(&Recovery::path(&self.path)) {
            Ok(()) => {
                self.update_recovery_written = false;
                self.recovery_active = false;
                true
            }
            Err(e) => {
                self.error = Some(format!("取消重启后无法清理项目恢复文件：{e}"));
                false
            }
        }
    }
    fn commit(&mut self, next: ProjectDb) -> Result<(), String> {
        if self.load_failed {
            return Err("项目文件读取失败，为保护原文件已禁止写入。".into());
        }
        next.save(&self.path)
            .map_err(|e| format!("项目保存失败：{e}"))?;
        self.db = next;
        self.dirty = false;
        self.next_save = None;
        self.error = None;
        Ok(())
    }
    fn begin_dialog(&mut self, dialog: Dialog) {
        if self.dialog.is_none() && !self.load_failed && self.flush() {
            self.dialog = Some(dialog);
            self.dialog_error.clear();
        }
    }
    pub fn new_project(&mut self) {
        self.begin_dialog(Dialog::CreateProject {
            name: String::new(),
        });
    }
    fn selected(&self, _area: Area) -> Target {
        Target::project(self.db.selected)
    }
    fn select(&mut self, target: Target) {
        if target.area != Area::Projects || !self.db.exists(target) {
            return;
        }
        if self.db.selected != target.id && !self.finish_for_navigation() {
            return;
        }
        if self.draft.as_ref().is_some_and(|d| d.target != target) {
            self.draft = None;
        }
        if self.db.selected != target.id {
            self.db.selected = target.id;
            self.mark_dirty(Instant::now());
        }
    }
    fn expand(&mut self, t: Target) {
        if !self.db.expanded.remove(&t.id) {
            self.db.expanded.insert(t.id);
        }
        self.mark_dirty(Instant::now());
    }
    fn copy_node(&mut self, target: Target) {
        if !self.flush() || self.load_failed {
            return;
        }
        match self.db.copy_subtree(target) {
            Ok(clip) => {
                self.clipboard_notice = format!("已复制 {} 个节点", clip.nodes.len());
                self.clipboard = Some(clip);
            }
            Err(e) => self.error = Some(e),
        }
    }
    fn paste_node(&mut self, parent: Option<u64>) {
        if !self.flush() || self.load_failed {
            return;
        }
        let Some(clip) = self.clipboard.as_ref() else {
            return;
        };
        let mut next = self.db.clone();
        match next
            .paste_subtree(clip, parent)
            .and_then(|id| self.commit(next).map(|_| id))
        {
            Ok(id) => {
                self.draft = None;
                self.clipboard_notice = format!("已粘贴：{}", self.db.title(Target::project(id)));
            }
            Err(e) => self.error = Some(e),
        }
    }
    fn tree_action(&mut self, a: TreeAction, ctx: &Context) -> Option<ProjectExcerpt> {
        match a {
            TreeAction::Select(t) => self.select(t),
            TreeAction::Toggle(t) => self.expand(t),
            TreeAction::Add(t) => self.begin_dialog(Dialog::AddNode {
                parent: t,
                name: String::new(),
            }),
            TreeAction::Rename(t) => self.begin_dialog(Dialog::Rename {
                target: t,
                name: self.db.title(t).to_owned(),
            }),
            TreeAction::Delete(t) => self.begin_dialog(Dialog::Delete { target: t }),
            TreeAction::Attach(id) => {
                if self.flush() {
                    self.select(Target::project(id));
                    return excerpt(&self.db, id);
                }
            }
            TreeAction::Copy(t) => self.copy_node(t),
            TreeAction::CopyText(t) => self.copy_node_text(t, ctx),
            TreeAction::Paste(parent) => self.paste_node(parent),
        }
        None
    }
    fn prop_action(&mut self, target: Target, a: PropAction) {
        if self.load_failed || !self.flush() {
            return;
        }
        match a {
            PropAction::Edit(k, v) => self.draft = Some(PropertyDraft::new(target, Some((k, v)))),
            PropAction::Add => self.draft = Some(PropertyDraft::new(target, None)),
            PropAction::Override(k) => {
                let mut next = self.db.clone();
                let res = next
                    .override_key(target, &k)
                    .and_then(|_| self.commit(next));
                match res {
                    Ok(()) => {
                        if let Some(v) = self.db.props(target).and_then(|p| p.get(&k)).cloned() {
                            self.draft = Some(PropertyDraft::new(target, Some((k, v))));
                        }
                    }
                    Err(e) => self.error = Some(e),
                }
            }
            PropAction::PublicReference(key, selected) => {
                let mut next = self.db.clone();
                let res = next
                    .set_public_reference(target, &key, selected)
                    .and_then(|_| self.commit(next));
                if let Err(e) = res {
                    self.error = Some(e);
                } else if selected {
                    // Immediately expose the newly linked value even when the
                    // user had hidden inherited properties.
                    self.show_inherited = true;
                }
            }
            PropAction::Delete(k) => {
                let mut next = self.db.clone();
                let res = next.delete_prop(target, &k).and_then(|_| self.commit(next));
                match res {
                    Ok(()) => {
                        if self.draft.as_ref().is_some_and(|d| {
                            d.target == target && d.saved_key.as_deref() == Some(&k)
                        }) {
                            self.draft = None;
                        }
                    }
                    Err(e) => self.error = Some(e),
                }
            }
        }
    }
    fn apply_dialog(&mut self, dialog: &Dialog) -> Result<(), String> {
        if !self.flush() {
            return Err("请先完成当前键值编辑。".into());
        }
        let mut next = self.db.clone();
        match dialog {
            Dialog::CreateProject { name } => {
                next.create_project(name)?;
            }
            Dialog::AddNode { parent, name } => {
                next.add(parent.area, Some(parent.id), name, BTreeMap::new())?;
            }
            Dialog::Rename { target, name } => {
                next.rename(*target, name)?;
            }
            Dialog::Delete { target } => {
                next.delete(*target)?;
            }
        }
        self.commit(next)?;
        self.draft = None;
        Ok(())
    }
}
