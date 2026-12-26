//! Docked Chat composer with compact context, approval, status and steering controls.
use super::{
    chat_column,
    input::{chat_input, recall_input},
    widgets::{chat_icon, paint_note_icon, reference_label, reference_tooltip, Icon},
};
use crate::chat::{history::ChatReference, metrics::NativeMetrics, ChatPanel};
use crate::theme::{action_button, heading, BG, BLUE, LINE, MUTED, RED, SELECT_ROW, TEXT};
use eframe::egui::{self, Align, Color32, Context, Frame, Layout, RichText, Sense, Stroke, Vec2};

/// Keep diagnostics small and wrap naturally with the resizable Chat column.
/// Exact native counts and the meaning of Skill evidence live in tooltips.
fn native_metrics_row(ui: &mut egui::Ui, metrics: &NativeMetrics, connected: bool) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 2.0);
        let (connection, color) = if connected {
            ("Codex 已连接", BLUE)
        } else {
            ("Codex 未连接", MUTED)
        };
        ui.label(RichText::new(connection).size(10.5).color(color))
            .on_hover_text(
                "Codex 后台连接状态。首次发送时启动，后续复用；断开后下一次显式发送才会重连。",
            );
        for (label, tooltip) in [
            (metrics.effort_label(), metrics.effort_tooltip()),
            (metrics.token_label(), metrics.token_tooltip()),
            (metrics.context_label(), metrics.context_tooltip()),
            (metrics.skill_label(), metrics.skill_tooltip()),
        ] {
            ui.label(RichText::new(label).size(10.5).color(MUTED))
                .on_hover_text(tooltip);
        }
    });
}

impl ChatPanel {
    pub(super) fn show_composer(&mut self, ui: &mut egui::Ui, ctx: &Context) {
        // Allocate the bottom dock first; history scrolls without moving the controls.
        egui::TopBottomPanel::bottom("chat-composer")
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
                                    recall_input(
                                        ui,
                                        &mut self.input,
                                        &mut self.recall,
                                        &messages,
                                        self.input_ime,
                                    );
                                    chat_input(
                                        ui,
                                        &mut self.input,
                                        true,
                                        &mut self.input_ime,
                                        &mut self.focus_input,
                                        !self.references.is_empty(),
                                    )
                                })
                                .inner;
                            ui.add_space(2.);
                            ui.separator();
                            // Scope native metrics to the selected session.
                            // A persistent server may still be connected while
                            // the user is viewing another thread's history.
                            let unknown = NativeMetrics::default();
                            let observed =
                                if self.metrics.matches(self.log.native_thread.as_deref()) {
                                    &self.metrics
                                } else {
                                    &unknown
                                };
                            native_metrics_row(ui, observed, self.codex_connected());
                            let native_model = observed.model.clone();
                            let mut send = false;
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.;
                                let buttons_width = if busy { 62. } else { 30. };
                                let width = (ui.available_width() - buttons_width - 4.).max(40.);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(width, 28.),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        ui.set_width(width);
                                        let native = native_model.as_deref();
                                        let recorded_model = (!self.log.model.is_empty()
                                            && self.log.native_thread.is_some())
                                        .then_some(self.log.model.as_str());
                                        let model =
                                            native.or(recorded_model).unwrap_or_else(|| {
                                                if self.settings.model.trim().is_empty() {
                                                    "Codex · 默认模型"
                                                } else {
                                                    &self.settings.model
                                                }
                                            });
                                        let model_source = if native.is_some() {
                                            "Codex 原生报告模型"
                                        } else if recorded_model.is_some() {
                                            "会话上次记录模型"
                                        } else {
                                            "应用配置（等待 Codex 报告）"
                                        };
                                        let permission = if self.settings.full_access {
                                            "Full Access"
                                        } else {
                                            "确认模式"
                                        };
                                        let permission_width = ui
                                            .painter()
                                            .layout_no_wrap(
                                                permission.into(),
                                                egui::FontId::proportional(11.),
                                                MUTED,
                                            )
                                            .size()
                                            .x;
                                        let model_width =
                                            (ui.available_width() - permission_width - 7.)
                                                .max(18.)
                                                .min(210.);
                                        let label = ui
                                            .add_sized(
                                                Vec2::new(model_width, 20.),
                                                egui::Label::new(
                                                    RichText::new(model).size(11.5).color(MUTED),
                                                )
                                                .truncate()
                                                .sense(Sense::click()),
                                            )
                                            .on_hover_text(format!(
                                                "{model} · {model_source} · 统一设置"
                                            ));
                                        if label.clicked() && !busy {
                                            self.settings_request = true;
                                        }
                                        ui.label(RichText::new(permission).size(11.).color(MUTED))
                                            .on_hover_text(
                                                "Codex 沙箱、审批和应用工具权限；可在统一设置修改",
                                            );
                                    },
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let can_send = !self.input.trim().is_empty()
                                        || !self.references.is_empty();
                                    send = chat_icon(
                                        ui,
                                        Icon::Send,
                                        can_send,
                                        if busy {
                                            "追加消息（Enter）"
                                        } else {
                                            "发送（Enter）"
                                        },
                                    )
                                    .clicked();
                                    if busy && chat_icon(ui, Icon::Stop, true, "停止生成").clicked()
                                    {
                                        self.cancel_run();
                                    }
                                });
                            });
                            if send || send_key {
                                self.send(ctx);
                            }
                        });
                });
            });
    }

    fn show_approval(&mut self, ui: &mut egui::Ui) {
        let Some(req) = self.pending.front() else {
            return;
        };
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
    fn native_metrics_row_renders_reported_values_without_guessing_missing_values() {
        let ctx = Context::default();
        crate::theme::configure(&ctx);
        let unknown = collected_text(&ctx, &NativeMetrics::default(), false, 275.0).join(" ");
        assert!(unknown.contains("Codex 未连接"));
        assert!(unknown.contains("推理 —"));
        assert!(unknown.contains("Token —"));
        assert!(unknown.contains("上下文 —"));
        assert!(unknown.contains("Skill 未报告"));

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
        assert!(reported.contains("Codex 已连接"));
        assert!(reported.contains("推理 高"));
        assert!(reported.contains("Token 54.0k"));
        assert!(reported.contains("上下文 25%"));
        assert!(reported.contains("Skill 未报告"));
    }
}
