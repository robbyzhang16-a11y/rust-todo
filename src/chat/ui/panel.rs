//! Chat pane orchestration, history toolbar and model configuration form.
use super::widgets::{chat_icon, flat_menu, Icon};
use crate::chat::{
    abbrev,
    config::{default_system_prompt, detect_codex, MAX_HISTORY_DAYS, SETTINGS_FILE},
    history::{now_seconds, session_date, session_title},
    ChatPanel,
};
use crate::theme::{action_button, quiet_button, MUTED, RED};
use crate::theme::{BG, BLUE, LINE, TEXT};
use eframe::egui::{
    self, Align, Align2, Color32, Context, FontId, Frame, Layout, Rect, RichText, Sense, Stroke,
    TextEdit, Vec2,
};

/// Styled tab with independent click/close regions. Status remains accessible
/// as tooltip text and visually distinct even in a very narrow pane.
fn tab_width(ui: &egui::Ui, title: &str) -> f32 {
    (ui.painter()
        .layout_no_wrap(abbrev(title, 18), FontId::proportional(12.5), TEXT)
        .size()
        .x
        + 40.)
        .clamp(104., 164.)
}
fn session_tab(
    ui: &mut egui::Ui,
    id: u64,
    title: &str,
    selected: bool,
    color: Color32,
    status: &str,
    enabled: bool,
    closable: bool,
    reveal: bool,
) -> (bool, bool) {
    ui.push_id(id, |ui| {
        let width = tab_width(ui, title);
        let (r, _) = ui.allocate_exact_size(Vec2::new(width, 28.), Sense::hover());
        let close_rect = Rect::from_min_max(egui::pos2(r.right() - 22., r.top()), r.right_bottom());
        let body = if closable {
            Rect::from_min_max(r.min, egui::pos2(close_rect.left(), r.bottom()))
        } else {
            r
        };
        let tab = ui.interact(
            body,
            ui.id().with("tab"),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let p = ui.painter();
        let fill = if selected {
            Color32::from_rgb(230, 239, 249)
        } else if tab.hovered() {
            Color32::from_rgb(239, 239, 237)
        } else {
            BG
        };
        p.rect_filled(r, 5., fill);
        p.rect_stroke(
            r,
            5.,
            Stroke::new(
                1_f32,
                if selected {
                    Color32::from_rgb(205, 222, 239)
                } else {
                    LINE
                },
            ),
            egui::StrokeKind::Inside,
        );
        p.circle_filled(r.left_center() + Vec2::new(12., 0.), 3.5, color);
        let text = Rect::from_min_max(
            r.min + Vec2::new(21., 0.),
            egui::pos2(body.right() - 3., r.bottom()),
        );
        p.with_clip_rect(text).text(
            text.left_center(),
            Align2::LEFT_CENTER,
            abbrev(title, 18),
            if selected {
                crate::theme::heading(12.5)
            } else {
                FontId::proportional(12.5)
            },
            if selected { BLUE } else { MUTED },
        );
        if reveal {
            tab.scroll_to_me(Some(Align::Center));
        }
        let clicked = tab.on_hover_text(format!("{title} · {status}")).clicked();
        let closed = if closable {
            let response = ui.interact(
                close_rect,
                ui.id().with("close"),
                if enabled {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            let color = if response.hovered() {
                TEXT
            } else if selected {
                BLUE
            } else {
                MUTED
            };
            let c = close_rect.center();
            let st = Stroke::new(1.25_f32, color);
            p.line_segment([c - Vec2::splat(3.5), c + Vec2::splat(3.5)], st);
            p.line_segment([c + Vec2::new(-3.5, 3.5), c + Vec2::new(3.5, -3.5)], st);
            response
                .on_hover_text("关闭标签（保留历史与草稿）")
                .clicked()
        } else {
            false
        };
        (clicked, closed)
    })
    .inner
}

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
            .show(ctx, |ui| {
                self.show_more_menu(ui);
                self.show_content(ui, ctx);
            });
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
        let title = session_title(&self.log);
        let loading = self.history_loading();
        let selecting = self.history_selection_loading();
        let enabled = !loading && !selecting && !self.log_error;
        let active = self.active_id;
        // UI-only open tabs. Closing a tab never deletes Chat history, and
        // active native workers remain visible even if another tab is selected.
        let key = egui::Id::new("chat-open-session-tabs");
        let mut tabs = ui.data(|d| d.get_temp::<Vec<u64>>(key)).unwrap_or_default();
        let closing_key = key.with("closing");
        let reveal_key = key.with("last-active");
        let reveal = ui.data(|d| d.get_temp::<u64>(reveal_key)) != Some(active);
        let mut closing = ui.data(|d| d.get_temp::<u64>(closing_key));
        if let Some(old) = closing.filter(|old| *old != active) {
            tabs.retain(|id| *id != old);
            closing = None;
        }
        tabs.retain(|id| *id == active || self.sessions.iter().any(|s| s.id == *id));
        if !tabs.contains(&active) {
            tabs.push(active);
        }
        for id in self.background_runs.keys() {
            if !tabs.contains(id) {
                tabs.push(*id);
            }
        }
        // Limit idle UI tabs without compromising active workers/history.
        if tabs.len() > 32 {
            let excess = tabs.len() - 32;
            let mut removed = 0;
            tabs.retain(|id| {
                if removed < excess && *id != active && !self.background_runs.contains_key(id) {
                    removed += 1;
                    false
                } else {
                    true
                }
            });
        }
        let mut choice = None;
        let mut close = None;
        let mut new = false;
        let available = ui.available_width();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.;
            // Allocate explicit space for controls so the scrollable tab strip
            // cannot push the plus/history dropdown outside a narrow pane.
            let control_width = 66.;
            let natural_width = tabs
                .iter()
                .map(|id| {
                    if *id == active {
                        tab_width(ui, &title)
                    } else {
                        self.sessions
                            .iter()
                            .find(|s| s.id == *id)
                            .map(|s| tab_width(ui, &session_title(&s.log)))
                            .unwrap_or(104.)
                    }
                })
                .sum::<f32>()
                + 4. * tabs.len().saturating_sub(1) as f32
                + 2.;
            let strip_width = natural_width.min((available - control_width).max(30.));
            ui.allocate_ui_with_layout(
                Vec2::new(strip_width, 30.),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_width(strip_width);
                    egui::ScrollArea::horizontal()
                        .id_salt("conversation-tabs")
                        .max_width(strip_width)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.;
                                for id in &tabs {
                                    let selected = *id == active;
                                    let session = self.sessions.iter().find(|s| s.id == *id);
                                    let tab_title = if selected {
                                        title.clone()
                                    } else {
                                        session
                                            .map(|s| session_title(&s.log))
                                            .unwrap_or_else(|| "新对话".into())
                                    };
                                    let is_busy = if selected {
                                        self.busy()
                                    } else {
                                        self.background_runs.get(id).is_some_and(|r| r.busy())
                                    };
                                    let waiting = if selected {
                                        self.has_pending_approval()
                                    } else {
                                        self.background_runs.get(id).is_some_and(|r| {
                                            r.pending.iter().any(|req| !req.reply.is_closed())
                                        })
                                    };
                                    let needs_attention = if selected {
                                        !self.message.is_empty()
                                    } else {
                                        self.session_indicator(*id) == " · 需查看"
                                    };
                                    let (color, status) = if waiting {
                                        (Color32::from_rgb(193, 142, 54), "等待确认")
                                    } else if is_busy {
                                        (BLUE, "运行中")
                                    } else if needs_attention {
                                        (RED, "需查看")
                                    } else {
                                        (Color32::from_rgb(158, 156, 151), "空闲")
                                    };
                                    let (tab_clicked, closed) = session_tab(
                                        ui,
                                        *id,
                                        &tab_title,
                                        selected,
                                        color,
                                        status,
                                        enabled,
                                        !is_busy,
                                        reveal && selected,
                                    );
                                    if tab_clicked && !selected {
                                        choice = Some(*id);
                                    }
                                    if closed {
                                        close = Some(*id);
                                    }
                                }
                            });
                        });
                },
            );
            if chat_icon(ui, Icon::Plus, enabled, "新对话").clicked() {
                new = true;
            }
            ui.add_enabled_ui(enabled, |ui| {
                let menu = flat_menu(ui, RichText::new("  ").size(16.), |ui| {
                    ui.set_max_width(340.);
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
                                let mut label = session_title(&session.log);
                                if self
                                    .drafts
                                    .get(&session.id)
                                    .is_some_and(|d| d.has_content())
                                {
                                    label.push_str("（有草稿）");
                                }
                                label.push_str(self.session_indicator(session.id));
                                if ui
                                    .selectable_label(
                                        false,
                                        format!(
                                            "{} · {}",
                                            label,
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
                });
                #[cfg(test)]
                ui.data_mut(|d| {
                    d.insert_temp(
                        egui::Id::new("history-dropdown-test-rect"),
                        menu.response.rect,
                    )
                });
                let c = menu.response.rect.center();
                ui.painter().line_segment(
                    [c + Vec2::new(-4., -2.), c + Vec2::new(0., 2.)],
                    Stroke::new(1.2_f32, MUTED),
                );
                ui.painter().line_segment(
                    [c + Vec2::new(0., 2.), c + Vec2::new(4., -2.)],
                    Stroke::new(1.2_f32, MUTED),
                );
                menu.response.on_hover_text("查看和切换历史会话");
            });
        });
        if let Some(id) = close {
            if id == active {
                closing = Some(id);
                if let Some(next) = tabs.iter().rev().copied().find(|id| *id != active) {
                    choice = Some(next);
                } else {
                    new = true;
                }
            } else {
                tabs.retain(|tab| *tab != id);
            }
        }
        if new {
            self.new_session();
        } else if let Some(id) = choice {
            self.switch_to_async(id, ui.ctx());
        }
        if selecting {
            ui.label(
                RichText::new(if selecting {
                    "正在加载所选会话…"
                } else {
                    "后台加载历史会话"
                })
                .color(MUTED)
                .size(10.5),
            );
        }
        if let Some(old) = closing.filter(|old| *old != self.active_id) {
            tabs.retain(|id| *id != old);
            closing = None;
        }
        ui.data_mut(|d| {
            d.insert_temp(key, tabs);
            d.insert_temp(reveal_key, active);
            if let Some(old) = closing {
                d.insert_temp(closing_key, old);
            } else {
                d.remove::<u64>(closing_key);
            }
        });
        ui.separator();
    }

    /// Used by the shared AI/Bash dock header; no duplicate action row.
    pub(crate) fn show_more_menu(&mut self, ui: &mut egui::Ui) {
        flat_menu(ui, RichText::new("···").size(18.).color(MUTED), |ui| {
            let now = ui.input(|i| i.time);
            let copied = ui
                .data(|d| d.get_temp::<f64>(egui::Id::new("chat-diagnostics-copied-until")))
                .is_some_and(|until| until > now);
            if ui
                .button(if copied {
                    "错误日志（已复制）"
                } else {
                    "错误日志"
                })
                .on_hover_text("一键复制脱敏错误日志")
                .clicked()
            {
                self.copy_diagnostics(ui.ctx());
                ui.close_menu();
            }
            crate::chat::run_diagnostics::render(ui, &self.run_diagnostics);
        })
        .response
        .on_hover_text("更多 AI 操作");
    }

    pub(crate) fn footer_status(&self) -> (String, bool) {
        let error = self.log_error || !self.message.is_empty();
        let status = if error {
            "需查看"
        } else if self.codex_connected() {
            "Codex 已连接"
        } else {
            "Codex 未连接"
        };
        (
            format!("AI Chat · {} 个会话运行中 · {status}", self.running_count()),
            error,
        )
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
    fn parallel_session_tabs_switch_to_original_pending_run_without_replay() {
        let dir = tempfile::tempdir().unwrap();
        let mut panel = ChatPanel::load(dir.path().to_path_buf());
        let ctx = Context::default();
        crate::theme::configure(&ctx);
        let frame = |panel: &mut ChatPanel, events: Vec<egui::Event>| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(950., 720.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| panel.show_content(ui, ctx));
                },
            )
        };
        let first = panel.active_id;
        panel.log.lines.push(crate::chat::history::ChatLine {
            role: "user".into(),
            text: "Alpha tab".into(),
            references: vec![],
            trace: None,
        });
        let (_tx, rx) = std::sync::mpsc::channel();
        panel.rx = Some(rx);
        let (reply, mut answer) = tokio::sync::oneshot::channel();
        panel.pending.push_back(crate::chat::agent::ToolRequest {
            op: crate::chat::agent::ToolOp::ApproveNative {
                description: "fixture request".into(),
            },
            reply,
        });
        frame(&mut panel, vec![]);
        panel.new_session();
        let second = panel.active_id;
        assert_ne!(first, second);
        assert!(panel.background_runs.contains_key(&first));
        panel.log.lines.push(crate::chat::history::ChatLine {
            role: "user".into(),
            text: "Beta tab".into(),
            references: vec![],
            trace: None,
        });
        frame(&mut panel, vec![]);
        let out = frame(&mut panel, vec![]);
        // Both names may also appear in transcript; Alpha's only visible shape
        // is its inactive tab in this session.
        let pos = out
            .shapes
            .iter()
            .find_map(|s| text_position(&s.shape, "Alpha tab"))
            .expect("background conversation tab");
        fn has_amber(shape: &egui::Shape) -> bool {
            match shape {
                egui::Shape::Circle(c) => c.fill == Color32::from_rgb(193, 142, 54),
                egui::Shape::Vec(v) => v.iter().any(has_amber),
                _ => false,
            }
        }
        assert!(out.shapes.iter().any(|s| has_amber(&s.shape)));
        for pressed in [true, false] {
            frame(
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
        }
        frame(&mut panel, vec![]);
        assert_eq!(panel.active_id, first);
        assert!(panel.busy() && panel.has_pending_approval());
        assert_eq!(panel.pending.len(), 1);
        assert!(matches!(
            answer.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));
        assert!(panel.sessions.iter().any(|s| s.id == second));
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
        let more = out
            .shapes
            .iter()
            .find_map(|s| text_position(&s.shape, "···"))
            .expect("more menu");
        for pressed in [true, false] {
            frame(
                &mut panel,
                vec![
                    egui::Event::PointerMoved(more),
                    egui::Event::PointerButton {
                        pos: more,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        let out = frame(&mut panel, vec![]);
        let pos = out
            .shapes
            .iter()
            .find_map(|s| text_position(&s.shape, "错误日志"))
            .expect("error log menu action");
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
