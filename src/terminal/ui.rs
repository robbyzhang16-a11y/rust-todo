//! Terminal rendering, keyboard interaction, and screen geometry.
use super::TerminalPanel;
use crate::theme::{action_button, quiet_button, BG, LINE, MUTED, TEXT};
use eframe::egui::{self, Color32, Context, Frame, RichText, Stroke, TextEdit};
use portable_pty::PtySize;

const FONT_SIZE: f32 = 13.;

impl TerminalPanel {
    fn resize(&mut self, w: f32, h: f32, ui: &egui::Ui) {
        let font = egui::FontId::monospace(FONT_SIZE);
        let cell = ui.fonts(|f| f.glyph_width(&font, 'M')).max(6.);
        let row = ui.fonts(|f| f.row_height(&font)).max(14.);
        let next = PtySize {
            cols: ((w - 20.) / cell).floor().clamp(16., 200.) as u16,
            rows: ((h - 12.) / row).floor().clamp(4., 100.) as u16,
            pixel_width: w.max(0.).min(u16::MAX as f32) as u16,
            pixel_height: h.max(0.).min(u16::MAX as f32) as u16,
        };
        self.resize_to(next);
    }
    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &Context, bash_path: &str) {
        self.tick(ctx);
        let mut connect = false;
        let mut disconnect = false;
        let mut interrupt = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(if self.is_connected() {
                    "已连接"
                } else {
                    "未连接"
                })
                .size(12.)
                .color(if self.is_connected() {
                    Color32::from_rgb(52, 128, 85)
                } else {
                    MUTED
                }),
            );
            if self.is_connected() {
                interrupt = ui.add(quiet_button("中断 Ctrl+C")).clicked();
                disconnect = ui.add(quiet_button("断开")).clicked();
            } else {
                connect = ui.add(action_button("连接 Bash")).clicked();
            }
            if ui
                .add_enabled(!self.output.is_empty(), quiet_button("复制输出"))
                .clicked()
            {
                ctx.copy_text(self.output.clone());
            }
        });
        if connect {
            self.connect(bash_path, ctx);
        }
        if interrupt {
            self.interrupt();
        }
        if disconnect {
            self.disconnect();
        }
        if !self.notice.is_empty() {
            ui.label(RichText::new(&self.notice).size(12.).color(MUTED));
        }
        ui.add_space(5.);
        let output_h = (ui.available_height() - 106.).max(60.);
        let w = ui.available_width();
        self.resize(w, output_h, ui);
        Frame::new().fill(Color32::from_rgb(28,32,38)).corner_radius(5).inner_margin(8).show(ui,|ui|{
            ui.set_min_width((w-16.).max(10.));
            ui.set_max_width((w-16.).max(10.));
            egui::ScrollArea::both().id_salt("bash-screen").max_height((output_h-16.).max(44.)).min_scrolled_height((output_h-16.).max(44.)).auto_shrink([false,false]).stick_to_bottom(true).show(ui,|ui|{
                let text=if self.output.is_empty(){if self.is_connected(){"正在连接 Bash…"}else{"连接 Bash 后可输入命令。\n也可在笔记中选中文字，右键「在 Bash 中执行」。"}}else{&self.output};
                ui.add(egui::Label::new(RichText::new(text).monospace().size(FONT_SIZE).color(Color32::from_rgb(232,234,237))).wrap_mode(egui::TextWrapMode::Extend).selectable(true));
            });
        });
        ui.add_space(6.);
        let id = ui.make_persistent_id("bash-command");
        let focused = ui.memory(|m| m.has_focus(id));
        let mut send = false;
        let mut ime = self.input_ime;
        let mut ime_event = false;
        let enter=ui.input(|i|{
            for ev in &i.events{
                if focused{if let egui::Event::Ime(event)=ev{
                    ime_event=true;
                    match event{
                        egui::ImeEvent::Enabled=>ime=true,
                        egui::ImeEvent::Preedit(s)=>ime=!s.is_empty(),
                        egui::ImeEvent::Commit(_)|egui::ImeEvent::Disabled=>ime=false
                    }
                }}
            }
            i.events.iter().any(|ev|matches!(ev,egui::Event::Key{key:egui::Key::Enter,pressed:true,repeat:false,modifiers,..} if !modifiers.shift&&!modifiers.alt))
        });
        self.input_ime = focused && ime;
        if focused {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::C)) {
                self.interrupt();
            }
            if self.is_connected()
                && self.input.is_empty()
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::D))
            {
                self.send_bytes(vec![4], true);
            }
            if self.ready()
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp))
            {
                if !self.history.is_empty() {
                    let n = self
                        .history_pos
                        .unwrap_or(self.history.len())
                        .saturating_sub(1);
                    self.history_pos = Some(n);
                    self.input = self.history[n].clone();
                }
            }
            if self.ready()
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown))
            {
                if let Some(n) = self.history_pos {
                    if n + 1 < self.history.len() {
                        self.history_pos = Some(n + 1);
                        self.input = self.history[n + 1].clone();
                    } else {
                        self.history_pos = None;
                        self.input.clear();
                    }
                }
            }
        }
        Frame::new()
            .fill(BG)
            .stroke(Stroke::new(1_f32, LINE))
            .inner_margin(egui::Margin::symmetric(8, 4))
            .corner_radius(5)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let edit = ui.add(
                        TextEdit::multiline(&mut self.input)
                            .id(id)
                            .return_key(egui::KeyboardShortcut::new(
                                egui::Modifiers::SHIFT,
                                egui::Key::Enter,
                            ))
                            .desired_rows(2)
                            .font(egui::FontId::monospace(FONT_SIZE))
                            .desired_width((ui.available_width() - 78.).max(32.))
                            .frame(false)
                            .text_color(TEXT)
                            .hint_text("输入命令或程序输入…"),
                    );
                    if self.focus_input {
                        edit.request_focus();
                        self.focus_input = false;
                    }
                    send = edit.has_focus() && enter && !ime && !ime_event;
                    send |= ui.add(action_button("执行")).clicked();
                });
            });
        if send {
            self.submit_manual(bash_path, ctx);
        }
        ui.label(
            RichText::new("Enter 执行 · Shift+Enter 换行 · Ctrl+C 中断 · ↑↓ 历史")
                .size(11.)
                .color(MUTED),
        );
    }
}
