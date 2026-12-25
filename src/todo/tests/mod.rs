//! Regression tests for task domain, editing, UI and cross-feature integration.
use super::{
    editor::*,
    model::*,
    ui::{detail_widths, status_controls},
};
use crate::{
    app::{Module, TodoApp},
    chat::{ChatPanel, ToolOp},
    notes::NoteWorkspace,
    project::ProjectPanel,
    storage::AUTO_SAVE_DELAY,
    storage::{lock_instance, take_update_draft},
    theme::*,
    workspace::RightWorkspace,
};
use chrono::{Datelike, Local, NaiveDate, TimeZone};
use eframe::egui::{self, Context, Rect, Vec2};
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};
mod assignee_tests;
mod autosave_tests;
mod database_tests;
mod picker_tests;
mod screenshot_test;
mod visual_tests;
