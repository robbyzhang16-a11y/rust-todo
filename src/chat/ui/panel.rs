//! Chat pane orchestration, history toolbar and model configuration form.
use super::widgets::{chat_icon, Icon};
use crate::chat::{
    abbrev,
    config::{default_system_prompt, detect_codex, MAX_HISTORY_DAYS, SETTINGS_FILE},
    history::{now_seconds, session_date, session_title},
    ChatPanel,
};
use crate::theme::{action_button, chevron, quiet_button, MUTED, RED};
use eframe::egui::{self, Align, Context, Layout, RichText, TextEdit};
#[cfg(test)]
use eframe::egui::{Color32, Frame};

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
        self.poll_history_selection();
        self.history_toolbar(ui);
        ui.add_space(3.);
        self.show_composer(ui, ctx);
        self.dispatch_startup_send(ctx);
        self.show_transcript(ui, ctx);
    }

    fn history_toolbar(&mut self, ui: &mut egui::Ui) {
        let mut choice = None;
        let title = session_title(&self.log);
        let loading = self.history_loading();
        let enabled = !loading && !self.log_error;
        let selecting = self.history_selection_loading();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            ui.add_enabled_ui(enabled && !selecting, |ui| {
                egui::ComboBox::from_id_salt("chat-session-list")
                    .width((ui.available_width() - 106.).clamp(76., 255.))
                    .truncate()
                    .icon(chevron)
                    .selected_text(
                        RichText::new(if loading {
                            "新对话 · 历史加载中".into()
                        } else if selecting {
                            "正在加载所选会话…".into()
                        } else {
                            abbrev(&title, 24)
                        })
                        .size(12.5),
                    )
                    .show_ui(ui, |ui| {
                        ui.label(RichText::new("历史会话").size(11.).color(MUTED));
                        ui.selectable_label(
                            true,
                            format!("{} · {}", title, session_date(self.last_activity)),
                        )
                        .on_hover_text("当前会话");
                        if self.running_count() > 0 {
                            ui.label(format!("{} 个会话运行中", self.running_count()));
                        }
                        let mut sessions: Vec<_> = self.sessions.iter().collect();
                        sessions.sort_by_key(|s| std::cmp::Reverse(s.last_activity));
                        egui::ScrollArea::vertical()
                            .id_salt("saved-conversations")
                            .max_height(340.)
                            .show(ui, |ui| {
                                for session in sessions {
                                    let title = session_title(&session.log);
                                    let title = if self
                                        .drafts
                                        .get(&session.id)
                                        .is_some_and(|d| d.has_content())
                                    {
                                        format!("{title}（有草稿）")
                                    } else {
                                        title
                                    };
                                    let title =
                                        format!("{title}{}", self.session_indicator(session.id));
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
                let now = ui.input(|i| i.time);
                let copied = ui
                    .data(|d| d.get_temp::<f64>(egui::Id::new("chat-diagnostics-copied-until")))
                    .is_some_and(|until| until > now);
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(if copied { "已复制" } else { "错误日志" })
                                .color(MUTED)
                                .size(11.),
                        )
                        .frame(false),
                    )
                    .on_hover_text("一键复制脱敏错误日志")
                    .clicked()
                {
                    self.copy_diagnostics(ui.ctx());
                }
            });
        });
        if let Some(id) = choice {
            self.switch_to_async(id, ui.ctx());
        }
        if self.running_count() > 1 || self.background_runs.values().any(|r| !r.pending.is_empty())
        {
            ui.horizontal_wrapped(|ui| {
                let n = self.running_count();
                ui.label(RichText::new(format!("运行中 {n}")).size(11.).color(MUTED));
                let waiting: Vec<u64> = self
                    .background_runs
                    .iter()
                    .filter(|(_, r)| !r.pending.is_empty())
                    .map(|(id, _)| *id)
                    .collect();
                for id in waiting {
                    let title = self
                        .sessions
                        .iter()
                        .find(|s| s.id == id)
                        .map(|s| session_title(&s.log))
                        .unwrap_or("会话".into());
                    if ui
                        .add(quiet_button(&format!("{} · 待确认", abbrev(&title, 16))))
                        .clicked()
                    {
                        self.switch_to_parked(id);
                    }
                }
            });
        }
        crate::chat::run_diagnostics::render(ui, &self.run_diagnostics);
        ui.separator();
    }

    pub(super) fn copy_diagnostics(&self, ctx: &Context) {
        let log = crate::diagnostics::read_log(&self.dir);
        let text = if log.trim().is_empty() {
            if self.message.trim().is_empty() {
                "暂无错误日志。".to_owned()
            } else {
                crate::diagnostics::redact(&self.message, &[])
            }
        } else {
            crate::diagnostics::redact(&log, &[])
        };
        ctx.copy_text(text);
        let until = ctx.input(|i| i.time) + 2.;
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("chat-diagnostics-copied-until"), until));
        ctx.request_repaint_after(std::time::Duration::from_secs(2));
    }
    /// Unified settings category content. Returns true after save or cancel.
    pub fn settings_ui(&mut self, ui: &mut egui::Ui) -> bool {
        self.begin_settings();
        if self.any_busy() {
            ui.label(
                RichText::new("当前正在生成，请停止或等待完成后再修改 AI 配置。").color(MUTED),
            );
            return false;
        }
        ui.horizontal(|ui| {
            ui.label(if self.codex_connected() {
                "Codex 已连接"
            } else {
                "Codex 未启动"
            });
            if ui
                .add(quiet_button("重连 Codex"))
                .on_hover_text("关闭空闲的 Codex 进程；下一次发送重新读取本机配置，不会重放消息")
                .clicked()
            {
                self.codex_service.take();
            }
        });
        let draft = self.setting_draft.as_mut().unwrap();
        ui.label("Codex CLI 路径（留空自动检测）");
        ui.add(
            TextEdit::singleline(&mut draft.codex_path)
                .desired_width(f32::INFINITY)
                .hint_text("本机 codex.exe"),
        );
        if ui.button("自动查找").clicked() {
            draft.codex_path.clear();
        }
        if let Some(path) = detect_codex() {
            ui.label(
                RichText::new(format!("检测到 {}", path.display()))
                    .size(11.)
                    .color(MUTED),
            );
        } else {
            ui.label(
                RichText::new("未自动检测到 Codex CLI，可手动填写路径")
                    .size(11.)
                    .color(MUTED),
            );
        }
        ui.label("模型（可选，留空使用本机 Codex 配置）");
        super::composer_view::model_picker(ui, draft, &self.native_models);
        ui.checkbox(
            &mut draft.full_access,
            "Full Access（Codex 可执行本机命令和修改文件，不逐次确认）",
        );
        ui.label(RichText::new("默认确认模式：Codex 沙箱及审批通过 App 展示；Todo / Note / Project 写入仍需确认。Full Access 权限比旧版更广，请按需开启。").size(11.).color(MUTED));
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
        ui.label(RichText::new("模型服务、登录、MCP 和 Skill 由本机 Codex 配置管理；App 不读取/保存 API Key。旧模型配置原文件保留。过期记录仅清理 App 会话索引，不删除本机 Codex 其他会话。").size(12.).color(MUTED));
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
            match draft.save(&self.dir.join(SETTINGS_FILE)) {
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

#[cfg(test)]
mod toolbar_tests {
    use super::*;
    use eframe::egui::{Rect, Vec2};

    fn text_position(shape: &egui::Shape, needle: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == needle => {
                Some(t.pos + t.galley.rect.size() * 0.5)
            }
            egui::Shape::Vec(v) => v.iter().find_map(|s| text_position(s, needle)),
            _ => None,
        }
    }

    #[test]
    fn transcript_and_composer_follow_the_full_available_width() {
        let dir = tempfile::tempdir().unwrap();
        let mut panel = ChatPanel::load(dir.path().to_path_buf());
        panel.log.lines.push(crate::chat::history::ChatLine {
            role: "assistant".into(),
            text: "full-width reply probe".into(),
            references: vec![],
            trace: None,
        });
        for scale in [1., 1.5] {
            for width in [360., 1000., 1600.] {
                let ctx = Context::default();
                crate::theme::configure(&ctx);
                let frame = |panel: &mut ChatPanel| {
                    let mut raw = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            Vec2::new(width, 860.),
                        )),
                        ..Default::default()
                    };
                    raw.viewports
                        .get_mut(&egui::ViewportId::ROOT)
                        .unwrap()
                        .native_pixels_per_point = Some(scale);
                    ctx.run(raw, |ctx| {
                        egui::CentralPanel::default()
                            .show(ctx, |ui| {
                                panel.show_content(ui, ctx);
                            })
                            .inner
                    })
                };
                frame(&mut panel);
                let out = frame(&mut panel);
                let reply = out
                    .shapes
                    .iter()
                    .find_map(|s| text_position(&s.shape, "full-width reply probe"))
                    .unwrap();
                assert!(reply.x < 120., "assistant anchored to left edge: {reply:?}");
                fn find_composer(shape: &egui::Shape) -> Option<Rect> {
                    match shape {
                        egui::Shape::Rect(r)
                            if r.stroke.color == Color32::from_rgb(215, 218, 222) =>
                        {
                            Some(r.rect)
                        }
                        egui::Shape::Vec(v) => v.iter().find_map(find_composer),
                        _ => None,
                    }
                }
                let composer = out
                    .shapes
                    .iter()
                    .find_map(|s| find_composer(&s.shape))
                    .unwrap();
                assert!(
                    composer.left() < 20. && composer.right() > width - 25.,
                    "composer must fill pane: {composer:?}, {width}"
                );
                assert!(composer.right() <= width + 1.);
            }
        }
    }

    #[test]
    fn diagnostics_toolbar_click_copies_only_redacted_log() {
        let dir = tempfile::tempdir().unwrap();
        let mut panel = ChatPanel::load(dir.path().to_path_buf());
        crate::diagnostics::record_error(
            dir.path(),
            "模型请求",
            "HTTP 500 Authorization: Bearer private-key-fixture",
            &["private-key-fixture"],
        );
        let ctx = Context::default();
        crate::theme::configure(&ctx);
        let frame = |panel: &mut ChatPanel, events: Vec<egui::Event>| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1360., 860.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| panel.show(ctx),
            )
        };
        frame(&mut panel, vec![]);
        let out = frame(&mut panel, vec![]);
        let pos = out
            .shapes
            .iter()
            .find_map(|s| text_position(&s.shape, "错误日志"))
            .expect("diagnostics toolbar");
        let mut copied = None;
        for pressed in [true, false] {
            let out = frame(
                &mut panel,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            copied = copied.or_else(|| {
                out.platform_output
                    .commands
                    .into_iter()
                    .find_map(|c| match c {
                        egui::OutputCommand::CopyText(text) => Some(text),
                        _ => None,
                    })
            });
        }
        let copied = copied.expect("one-click clipboard command");
        assert!(copied.contains("HTTP 500"));
        assert!(!copied.contains("private-key-fixture"));
    }
}
