//! Docked Chat composer with compact context, approval, status and steering controls.
use super::{
    chat_column,
    input::{chat_input_with_id, recall_input_with_id},
    widgets::{
        chat_icon, flat_menu, paint_attachment, paint_note_icon, reference_label,
        reference_tooltip, Icon,
    },
};
use crate::chat::{
    agent::ToolOp,
    config::{Settings, SETTINGS_FILE},
    history::ChatReference,
    metrics::NativeMetrics,
    native_interaction::{ModelChoice, NativeInput},
    ChatPanel,
};
use crate::theme::{
    action_button, heading, quiet_button, BG, BLUE, LINE, MUTED, RED, SELECT_ROW, TEXT,
};
use eframe::egui::{self, Align, Color32, Context, Frame, Layout, RichText, Sense, Stroke, Vec2};

/// Keep diagnostics small and wrap naturally with the resizable Chat column.
/// Exact native counts and the meaning of Skill evidence live in tooltips.
fn native_metrics_row(ui: &mut egui::Ui, metrics: &NativeMetrics, connected: bool) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(7., 2.);
        let color = if connected {
            Color32::from_rgb(91, 142, 108)
        } else {
            MUTED
        };
        let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.), Sense::hover());
        ui.painter().circle_filled(dot.center(), 3., color);
        ui.label(
            RichText::new(if connected { "已连接" } else { "未连接" })
                .size(10.5)
                .color(color),
        )
        .on_hover_text("Codex 后台连接状态。首次发送启动，断开后下一次显式发送才会重连。");
        ui.label(
            RichText::new(metrics.context_label())
                .size(10.5)
                .color(color),
        )
        .on_hover_text(format!(
            "{}\n\n{}\n{}\n\n{}\n{}",
            metrics.context_tooltip(),
            metrics.token_label(),
            metrics.token_tooltip(),
            metrics.skill_label(),
            metrics.skill_tooltip()
        ));
    });
}

/// Uses the exact list reported by native model/list; custom providers remain
/// editable even if their model catalogue is incomplete.
pub(super) fn model_picker(ui: &mut egui::Ui, settings: &mut Settings, models: &[ModelChoice]) {
    let model_before = settings.model.clone();
    let selected = if settings.model.is_empty() {
        "本机 Codex 默认 / 会话配置"
    } else {
        &settings.model
    };
    egui::ComboBox::from_id_salt("native-model")
        .selected_text(selected)
        .width(ui.available_width().min(330.))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut settings.model, String::new(), "使用本机 Codex 配置");
            for model in models {
                ui.selectable_value(
                    &mut settings.model,
                    model.model.clone(),
                    &model.display_name,
                )
                .on_hover_text(&model.description);
            }
        });
    if settings.model != model_before {
        settings.effort.clear();
    }
    ui.label(
        RichText::new("模型 ID（可手动配置）")
            .size(11.)
            .color(MUTED),
    );
    if ui.text_edit_singleline(&mut settings.model).changed() {
        settings.effort.clear();
    }
    let model = models.iter().find(|m| m.model == settings.model);
    let selected = if settings.effort.is_empty() {
        "使用 Codex 配置"
    } else {
        &settings.effort
    };
    egui::ComboBox::from_id_salt("native-effort")
        .selected_text(selected)
        .width(ui.available_width().min(330.))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut settings.effort, String::new(), "使用 Codex 配置");
            if let Some(model) = model {
                for effort in &model.supported_reasoning_efforts {
                    ui.selectable_value(
                        &mut settings.effort,
                        effort.reasoning_effort.clone(),
                        &effort.reasoning_effort,
                    )
                    .on_hover_text(&effort.description);
                }
            }
        });
    if model.is_none() {
        ui.label(
            RichText::new("推理强度（本机模型支持的原生值，可留空）")
                .size(11.)
                .color(MUTED),
        );
        ui.text_edit_singleline(&mut settings.effort);
    }
    if models.is_empty() {
        ui.label(
            RichText::new("尚未收到 Codex 模型列表；可在发送后查询或直接填写模型 ID。")
                .size(11.)
                .color(MUTED),
        );
    }
}

