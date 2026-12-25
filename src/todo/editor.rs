//! Unsaved task editor, debounce and recovery snapshots.
use super::model::{due_date, month_start, Task};
use crate::storage::AUTO_SAVE_DELAY;
use chrono::{Local, NaiveDate};
use std::time::{Duration, Instant};
#[derive(Clone)]
pub(super) struct PendingSave {
    pub(super) task: Task,
    pub(super) due: String,
    pub(super) at: Instant,
    pub(super) failed: bool,
}
pub(super) enum AutoSaveAction {
    Idle,
    Wait(Duration),
    Save,
}
#[derive(Clone)]
pub(super) struct Draft {
    pub(super) task: Task,
    pub(super) original: Task,
    pub(super) due: String,
    pub(super) original_due: String,
    pub(super) calendar_month: NaiveDate,
    pub(super) pending: Option<PendingSave>,
}
impl Draft {
    pub(super) fn new(task: Task) -> Self {
        let due = task.due.clone().unwrap_or_default();
        let calendar_month =
            month_start(due_date(&due).unwrap_or_else(|| Local::now().date_naive()));
        Self {
            original: task.clone(),
            task,
            due: due.clone(),
            original_due: due,
            calendar_month,
            pending: None,
        }
    }
    pub(super) fn dirty(&self) -> bool {
        self.task != self.original || self.due != self.original_due
    }
    pub(super) fn same_pending(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|p| p.task == self.task && p.due == self.due)
    }
    pub(super) fn save_failed(&self) -> bool {
        self.dirty() && self.same_pending() && self.pending.as_ref().is_some_and(|p| p.failed)
    }
    pub(super) fn mark_failed(&mut self) {
        self.pending = Some(PendingSave {
            task: self.task.clone(),
            due: self.due.clone(),
            at: Instant::now(),
            failed: true,
        });
    }
    pub(super) fn observe(&mut self, now: Instant) -> AutoSaveAction {
        if !self.dirty() {
            self.pending = None;
            return AutoSaveAction::Idle;
        }
        if !self.same_pending() {
            self.pending = Some(PendingSave {
                task: self.task.clone(),
                due: self.due.clone(),
                at: now + AUTO_SAVE_DELAY,
                failed: false,
            });
        }
        let p = self.pending.as_ref().unwrap();
        if p.failed {
            return AutoSaveAction::Idle;
        } // Retain the draft; retry on correction or explicit retry.
        if now >= p.at {
            AutoSaveAction::Save
        } else {
            AutoSaveAction::Wait(p.at - now)
        }
    }
}
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct TaskDraftRecovery {
    pub(super) task: Task,
    pub(super) original: Task,
    pub(super) due: String,
    pub(super) original_due: String,
}
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct TodoRecovery {
    pub(super) draft: Option<TaskDraftRecovery>,
    pub(super) quick_add: String,
    pub(super) quick_open: bool,
}
impl TodoRecovery {
    pub(super) fn restore(self) -> (Option<Draft>, String, bool) {
        let draft = self.draft.map(|d| {
            let mut next = Draft::new(d.original);
            next.task = d.task;
            next.due = d.due;
            next.original_due = d.original_due;
            next.calendar_month =
                month_start(due_date(&next.due).unwrap_or_else(|| Local::now().date_naive()));
            next
        });
        (draft, self.quick_add, self.quick_open)
    }
}
