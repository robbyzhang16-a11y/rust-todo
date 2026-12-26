//! Side panel and main settings page presentation.
use super::{detect_bash, Category, RightTab, RightWorkspace};
use crate::chat::ChatPanel;
use crate::theme::{action_button, chip, heading, quiet_button, BLUE, MUTED, RED, TEXT};
use eframe::egui::{self, Align, Color32, Context, Frame, Layout, RichText, TextEdit};

impl RightWorkspace {
    pub fn show(&mut self, ctx: &Context, chat: &mut ChatPanel) {
        let was_expanded = self.expanded;
        self.expanded = false;
        if chat.take_settings_request() {
            if was_expanded {
                self.resize_request = Some(false);
            }
            self.begin_settings(chat, Category::Ai);
        }
        if !chat.visible {
            self.expanded = false;
            return;
        }
        let available = ctx.available_rect();
        let w = available.width().max(1.);
        // Preserve the normal dock width independently from the maximized
        // width. At maximum a small seam remains draggable.
        let max = if self.settings_visible {
            (w - 480.).max(1.)
        } else {
            (w - 6.).max(1.)
        };
        let min = max.min(300.);
        let default = (w * 0.36).clamp(310., 470.).min(max);
        let id = egui::Id::new("right-workspace");
        let resize = self.resize_request.take().or_else(|| {
            (was_expanded
                && !self.settings_visible
                && (w - self.last_width).abs() > 3.
                && !ctx.input(|i| i.pointer.any_down()))
            .then_some(true)
        });
        self.last_width = w;
        if let Some(expand) = resize {
            let width = if expand && !self.settings_visible {
                max
            } else {
                self.normal_width.unwrap_or(default).clamp(min, max)
            };
            // PanelState's public field uses egui's persisted state; updating
            // it before layout retains the normal drag interaction.
            let rect = egui::Rect::from_min_max(
                egui::pos2(available.right() - width, available.top()),
                available.max,
            );
            ctx.data_mut(|d| d.insert_persisted(id, egui::containers::panel::PanelState { rect }));
        }
        let path = self.effective_bash();
        let mut toggle_expand = false;
        let panel = egui::SidePanel::right("right-workspace")
            .default_width(default)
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
                let content_w = ui.max_rect().width() + 28.;
                let is_full = !self.settings_visible && w - content_w < 245.;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.;
                    let ai_label = if chat.has_pending_approval() {
                        "AI 待确认"
                    } else {
                        "AI Chat"
                    };
                    if chip(ui, ai_label, 94., self.tab == RightTab::Ai, 30.).clicked() {
                        self.tab = RightTab::Ai;
                    }
                    if chip(ui, "Bash", 65., self.tab == RightTab::Bash, 30.).clicked() {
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
                        if dock_expand_button(ui, is_full, !self.settings_visible).clicked() {
                            toggle_expand = true;
                        }
                        if self.tab == RightTab::Ai {
                            chat.show_more_menu(ui);
                        }
                    });
                });
                ui.separator();
                match self.tab {
                    RightTab::Ai => chat.show_content(ui, ctx),
                    RightTab::Bash => self.terminal.show(ui, ctx, &path),
                }
            });
        let remaining = w - panel.response.rect.width();
        self.expanded = !self.settings_visible && remaining < 245.;
        if !self.expanded && !self.settings_visible && resize != Some(true) {
            self.normal_width = Some(panel.response.rect.width().clamp(min, max));
        }
        if toggle_expand {
            self.resize_request = Some(!self.expanded);
            ctx.request_repaint();
        } else if self.expanded && remaining > 10. && !ctx.input(|i| i.pointer.any_down()) {
            self.resize_request = Some(true);
            ctx.request_repaint();
        }
        if was_expanded != self.expanded {
            ctx.request_repaint();
        }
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

fn dock_expand_button(ui: &mut egui::Ui, full: bool, enabled: bool) -> egui::Response {
    use eframe::egui::{Color32, Stroke, Vec2};
    let (r, response) = ui.allocate_exact_size(
        Vec2::splat(28.),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let p = ui.painter();
    if enabled && response.hovered() {
        p.rect_filled(r, 5., crate::theme::HOVER);
    }
    let stroke = Stroke::new(
        1.5_f32,
        if enabled {
            MUTED
        } else {
            Color32::from_gray(190)
        },
    );
    let c = r.center();
    for (sx, sy) in [(-1., -1.), (1., -1.), (-1., 1.), (1., 1.)] {
        let corner = if full { 3. } else { 7. };
        let reach = if full { 7. } else { 3. };
        p.line_segment(
            [
                c + Vec2::new(sx * reach, sy * corner),
                c + Vec2::new(sx * corner, sy * corner),
            ],
            stroke,
        );
        p.line_segment(
            [
                c + Vec2::new(sx * corner, sy * corner),
                c + Vec2::new(sx * corner, sy * reach),
            ],
            stroke,
        );
    }
    response.on_hover_text(if full {
        "恢复分栏宽度"
    } else {
        "展开至整个工作区"
    })
}