/// Compact composer control. Direct selections save only on a click; custom
/// text entry remains in the main settings view.
fn quick_model_picker(ui: &mut egui::Ui, candidate: &mut Settings, models: &[ModelChoice]) {
    ui.label(RichText::new("下一轮模型").strong().size(11.5));
    let before = candidate.model.clone();
    ui.selectable_value(&mut candidate.model, String::new(), "本机 / 会话默认");
    egui::ScrollArea::vertical()
        .id_salt("native-model-quick-list")
        .max_height(180.)
        .show(ui, |ui| {
            for model in models {
                ui.selectable_value(
                    &mut candidate.model,
                    model.model.clone(),
                    &model.display_name,
                )
                .on_hover_text(&model.description);
            }
        });
    if before != candidate.model {
        candidate.effort.clear();
    }
    if models.is_empty() {
        ui.label(
            RichText::new("Codex 尚未报告模型列表；可在设置中手动填写。")
                .size(11.)
                .color(MUTED),
        );
    }
}
fn quick_effort_picker(
    ui: &mut egui::Ui,
    candidate: &mut Settings,
    models: &[ModelChoice],
    observed: &str,
) {
    ui.label(RichText::new("下一轮推理强度").strong().size(11.5));
    ui.selectable_value(&mut candidate.effort, String::new(), "本机 / 会话默认");
    let id = if candidate.model.is_empty() {
        observed
    } else {
        &candidate.model
    };
    if let Some(model) = models.iter().find(|m| m.model == id) {
        for effort in &model.supported_reasoning_efforts {
            ui.selectable_value(
                &mut candidate.effort,
                effort.reasoning_effort.clone(),
                &effort.reasoning_effort,
            )
            .on_hover_text(&effort.description);
        }
    }
}

fn show_native_input(
    ui: &mut egui::Ui,
    input: &mut NativeInput,
) -> Option<Result<serde_json::Value, String>> {
    let mut action = None;
    Frame::new().fill(BG).stroke(Stroke::new(1_f32, LINE)).corner_radius(6).inner_margin(8).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(RichText::new("Codex 提问").font(heading(12.)).color(TEXT));
        ui.label(RichText::new("请选择或填写答案后提交；不会自动回答。").size(11.).color(MUTED));
        egui::ScrollArea::vertical().id_salt(("native-question", input.item_id.as_str())).max_height(220.).show(ui, |ui| {
            for q in &input.questions {
                ui.push_id(&q.id, |ui| {
                    ui.label(RichText::new(&q.header).strong());
                    ui.label(&q.question);
                    let draft = input.drafts.entry(q.id.clone()).or_default();
                    let options = q.options.as_deref().unwrap_or_default();
                    for (i,opt) in options.iter().enumerate() {
                        ui.radio_value(&mut draft.selected, Some(i), &opt.label).on_hover_text(&opt.description);
                    }
                    if options.is_empty() || q.is_other {
                        if !options.is_empty() {ui.radio_value(&mut draft.selected, None, "其他（自行填写）");}
                        if draft.selected.is_none() {
                            let mut edit=egui::TextEdit::singleline(&mut draft.other)
                                .password(q.is_secret)
                                .desired_width(ui.available_width()).show(ui);
                            if q.is_secret {
                                edit.state.clear_undoer();
                                edit.state.store(ui.ctx(), edit.response.id);
                            }
                        }
                        if q.is_secret { ui.label(RichText::new("输入会被遮盖；仅向 Codex 提交，应用不记录答案；Codex 的会话与日志仍由 Codex 自主管理。").size(10.5).color(MUTED)); }
                    }
                    ui.separator();
                });
            }
        });
        ui.horizontal(|ui| {
            if ui.button("取消").clicked() { action = Some(Err("用户取消提问".into())); }
            if ui.add_enabled(input.can_submit(),action_button("提交答案")).clicked() {
                action=input.response().map(Ok);
            }
        });
    });
    action
}

