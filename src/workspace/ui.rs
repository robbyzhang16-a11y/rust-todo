//! Side panel and main settings page presentation.
use super::{detect_bash, Category, RightTab, RightWorkspace};
use crate::chat::ChatPanel;
use crate::theme::{action_button, chip, heading, quiet_button, BLUE, MUTED, RED, TEXT};
use eframe::egui::{self, Align, Color32, Context, Frame, Layout, RichText, TextEdit};

impl RightWorkspace {
    pub fn show(&mut self, ctx: &Context, chat: &mut ChatPanel) {
        self.expanded = false;
        if chat.take_settings_request() {
            self.begin_settings(chat, Category::Ai);
        }
        if !chat.visible {
            return;
        }
        let w = ctx.available_rect().width().max(1.);
        // Leave only the draggable seam at maximum width so the panel can be restored.
        let max = if self.settings_visible {
            (w - 480.).max(1.)
        } else {
            (w - 6.).max(1.)
        };
        let min = max.min(300.);
        let path = self.effective_bash();
        egui::SidePanel::right("right-workspace")
            .default_width((w * 0.36).clamp(310., 470.).min(max))
            .min_width(min)
            .max_width(max)
            .resizable(true)
            .frame(
                Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(egui::Margin::symmetric(14, 10)),
            )
            .show_separator_line(true)
            .show(ctx, |ui| {
                self.expanded =
                    ui.max_rect().width() >= w - 28. || w - ui.max_rect().width() < 200.;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.;
                    let ai_label = if chat.has_pending_approval() {
                        "AI 待确认"
                    } else {
                        "AI Chat"
                    };
                    if chip(ui, ai_label, 86., self.tab == RightTab::Ai, 29.).clicked() {
                        self.tab = RightTab::Ai;
                    }
                    if chip(ui, "Bash", 65., self.tab == RightTab::Bash, 29.).clicked() {
                        self.tab = RightTab::Bash;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(quiet_button("×"))
                            .on_hover_text("收起右侧面板")
                            .clicked()
                        {
                            chat.visible = false;
                        }
                    });
                });
                ui.separator();
                match self.tab {
                    RightTab::Ai => chat.show_content(ui, ctx),
                    RightTab::Bash => self.terminal.show(ui, ctx, &path),
                }
            });
    }
    /// Settings occupy the same main content area as Todo / Note / Project.
    pub fn settings_page(&mut self, ctx: &Context, chat: &mut ChatPanel) {
        if !self.settings_visible {
            return;
        }
        let mut done = false;
        egui::CentralPanel::default().frame(Frame::new().fill(Color32::WHITE).inner_margin(egui::Margin::symmetric(24,20))).show(ctx,|ui|{
                ui.horizontal(|ui|{
                    ui.label(RichText::new("设置").font(heading(22.)).color(TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                        if ui.add(quiet_button("返回")).clicked(){done=true;}
                    });
                });
                ui.add_space(10.);
                ui.horizontal(|ui|{
                    if chip(ui,"通用",88.,self.category==Category::General,30.).clicked(){self.category=Category::General;}
                    if chip(ui,"AI",88.,self.category==Category::Ai,30.).clicked(){self.category=Category::Ai;}
                });
                ui.separator();ui.add_space(12.);
                egui::ScrollArea::vertical().id_salt("main-settings-scroll").show(ui,|ui|match self.category{
                    Category::General=>{
                        ui.label(RichText::new("Bash").font(heading(15.)).color(TEXT));
                        ui.label(RichText::new("可执行文件路径（留空时自动查找）").color(MUTED));
                        let draft=self.draft.get_or_insert_with(||self.settings.clone());
                        ui.add(TextEdit::singleline(&mut draft.bash_path).desired_width(f32::INFINITY).hint_text("自动检测，例如 C:\\Program Files\\Git\\bin\\bash.exe"));
                        ui.horizontal(|ui|{
                            if ui.button("自动查找").clicked(){self.detected=detect_bash().unwrap_or_default();draft.bash_path.clear();}
                            if self.detected.is_empty(){ui.label(RichText::new("未检测到 Bash，请填写路径").size(12.).color(RED));}
                            else{ui.label(RichText::new("已检测到 Bash").size(12.).color(BLUE));}
                        });
                        if !self.detected.is_empty(){ui.label(RichText::new(&self.detected).size(12.).color(MUTED));}
                        ui.label(RichText::new("新路径将在下次打开 Bash 会话时生效；不会自动运行命令。").size(12.).color(MUTED));
                        if !self.error.is_empty(){ui.label(RichText::new(&self.error).color(RED));}
                        ui.add_space(12.);
                        ui.horizontal(|ui|{
                            if ui.button("取消").clicked(){*draft=self.settings.clone();}
                            if ui.add(action_button("保存设置")).clicked(){
                                let mut next=draft.clone();
                                next.bash_path=next.bash_path.trim().to_owned();
                                match next.save(&self.config_path){
                                    Ok(())=>{self.settings=next;*draft=self.settings.clone();self.error.clear();}
                                    Err(e)=>self.error=format!("保存失败：{e}"),
                                }
                            }
                        });
                        ui.add_space(18.);
                        self.backup.show(ui, chat.any_busy());
                    }
                    Category::Ai=>{
                        ui.horizontal(|ui|{
                            if chip(ui,"模型与会话",106.,!self.ai_extensions,28.).clicked(){self.ai_extensions=false;}
                            if chip(ui,"MCP / Skill",106.,self.ai_extensions,28.).clicked(){self.ai_extensions=true;}
                        });
                        ui.separator();
                        if self.ai_extensions{
                            if chat.busy(){ui.label(RichText::new("当前 AI 会话使用发送时的 Codex 配置；配置变化会在下次发送生效。").color(MUTED));}
                            ui.heading("复用本机 Codex"); ui.label("MCP、Skill、插件、模型服务及登录均由 Codex CLI 原生管理。Rust Todo 不再独立读取或管理这些配置。配置变更在下次对话启动时生效。");
                        }else{let _=chat.settings_ui(ui);}
                    }
                });
            });
        if done {
            self.close_settings(chat);
        }
    }
}
