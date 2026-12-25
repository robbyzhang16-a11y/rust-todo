//! Read-only view of the configured MCP servers and local Skill catalog.
use super::config::{ExtensionSettings, Transport};
use super::skills::skill_catalog;
use crate::theme::{BLUE, MUTED, RED};
use eframe::egui::{self, RichText};
use std::path::{Path, PathBuf};

/// Read-only local Codex status: no duplicate editor or config file.
#[derive(Default)]
pub struct ExtensionPanel {
    settings: Option<ExtensionSettings>,
    error: String,
    scanned: Option<Vec<String>>,
}
impl ExtensionPanel {
    pub fn load(_dir: PathBuf) -> Self {
        Self::default()
    }
    fn refresh(&mut self) {
        match ExtensionSettings::load(Path::new(".")) {
            Ok(settings) => {
                self.settings = Some(settings);
                self.error.clear();
                self.scanned = None;
            }
            Err(e) => {
                self.settings = Some(ExtensionSettings::default());
                self.error = e;
                self.scanned = None;
            }
        }
    }
    pub fn show(&mut self, ui: &mut egui::Ui) {
        if self.settings.is_none() {
            self.refresh();
        }
        ui.heading("复用本机 Codex");
        ui.label(
            RichText::new(
                "只读使用本机 Codex 的用户级配置与已安装的 Skill，不创建或修改配置文件。",
            )
            .size(12.),
        );
        if ui.button("重新读取 Codex 配置").clicked() {
            self.refresh();
        }
        if !self.error.is_empty() {
            ui.label(RichText::new(&self.error).color(RED));
        }
        if let Some(settings) = &self.settings {
            if let Some(path) = &settings.source {
                ui.label(
                    RichText::new(path.display().to_string())
                        .color(MUTED)
                        .size(11.),
                );
            }
            for warning in &settings.warnings {
                ui.label(RichText::new(warning).color(MUTED).size(12.));
            }
            ui.separator();
            ui.heading("MCP 服务");
            if settings.servers.is_empty() {
                ui.label(RichText::new("未发现用户级 MCP 服务").color(MUTED));
            }
            for s in &settings.servers {
                ui.horizontal_wrapped(|ui| {
                    ui.label(&s.name);
                    ui.label(
                        RichText::new(if s.transport == Transport::Stdio {
                            "stdio"
                        } else {
                            "HTTP"
                        })
                        .size(11.)
                        .color(MUTED),
                    );
                    if let Some(issue) = &s.issue {
                        ui.label(RichText::new(issue).color(RED).size(12.));
                    } else if !s.enabled {
                        ui.label(RichText::new("已禁用").color(MUTED));
                    } else {
                        ui.label(RichText::new("已配置").color(BLUE));
                    }
                });
            }
            ui.label(RichText::new("MCP 调用遵循 AI 的 Full Access 设置：开启时无需逐次确认，关闭时每次确认。Codex 禁用的服务和工具始终不可调用。不读取 Codex 登录凭据、缓存 OAuth Token 或插件账户，不调用动态认证辅助命令。").size(12.).color(MUTED));
            ui.separator();
            ui.heading("Skill");
            for dir in &settings.skill_dirs {
                ui.label(RichText::new(dir).color(MUTED).size(11.));
            }
            if ui.button("查看已发现 Skill").clicked() {
                let list = skill_catalog(&settings.skill_dirs, &settings.disabled_skills);
                self.scanned = Some(list.keys().cloned().collect());
            }
            if let Some(list) = &self.scanned {
                ui.label(format!("已发现 {} 项", list.len()));
                for name in list {
                    ui.label(name);
                }
            }
            ui.label(
                RichText::new(
                    "Skill 按需加载，遵循 Codex 启用/禁用配置。不会自动运行 Skill 中的命令。",
                )
                .color(MUTED)
                .size(12.),
            );
        }
    }
}
