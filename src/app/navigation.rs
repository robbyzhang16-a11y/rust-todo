//! Module navigation and left rail.
use super::TodoApp;
use crate::{theme::*, updater};
use eframe::egui::{
    self, Align, Align2, Color32, Context, FontId, Frame, Layout, Rect, RichText, Sense, Stroke,
    Vec2,
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Module {
    Todo,
    Note,
    Project,
}
const NAV_WIDTH: f32 = 132.;
impl TodoApp {
    pub(crate) fn switch_module(&mut self, module: Module) {
        if self.todo.deletion_pending() {
            return;
        }
        if module == self.module {
            if self.right.settings_is_open() {
                self.right.close_settings(&mut self.chat);
            }
            return;
        }
        let saved = match self.module {
            Module::Todo => self.todo.save_draft(),
            Module::Note => self.notes.can_leave(),
            Module::Project => self.project.can_leave(),
        };
        if saved {
            self.module = module;
            if self.right.settings_is_open() {
                self.right.close_settings(&mut self.chat);
            }
        }
    }
    pub(crate) fn navigation(&mut self, ctx: &Context) {
        let mut selected = None;
        egui::SidePanel::left("module-nav")
            .exact_width(NAV_WIDTH)
            .resizable(false)
            .show_separator_line(true)
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(10, 16)),
            )
            .show(ctx, |ui| {
                for (module, name) in [
                    (Module::Todo, "Todo"),
                    (Module::Note, "Note"),
                    (Module::Project, "Project"),
                ] {
                    let active = self.module == module && !self.right.settings_is_open();
                    let (r, response) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 38.), Sense::click());
                    let p = ui.painter();
                    if active || response.hovered() {
                        p.rect_filled(
                            r,
                            5.,
                            if active {
                                Color32::from_rgb(229, 239, 249)
                            } else {
                                HOVER
                            },
                        );
                    }
                    let fg = if active { BLUE } else { MUTED };
                    let c = r.left_center() + Vec2::new(17., 0.);
                    let stroke = Stroke::new(1.3_f32, fg);
                    if module != Module::Project {
                        p.rect_stroke(
                            Rect::from_center_size(c, Vec2::new(15., 16.)),
                            2.,
                            stroke,
                            egui::StrokeKind::Inside,
                        );
                    }
                    match module {
                        Module::Todo => {
                            p.line_segment(
                                [c + Vec2::new(-4., 0.), c + Vec2::new(-1., 3.)],
                                stroke,
                            );
                            p.line_segment(
                                [c + Vec2::new(-1., 3.), c + Vec2::new(4., -3.)],
                                stroke,
                            );
                        }
                        Module::Note => {
                            for y in [-4., 0., 4.] {
                                p.line_segment(
                                    [c + Vec2::new(-4., y), c + Vec2::new(4., y)],
                                    stroke,
                                );
                            }
                        }
                        Module::Project => {
                            p.add(egui::Shape::closed_line(
                                [
                                    (-8., -6.),
                                    (-2., -6.),
                                    (0., -3.),
                                    (8., -3.),
                                    (8., 7.),
                                    (-8., 7.),
                                ]
                                .into_iter()
                                .map(|(x, y)| c + Vec2::new(x, y))
                                .collect(),
                                stroke,
                            ));
                        }
                    }
                    p.text(
                        r.left_center() + Vec2::new(35., 0.),
                        Align2::LEFT_CENTER,
                        name,
                        if active {
                            heading(14.)
                        } else {
                            FontId::proportional(14.)
                        },
                        if active { BLUE } else { TEXT },
                    );
                    if response.clicked() {
                        selected = Some(module);
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    if chip(
                        ui,
                        "设置",
                        ui.available_width(),
                        self.right.settings_is_open(),
                        34.,
                    )
                    .clicked()
                    {
                        self.right.open_settings(&mut self.chat);
                    }
                    if chip(
                        ui,
                        "AI Chat / Bash",
                        ui.available_width(),
                        self.chat.visible,
                        34.,
                    )
                    .clicked()
                    {
                        self.chat.visible = !self.chat.visible;
                    }
                    if self.module != Module::Todo || self.right.settings_is_open() {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("v{}", updater::VERSION))
                                    .size(11.)
                                    .color(MUTED),
                            );
                        });
                        let label = if self.updates.error {
                            "更新失败 · 重试"
                        } else if self.updates.busy {
                            "正在更新…"
                        } else {
                            "检查更新"
                        };
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled(self.updates.can_check(), quiet_button(label))
                                .on_hover_text(&self.updates.status)
                                .clicked()
                            {
                                self.updates.start(ctx);
                            }
                            let _ = self.updates.restart_button(ui);
                        });
                    }
                });
            });
        if let Some(module) = selected {
            self.switch_module(module);
        }
    }
}
