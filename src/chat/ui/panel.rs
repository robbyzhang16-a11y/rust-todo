//! Chat toolbar, history, composer and model configuration form.
use super::input::{chat_input, recall_input};
use super::markdown::render_markdown;
use super::widgets::{
    chat_icon, legacy_tool_trace, paint_note_icon, reference_label, reference_tooltip, task_card,
    tool_details, tool_row, user_bubble, Icon,
};
use crate::chat::{
    abbrev,
    config::{default_system_prompt, MAX_HISTORY_DAYS},
    history::{now_seconds, session_date, session_title, ChatReference},
    ChatPanel,
};
use crate::theme::{
    action_button, chevron, heading, quiet_button, BG, BLUE, LINE, MUTED, RED, SELECT_ROW, TEXT,
};
use eframe::egui::{
    self, Align, Color32, Context, Frame, Layout, RichText, Sense, Stroke, TextEdit, Vec2,
};
impl ChatPanel {
    // Standalone wrapper retained for widget tests. The app owns the unified right panel.
    #[cfg(test)]
    pub fn show(&mut self, ctx: &Context) {
        if !self.visible {
            return;
        }
        let w = ctx.available_rect().width();
        let max = (w - 540.).clamp(280., 650.);
        let min = 280_f32.min(max);
        egui::SidePanel::right("ai-chat")
            .default_width((w * 0.36).clamp(310., 470.).min(max))
            .min_width(min)
            .max_width(max)
            .resizable(true)
            .frame(
                Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(egui::Margin::symmetric(16, 10)),
            )
            .show(ctx, |ui| self.show_content(ui, ctx));
    }
    pub fn show_content(&mut self, ui: &mut egui::Ui, ctx: &Context) {
        // History is independent of model configuration and keeps separate conversations.
        let mut choice = None;
        ui.horizontal(|ui| {
            let title = session_title(&self.log);
            let enabled = !self.busy() && !self.log_error;
            ui.add_enabled_ui(enabled, |ui| {
                egui::ComboBox::from_id_salt("chat-session-list")
                    .width((ui.available_width() - 45.).clamp(100., 260.))
                    .truncate()
                    .icon(chevron)
                    .selected_text(RichText::new(abbrev(&title, 24)).size(13.))
                    .show_ui(ui, |ui| {
                        ui.label(RichText::new("历史会话").size(11.).color(MUTED));
                        ui.selectable_label(
                            true,
                            format!("{} · {}", title, session_date(self.last_activity)),
                        )
                        .on_hover_text("当前会话");
                        let mut sessions: Vec<_> = self.sessions.iter().collect();
                        sessions.sort_by_key(|s| std::cmp::Reverse(s.last_activity));
                        egui::ScrollArea::vertical()
                            .id_salt("saved-conversations")
                            .max_height(340.)
                            .show(ui, |ui| {
                                for session in sessions {
                                    let title = session_title(&session.log);
                                    if ui
                                        .selectable_label(
                                            false,
                                            format!(
                                                "{} · {}",
                                                title,
                                                session_date(session.last_activity)
                                            ),
                                        )
                                        .clicked()
                                    {
                                        choice = Some(session.id);
                                        ui.close_menu();
                                    }
                                }
                            });
                    })
                    .response
                    .on_hover_text("查看和切换历史会话");
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if chat_icon(ui, Icon::Plus, enabled, "新对话").clicked() {
                    self.new_session();
                }
            });
        });
        if let Some(id) = choice {
            self.switch_to(id);
        }
        ui.separator();
        // Lay the composer out first, at the bottom, so chat history never displaces it.
        egui::TopBottomPanel::bottom("chat-composer").resizable(false).frame(Frame::new().fill(Color32::WHITE).inner_margin(egui::Margin::symmetric(0,4))).show_inside(ui,|ui|{
                if let Some(req)=self.pending.front(){
                    let detail=req.op.details();
                    Frame::new().fill(BG).stroke(Stroke::new(1_f32,LINE)).corner_radius(6).inner_margin(8).show(ui,|ui|{
                        ui.label(RichText::new("确认操作").font(heading(13.)).color(TEXT));
                        egui::ScrollArea::vertical().id_salt("tool-confirm").max_height(85.).show(ui,|ui|{ui.label(&detail);});
                        ui.horizontal(|ui|{
                            if ui.button("拒绝").clicked(){if let Some(r)=self.pending.pop_front(){r.finish(Err("用户拒绝本次写操作".into()));}}
                            if ui.add(action_button("确认执行")).clicked(){if let Some(r)=self.pending.pop_front(){self.ready.push(r);}}
                        });
                    });
                }
                if !self.message.is_empty(){egui::ScrollArea::vertical().id_salt("chat-errors").max_height(70.).show(ui,|ui|{ui.label(RichText::new(&self.message).size(12.).color(RED));});}
                if self.busy(){ui.label(RichText::new(&self.status).size(11.).color(MUTED));}
                ui.add_space(4.);
                Frame::new().fill(Color32::WHITE).stroke(Stroke::new(1_f32,Color32::from_rgb(218,217,213))).corner_radius(10).inner_margin(10).show(ui,|ui|{
                    ui.set_min_width(ui.available_width());
                    if !self.references.is_empty(){
                        let mut remove=None;
                        egui::ScrollArea::vertical().id_salt("composer-refs").max_height(75.).auto_shrink([false,true]).show(ui,|ui|{
                            ui.horizontal_wrapped(|ui|{
                                ui.spacing_mut().item_spacing=egui::vec2(4.,4.);
                                for (index,reference) in self.references.iter().enumerate(){
                                    ui.push_id(index,|ui|{
                                        Frame::new().fill(SELECT_ROW).corner_radius(4).inner_margin(egui::Margin::symmetric(5,2)).show(ui,|ui|{
                                            ui.horizontal(|ui|{
                                                match reference{ChatReference::Note(_)=>paint_note_icon(ui,BLUE),ChatReference::Project(_)=>{
                                                    let (r,_)=ui.allocate_exact_size(Vec2::new(14.,13.),Sense::hover());
                                                    let p=ui.painter();let a=r.left_top();let stroke=Stroke::new(1_f32,BLUE);
                                                    p.add(egui::Shape::closed_line([(0.,2.),(5.,2.),(7.,4.),(14.,4.),(14.,12.),(0.,12.)].into_iter().map(|(x,y)|a+Vec2::new(x,y)).collect(),stroke));
                                                }}
                                                ui.label(RichText::new(reference_label(reference)).size(12.).color(BLUE)).on_hover_text(reference_tooltip(reference));
                                                if chat_icon(ui,Icon::CloseSmall,true,"移除引用").clicked(){remove=Some(index);}
                                            });
                                        });
                                    });
                                }
                            });
                        });
                        if let Some(index)=remove{self.references.remove(index);}
                    }
                    let enabled=!self.busy();
                    if enabled {
                        let messages=self.recalled_messages();
                        recall_input(ui,&mut self.input,&mut self.recall,&messages,self.input_ime);
                    }
                    let send_key=chat_input(ui,&mut self.input,enabled,&mut self.input_ime,&mut self.focus_input,!self.references.is_empty());
                    ui.separator();
                    let mut send=false;
                    ui.horizontal(|ui|{
                        ui.spacing_mut().item_spacing.x=8.;
                        let model=if self.settings.model.trim().is_empty(){"未配置模型"}else{&self.settings.model};
                        let model_width=(ui.available_width()-120.).clamp(40.,155.);
                        let model_label=ui.allocate_ui_with_layout(Vec2::new(model_width,20.),Layout::left_to_right(Align::Center),|ui|{
                            ui.add(egui::Label::new(RichText::new(model).size(12.).color(MUTED)).truncate().sense(Sense::click()))
                        }).inner.on_hover_text(format!("{model} · 统一设置"));
                        if model_label.clicked()&&!self.busy(){self.settings_request=true;}
                        ui.label(RichText::new(if self.settings.full_access{"Full Access"}else{"确认模式"}).size(12.).color(MUTED)).on_hover_text("适用于 Todo / Note / Project 和已启用的 MCP 工具；可在统一设置修改");
                        ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                            if self.busy(){if chat_icon(ui,Icon::Stop,true,"停止生成").clicked(){self.cancel_run();}}
                            else{send=chat_icon(ui,Icon::Send,!self.input.trim().is_empty()||!self.references.is_empty(),"发送（Enter）").clicked();}
                        });
                    });
                    if send||send_key{self.send(ctx);}
                });
            });
        let mut edit_index = None;
        let mut edit_cancel = false;
        let mut edit_submit = false;
        egui::ScrollArea::vertical()
            .id_salt(("chat-history", self.active_id))
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .max_height(ui.available_height())
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 4.;
                if self.log.lines.is_empty() {
                    ui.add_space(16.);
                    ui.label(
                        RichText::new("有什么可以帮你？")
                            .font(heading(15.))
                            .color(TEXT),
                    );
                    ui.label(
                        RichText::new("查询任务、整理笔记，或直接提问。")
                            .size(12.)
                            .color(MUTED),
                    );
                }
                let mut cards = vec![];
                for (index, line) in self.log.lines.iter().enumerate() {
                    if line.role == "user" {
                        cards.clear();
                        ui.add_space(9.);
                        if let Some(edit) = self.editing.as_mut().filter(|e| e.index == index) {
                            Frame::new()
                                .fill(SELECT_ROW)
                                .corner_radius(8)
                                .inner_margin(8)
                                .show(ui, |ui| {
                                    ui.label(RichText::new("编辑消息").size(12.).color(BLUE));
                                    ui.add(
                                        TextEdit::multiline(&mut edit.text)
                                            .desired_width(f32::INFINITY)
                                            .desired_rows(3),
                                    );
                                    for reference in &line.references {
                                        ui.label(
                                            RichText::new(reference_label(reference))
                                                .size(11.)
                                                .color(BLUE),
                                        )
                                        .on_hover_text(reference_tooltip(reference));
                                    }
                                    ui.label(
                                        RichText::new(
                                            "重新生成将替换此后的对话；已执行的操作不会撤销。",
                                        )
                                        .size(11.)
                                        .color(MUTED),
                                    );
                                    ui.horizontal(|ui| {
                                        edit_cancel = ui.add(quiet_button("取消")).clicked();
                                        edit_submit = ui
                                            .add_enabled(
                                                !edit.text.trim().is_empty()
                                                    || !line.references.is_empty(),
                                                action_button("重新生成"),
                                            )
                                            .clicked();
                                    });
                                });
                        } else {
                            user_bubble(ui, line);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add_enabled(
                                        !self.busy() && !self.log_error,
                                        quiet_button("编辑"),
                                    )
                                    .on_hover_text("编辑这条消息并重新生成")
                                    .clicked()
                                {
                                    edit_index = Some(index);
                                }
                            });
                        }
                    } else if line.role == "tool" {
                        ui.add_space(5.);
                        if let Some(trace) = &line.trace {
                            let expanded = self.expanded_tools.contains(&index);
                            if tool_row(ui, trace, expanded, true).clicked() {
                                if expanded {
                                    self.expanded_tools.remove(&index);
                                } else {
                                    self.expanded_tools.insert(index);
                                }
                            }
                            if expanded {
                                tool_details(ui, index, trace);
                            }
                            if let Some(card) = &trace.task {
                                cards.push(card.clone());
                            }
                        } else {
                            let legacy = legacy_tool_trace(&line.text);
                            tool_row(ui, &legacy, false, false);
                        }
                    } else {
                        ui.add_space(8.);
                        ui.push_id(("chat-md", index), |ui| {
                            render_markdown(ui, &mut self.md_cache, &line.text)
                        });
                        for card in cards.drain(..) {
                            if task_card(ui, &card).clicked() {
                                self.open_task = Some(card.id);
                            }
                        }
                    }
                }
                if !self.streaming.is_empty() {
                    ui.add_space(8.);
                    ui.push_id("stream-md", |ui| {
                        render_markdown(ui, &mut self.md_cache, &self.streaming)
                    });
                }
                for card in cards.drain(..) {
                    if task_card(ui, &card).clicked() {
                        self.open_task = Some(card.id);
                    }
                }
            });
        if edit_cancel {
            self.editing = None;
        }
        if let Some(index) = edit_index {
            self.begin_edit(index);
        }
        if edit_submit {
            self.regenerate(ctx);
        }
    }
    /// Unified settings category content. Returns true after save or cancel.
    pub fn settings_ui(&mut self, ui: &mut egui::Ui) -> bool {
        self.begin_settings();
        if self.busy() {
            ui.label(
                RichText::new("当前正在生成，请停止或等待完成后再修改 AI 配置。").color(MUTED),
            );
            return false;
        }
        let draft = self.setting_draft.as_mut().unwrap();
        ui.label("Base URL（OpenAI Responses API）");
        ui.add(TextEdit::singleline(&mut draft.base_url).desired_width(f32::INFINITY));
        ui.label("API Key");
        ui.add(
            TextEdit::singleline(&mut draft.api_key)
                .password(true)
                .desired_width(f32::INFINITY),
        );
        ui.label("Model");
        ui.add(
            TextEdit::singleline(&mut draft.model)
                .desired_width(f32::INFINITY)
                .hint_text("填写支持 Responses API 的模型"),
        );
        ui.checkbox(
            &mut draft.full_access,
            "Full Access（默认开启，Todo / Note / Project 写入及已启用 MCP 调用无需确认）",
        );
        ui.label(RichText::new("关闭后任务／笔记／项目写入及外部 MCP 调用逐次确认；不启用 Codex 禁用的工具，也不授予 Bash 命令执行权限。").size(11.).color(MUTED));
        ui.label("系统提示语");
        egui::ScrollArea::vertical()
            .id_salt("system-prompt-scroll")
            .max_height(170.)
            .show(ui, |ui| {
                ui.add(
                    TextEdit::multiline(&mut draft.system_prompt)
                        .desired_width(f32::INFINITY)
                        .desired_rows(5)
                        .hint_text("输入给 AI 的系统提示语"),
                );
            });
        if ui.add(quiet_button("恢复默认提示语")).clicked() {
            draft.system_prompt = default_system_prompt();
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("会话保留");
            ui.add(egui::DragValue::new(&mut draft.history_days).range(1..=MAX_HISTORY_DAYS));
            ui.label("天");
        });
        ui.label(
            RichText::new("按最后对话时间自动清理过期历史；当前会话和未发送的输入不删除。")
                .size(11.)
                .color(MUTED),
        );
        ui.label(RichText::new("密钥仅存本机（Windows DPAPI）。发送时仅连接所配置的模型服务，工具读取的数据会随请求发送。").size(12.).color(MUTED));
        if draft.base_url.trim().starts_with("http://") {
            ui.label(RichText::new("HTTP 未加密，请仅用于可信本地／内网服务。").color(RED));
        }
        if let Some(e) = &self.settings_error {
            ui.label(RichText::new(e).color(RED));
        }
        let mut save = false;
        let mut cancel = false;
        ui.horizontal(|ui| {
            cancel = ui.button("取消").clicked();
            save = ui.add(action_button("保存设置")).clicked();
        });
        if save {
            match draft.save(&self.dir.join("ai-settings.json")) {
                Ok(()) => {
                    self.settings = draft.clone();
                    self.setting_draft = None;
                    self.settings_error = None;
                    self.settings_load_failed = false;
                    self.message.clear();
                    self.cleanup_history(now_seconds());
                    return true;
                }
                Err(e) => self.settings_error = Some(e),
            }
        } else if cancel {
            self.close_settings();
            return true;
        }
        false
    }
}
