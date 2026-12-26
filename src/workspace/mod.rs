//! Global right workspace and application settings. Local Bash is invoked
//! only on explicit user interaction, never exposed to the AI tool bridge.
mod config;
#[cfg(test)]
mod tests;
mod ui;

use crate::{
    chat::ChatPanel,
    terminal::{detect_bash, TerminalPanel},
};
use config::GeneralSettings;
use eframe::egui::Context;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum RightTab {
    #[default]
    Ai,
    Bash,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Category {
    #[default]
    General,
    Ai,
}
#[derive(Default)]
pub struct RightWorkspace {
    tab: RightTab,
    terminal: TerminalPanel,
    settings: GeneralSettings,
    config_path: PathBuf,
    draft: Option<GeneralSettings>,
    settings_visible: bool,
    category: Category,
    error: String,
    detected: String,
    expanded: bool,
    resize_request: Option<bool>,
    last_width: f32,
    normal_width: Option<f32>,
    ai_extensions: bool,
    recovery_written: bool,
    pub(crate) backup: crate::backup::BackupUi,
}
impl RightWorkspace {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("settings.json");
        let (settings, error) = match GeneralSettings::load(&path) {
            Ok(s) => (s, String::new()),
            Err(e) => (GeneralSettings::default(), e),
        };
        let draft = crate::storage::take_update_draft::<GeneralSettings>(
            &dir.join("general-update-draft.json"),
        );
        Self {
            settings,
            config_path: path,
            error,
            detected: detect_bash().unwrap_or_default(),
            settings_visible: draft.is_some(),
            draft,
            ..Self::default()
        }
    }
    pub fn open_ai(&mut self, chat: &mut ChatPanel) {
        self.tab = RightTab::Ai;
        chat.visible = true;
    }
    pub fn run_selection(&mut self, command: String, chat: &mut ChatPanel, ctx: &Context) {
        self.tab = RightTab::Bash;
        chat.visible = true;
        let path = self.effective_bash();
        self.terminal.execute(&command, &path, ctx);
        ctx.request_repaint();
    }
    fn effective_bash(&self) -> String {
        if self.settings.bash_path.trim().is_empty() {
            self.detected.clone()
        } else {
            self.settings.bash_path.trim().to_owned()
        }
    }
    fn begin_settings(&mut self, chat: &mut ChatPanel, category: Category) {
        if !self.settings_visible {
            if self.draft.is_none() {
                self.draft = Some(self.settings.clone());
            }
            chat.begin_settings();
        }
        self.category = category;
        if category == Category::Ai {
            self.ai_extensions = false;
        }
        self.settings_visible = true;
    }
    pub fn open_settings(&mut self, chat: &mut ChatPanel) {
        if !self.settings_visible {
            self.begin_settings(chat, Category::General);
        }
    }
    pub fn close_settings(&mut self, chat: &mut ChatPanel) {
        self.settings_visible = false;
        self.backup.cancel_preview();
        self.draft = None;
        chat.close_settings();
    }
    pub fn settings_is_open(&self) -> bool {
        self.settings_visible
    }
    pub fn prepare_update_restart(&mut self) -> bool {
        if let Some(draft) = self.draft.as_ref().filter(|d| **d != self.settings) {
            let path = self.config_path.with_file_name("general-update-draft.json");
            if let Err(error) = crate::storage::save_update_draft(&path, draft) {
                self.error = format!("升级前保存设置草稿失败：{error}");
                return false;
            }
            self.recovery_written = true;
        }
        true
    }
    pub fn cancel_update_restart(&mut self) {
        if self.recovery_written {
            let _ = fs::remove_file(self.config_path.with_file_name("general-update-draft.json"));
            self.recovery_written = false;
        }
    }
    pub fn stop_for_update(&mut self) {
        self.terminal.stop_for_update();
    }
    pub(crate) fn footer_status(&self, chat: &ChatPanel) -> (String, bool) {
        match self.tab {
            RightTab::Ai => chat.footer_status(),
            RightTab::Bash => (
                format!(
                    "Bash · {}",
                    if self.terminal.is_connected() {
                        "已连接"
                    } else {
                        "未连接"
                    }
                ),
                false,
            ),
        }
    }
    pub(crate) fn restore_width(&mut self) {
        if self.expanded || self.resize_request == Some(true) {
            self.resize_request = Some(false);
        }
    }
    pub fn is_expanded(&self) -> bool {
        self.expanded
    }
}