impl ChatPanel {
    pub(super) fn show_composer(&mut self, ui: &mut egui::Ui, ctx: &Context) {
        // Allocate the bottom dock first; history scrolls without moving the controls.
        egui::TopBottomPanel::bottom(egui::Id::new(("chat-composer",self.active_id)))
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(egui::Margin::symmetric(0, 4)),
            )
            .show_inside(ui, |ui| {
                chat_column(ui, |ui| {
                    self.show_approval(ui);
                    self.show_error(ui);
                    if self.history_loading() {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                RichText::new(if self.startup_send.is_some() {
                                    "历史加载完成后发送；修改输入将取消排队"
                                } else {
                                    "后台读取历史会话，可以先输入消息"
                                })
                                .size(11.)
                                .color(MUTED),
                            );
                        });
                    }
                    let busy = self.busy();
                    if busy {
                        ui.horizontal_wrapped(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(10.), Sense::hover());
                            ui.painter().circle_filled(r.center(), 3., BLUE);
                            let status = if self.status.is_empty() {
                                "正在生成…"
                            } else {
                                &self.status
                            };
                            ui.label(RichText::new(status).size(11.5).color(MUTED));
                            let queued = self.queued_message_count();
                            if queued > 0 {
                                ui.label(
                                    RichText::new(format!("{queued} 条追加消息"))
                                        .size(11.)
                                        .color(BLUE),
                                );
                            }
                        });
                        ui.add_space(2.);
                    }
                    Frame::new()
                        .fill(Color32::WHITE)
                        .stroke(Stroke::new(1_f32, Color32::from_rgb(215, 218, 222)))
                        .corner_radius(9)
                        .inner_margin(egui::Margin::symmetric(9, 7))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            self.show_references(ui);
                            let send_key = egui::ScrollArea::vertical()
                                .id_salt("chat-composer-input-scroll")
                                .max_height(138.)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    let messages = self.recalled_messages();
                                    let input_id=egui::Id::new(("ai-chat-message",self.active_id));
                                    recall_input_with_id(
                                        ui,
                                        &mut self.input,
                                        &mut self.recall,
                                        &messages,
                                        self.input_ime,
                                        input_id,
                                    );
                                    chat_input_with_id(
                                        ui,
                                        &mut self.input,
                                        true,
                                        &mut self.input_ime,
                                        &mut self.focus_input,
                                        !self.references.is_empty(),
                                        input_id,
                                    )
                                })
                                .inner;
                            ui.add_space(2.);
                            ui.separator();
                            let unknown=NativeMetrics::default();
                            let observed=if self.metrics.matches(self.log.native_thread.as_deref()) {&self.metrics}else{&unknown};
                            let native_model=observed.model.clone();
                            let native_effort=observed.effort_label();
                            let native_effort_tip=observed.effort_tooltip();
                            let mut send=false;
                            ui.horizontal(|ui|{
                                ui.spacing_mut().item_spacing.x=3.;
                                let buttons_width=if busy{65.}else{32.};
                                let width=(ui.available_width()-buttons_width-4.).max(36.);
                                ui.allocate_ui_with_layout(Vec2::new(width,30.),Layout::left_to_right(Align::Center),|ui|{
                                    ui.set_width(width);
                                    ui.horizontal_wrapped(|ui|{
                                        ui.spacing_mut().item_spacing=Vec2::new(3.,2.);
                                        let native=native_model.as_deref();
                                        let recorded_model=(!self.log.model.is_empty()&&self.log.native_thread.is_some()).then_some(self.log.model.as_str());
                                        let model=native.or(recorded_model).unwrap_or_else(||if self.settings.model.trim().is_empty(){"默认模型"}else{&self.settings.model});
                                        let model_source=if native.is_some(){"Codex 原生报告模型"}else if recorded_model.is_some(){"会话上次记录模型"}else{"应用配置（等待 Codex 报告）"};
                                        let permission=if self.run_full_access.unwrap_or(self.settings.full_access){"Full Access"}else{"确认模式"};
                                        let mut candidate=self.settings.clone();
                                        let model_label=if candidate.model.is_empty(){model}else{&candidate.model};
                                        let compact=width<300.;
                                        let attachment=flat_menu(ui,RichText::new("   ").size(14.),|ui|{
                                            ui.label("添加引用");
                                            ui.label("在笔记或项目中选中内容，右键添加到 AI，或按 Ctrl+Q。");
                                            if !self.references.is_empty(){ui.label(format!("已添加 {} 项引用",self.references.len()));}
                                        }).response;
                                        paint_attachment(ui,attachment.rect);
                                        attachment.on_hover_text("添加笔记 / 项目引用的方法");
                                        let model_text=crate::chat::abbrev(model_label,if compact{10}else{22});
                                        ui.add_enabled_ui(!busy,|ui|{
                                            flat_menu(ui,RichText::new(model_text).size(11.5).color(MUTED),|ui|{
                                                ui.set_max_width(360.);
                                                ui.label(format!("当前：{model} · {model_source}"));
                                                quick_model_picker(ui,&mut candidate,&self.native_models);
                                                if ui.button("更多设置…").clicked(){self.settings_request=true;ui.close_menu();}
                                            }).response.on_hover_text(format!("当前：{model} · {model_source}（切换下一轮模型）"));
                                            let effort_label=if candidate.effort.is_empty(){native_effort.strip_prefix("推理 ").unwrap_or(&native_effort).to_owned()}else{crate::chat::abbrev(&candidate.effort,7)};
                                            flat_menu(ui,RichText::new(effort_label).size(11.5).color(MUTED),|ui|{
                                                quick_effort_picker(ui,&mut candidate,&self.native_models,model);
                                                if ui.button("更多设置…").clicked(){self.settings_request=true;ui.close_menu();}
                                            }).response.on_hover_text(format!("{}\n点击切换下一轮推理强度",native_effort_tip));
                                        });
                                        if candidate!=self.settings && !busy{
                                            match candidate.save(&self.dir.join(SETTINGS_FILE)){Ok(())=>self.settings=candidate,Err(e)=>self.message=format!("模型配置保存失败：{e}")}
                                        }
                                        flat_menu(ui,RichText::new(permission).size(11.5).color(MUTED),|ui|{
                                            ui.label(if permission=="Full Access"{"Codex 可执行命令与修改文件，无逐次确认。"}else{"按 Codex 沙箱和审批策略确认。"});
                                            if ui.add_enabled(!self.any_busy(),quiet_button("权限设置…")).clicked(){self.settings_request=true;ui.close_menu();}
                                        }).response.on_hover_text("原生 Codex 权限；在设置中修改");
                                    });
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                                    let can_send=!self.input.trim().is_empty()||!self.references.is_empty();
                                    send=chat_icon(ui,Icon::Send,can_send,if busy{"追加消息（Enter）"}else{"发送（Enter）"}).clicked();
                                    if busy&&chat_icon(ui,Icon::Stop,true,"停止当前会话生成").clicked(){self.cancel_run();}
                                });
                            });
                            if send||send_key{self.send(ctx);}
                        });
                    // Status belongs below the composer border, independent of
                    // the keyboard input and session actions.
                    let unknown=NativeMetrics::default();
                    let observed=if self.metrics.matches(self.log.native_thread.as_deref()){&self.metrics}else{&unknown};
                    let (first,elapsed)=self.run_diagnostics.compact_timing();
                    let timing=format!("{first} · {elapsed}");
                    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(),20.),Layout::left_to_right(Align::Center),|ui|{
                        let timing_width=ui.painter().layout_no_wrap(timing.clone(),egui::FontId::proportional(10.5),MUTED).size().x;
                        let status_width=(ui.available_width()-timing_width-10.).max(80.);
                        ui.allocate_ui_with_layout(Vec2::new(status_width,16.),Layout::left_to_right(Align::Center),|ui|{
                            native_metrics_row(ui,observed,self.codex_connected());
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                            ui.add(egui::Label::new(RichText::new(timing).size(10.5).color(MUTED)).truncate())
                                .on_hover_text("观测到的 Codex 首文本和本轮总耗时，包含工具与调度时间。");
                        });
                    });
                    if self.busy(){ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));}
                });
            });
    }

    fn show_approval(&mut self, ui: &mut egui::Ui) {
        while self.pending.front().is_some_and(|r| r.reply.is_closed()) {
            self.pending.pop_front();
        }
        let Some(req) = self.pending.front_mut() else {
            return;
        };
        if let ToolOp::NativeInput { input } = &mut req.op {
            let action = show_native_input(ui, input);
            if let Some(answer) = action {
                if let Some(req) = self.pending.pop_front() {
                    req.finish(answer);
                }
            }
            ui.add_space(4.);
            return;
        }
        let detail = req.op.details();
        Frame::new()
            .fill(BG)
            .stroke(Stroke::new(1_f32, LINE))
            .corner_radius(6)
            .inner_margin(7)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new("确认操作").font(heading(12.)).color(TEXT));
                egui::ScrollArea::vertical()
                    .id_salt("tool-confirm")
                    .max_height(85.)
                    .show(ui, |ui| {
                        ui.label(&detail);
                    });
                ui.horizontal(|ui| {
                    if ui.button("拒绝").clicked() {
                        if let Some(r) = self.pending.pop_front() {
                            r.finish(Err("用户拒绝本次写操作".into()));
                        }
                    }
                    if ui.add(action_button("确认执行")).clicked() {
                        if let Some(r) = self.pending.pop_front() {
                            self.ready.push(r);
                        }
                    }
                });
            });
        ui.add_space(4.);
    }

    fn show_error(&self, ui: &mut egui::Ui) {
        if self.message.is_empty() {
            return;
        }
        Frame::new()
            .fill(Color32::from_rgb(252, 245, 243))
            .stroke(Stroke::new(1_f32, Color32::from_rgb(237, 218, 211)))
            .corner_radius(6)
            .inner_margin(7)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("发生错误").size(11.5).color(RED).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("复制错误日志").size(11.).color(RED),
                                )
                                .frame(false),
                            )
                            .clicked()
                        {
                            self.copy_diagnostics(ui.ctx());
                        }
                    });
                });
                egui::ScrollArea::vertical()
                    .id_salt("chat-errors")
                    .max_height(82.)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(&self.message).size(12.).color(RED))
                                .wrap()
                                .selectable(true),
                        );
                    });
            });
        ui.add_space(4.);
    }

    fn show_references(&mut self, ui: &mut egui::Ui) {
        if self.references.is_empty() {
            return;
        }
        let mut remove = None;
        egui::ScrollArea::vertical()
            .id_salt("composer-refs")
            .max_height(72.)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4., 3.);
                    for (index, reference) in self.references.iter().enumerate() {
                        ui.push_id(index, |ui| {
                            Frame::new()
                                .fill(SELECT_ROW)
                                .corner_radius(5)
                                .inner_margin(egui::Margin::symmetric(5, 1))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        match reference {
                                            ChatReference::Note(_) => paint_note_icon(ui, BLUE),
                                            ChatReference::Project(_) => {
                                                let (r, _) = ui.allocate_exact_size(
                                                    Vec2::new(14., 13.),
                                                    Sense::hover(),
                                                );
                                                let p = ui.painter();
                                                let a = r.left_top();
                                                let stroke = Stroke::new(1_f32, BLUE);
                                                p.add(egui::Shape::closed_line(
                                                    [
                                                        (0., 2.),
                                                        (5., 2.),
                                                        (7., 4.),
                                                        (14., 4.),
                                                        (14., 12.),
                                                        (0., 12.),
                                                    ]
                                                    .into_iter()
                                                    .map(|(x, y)| a + Vec2::new(x, y))
                                                    .collect(),
                                                    stroke,
                                                ));
                                            }
                                        }
                                        ui.label(
                                            RichText::new(reference_label(reference))
                                                .size(11.5)
                                                .color(BLUE),
                                        )
                                        .on_hover_text(reference_tooltip(reference));
                                        if chat_icon(ui, Icon::CloseSmall, true, "移除引用")
                                            .clicked()
                                        {
                                            remove = Some(index);
                                        }
                                    });
                                });
                        });
                    }
                });
            });
        if let Some(index) = remove {
            self.references.remove(index);
        }
        ui.add_space(3.);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::metrics::MetricUpdate;
    use serde_json::json;

    fn collected_text(
        ctx: &Context,
        metrics: &NativeMetrics,
        connected: bool,
        width: f32,
    ) -> Vec<String> {
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(width, 200.),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .show(ctx, |ui| native_metrics_row(ui, metrics, connected));
            },
        );
        fn collect(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        for shape in &output.shapes {
            collect(&shape.shape, &mut out);
        }
        out
    }

    #[test]
    fn native_input_ui_renders_choices_and_masks_secret_without_auto_submit() {
        use crate::chat::native_interaction::AnswerDraft;
        let ctx = Context::default();
        crate::theme::configure(&ctx);
        let mut input=NativeInput::parse(&json!({"itemId":"test","questions":[
            {"id":"choice","header":"Choice","question":"Choose one","options":[{"label":"Red","description":"R"},{"label":"Blue","description":"B"}]},
            {"id":"secret","header":"Secret","question":"Secret field","isSecret":true}
        ]})).unwrap();
        input.drafts.insert(
            "choice".into(),
            AnswerDraft {
                selected: Some(1),
                ..Default::default()
            },
        );
        input.drafts.insert(
            "secret".into(),
            AnswerDraft {
                selected: None,
                other: "masked-secret-test".into(),
            },
        );
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(620., 420.),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    assert!(show_native_input(ui, &mut input).is_none());
                });
            },
        );
        fn collect(shape: &egui::Shape, text: &mut String) {
            match shape {
                egui::Shape::Text(t) => {
                    text.push_str(t.galley.text());
                    text.push(' ');
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, text)),
                _ => {}
            }
        }
        let mut painted = String::new();
        for shape in &output.shapes {
            collect(&shape.shape, &mut painted);
        }
        assert!(painted.contains("Red") && painted.contains("Blue"));
        assert!(painted.contains("Secret field"));
        assert!(!painted.contains("masked-secret-test"));
        assert!(input.can_submit());
    }

    #[test]
    fn native_metrics_row_renders_reported_values_without_guessing_missing_values() {
        let ctx = Context::default();
        crate::theme::configure(&ctx);
        let unknown = collected_text(&ctx, &NativeMetrics::default(), false, 275.0).join(" ");
        assert!(unknown.contains("未连接"));
        assert!(unknown.contains("上下文 —"));

        let mut metrics = NativeMetrics::default();
        assert!(metrics.apply(
            MetricUpdate::from_thread_response(&json!({
                "thread":{"id":"thread"},
                "model":"codex-model",
                "reasoningEffort":"high"
            }))
            .unwrap(),
            Some("thread")
        ));
        assert!(metrics.apply(MetricUpdate::from_notification("thread/tokenUsage/updated", &json!({
            "threadId":"thread",
            "turnId":"turn",
            "tokenUsage":{"total":{"totalTokens":54000},"last":{"totalTokens":32000},"modelContextWindow":128000}
        })).unwrap(), Some("thread")));
        let reported = collected_text(&ctx, &metrics, true, 520.0).join(" ");
        assert!(reported.contains("已连接"));
        assert!(reported.contains("上下文 25%"));
    }
}
