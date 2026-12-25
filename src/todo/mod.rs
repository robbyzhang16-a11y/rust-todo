//! Todo feature facade. The application shell owns a single workspace,
//! not individual task editors, records, filters, or persistence paths.
mod agent;
mod editor;
mod model;
pub(crate) mod presentation;
mod service;
mod storage;
#[cfg(test)]
mod tests;
mod ui;
pub(crate) use agent::TaskCommand;
use editor::Draft;
pub(crate) use model::{Database, Priority, Status};
use model::{Sort, StatusFilter, View};
use std::path::PathBuf;
pub(crate) struct TodoWorkspace {
    db: Database,
    path: PathBuf,
    draft: Option<Draft>,
    view: View,
    status_filter: StatusFilter,
    priority_filter: Option<Priority>,
    sort: Sort,
    message: String,
    load_failed: bool,
    is_error: bool,
    confirm_delete: bool,
    preview: bool,
    quick_add: String,
    quick_open: bool,
    font_ok: bool,
    task_recovery_written: bool,
}
