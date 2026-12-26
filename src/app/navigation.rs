//! Module navigation and left rail.
use super::TodoApp;
use crate::{theme::*, updater};
use eframe::egui::{
    self, Align, Align2, Color32, Context, FontId, Frame, Layout, Rect, RichText, Stroke, Vec2,
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Module {
    Todo,
    Note,
    Project,
}
const NAV_WIDTH: f32 = 142.;
const COMPACT_NAV_WIDTH: f32 = 58.;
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
        // Full-width Chat leaves a useful icon rail; manual preference is
        // maintained when the dock returns to its normal width.
        let auto_compact = self.right.is_expanded() && self.chat.visible;
        let compact = self.nav_compact || auto_compact;
        egui::SidePanel::left("module-nav")
            .exact_width(if compact {
                COMPACT_NAV_WIDTH
            } else {
                NAV_WIDTH
            })
            .resizable(false)
            .show_separator_line(true)
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(8, 12)),
            )
            .show(ctx, |ui| {
                let toggle = rail_button(ui, "收起导航", compact, false, RailIcon::Collapse);
                if toggle.clicked() {
                    if auto_compact {
                        self.right.restore_width();
                        self.nav_compact = false;
                    } else {
                        self.nav_compact = !self.nav_compact;
                    }
                    ctx.request_repaint();
                }
                toggle.on_hover_text(if auto_compact {
                    "恢复分栏并展开导航"
                } else if compact {
                    "展开导航"
                } else {
                    "折叠导航"
                });
                ui.add_space(10.);
                for (module, name, icon) in [
                    (Module::Todo, "Todo", RailIcon::Todo),
                    (Module::Note, "Note", RailIcon::Note),
                    (Module::Project, "Project", RailIcon::Project),
                ] {
                    let active =
                        self.module == module && !self.right.settings_is_open() && !auto_compact;
                    if rail_button(ui, name, compact, active, icon)
                        .on_hover_text(name)
                        .clicked()
                    {
                        // A module click while Chat is maximized restores the
                        // split, instead of leaving the module invisible.
                        self.right.restore_width();
                        selected = Some(module);
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    if rail_button(
                        ui,
                        "设置",
                        compact,
                        self.right.settings_is_open(),
                        RailIcon::Settings,
                    )
                    .on_hover_text("设置")
                    .clicked()
                    {
                        self.right.restore_width();
                        self.right.open_settings(&mut self.chat);
                    }
                    if rail_button(ui, "AI / Bash", compact, self.chat.visible, RailIcon::Chat)
                        .on_hover_text("AI Chat / Bash")
                        .clicked()
                    {
                        self.chat.visible = !self.chat.visible;
                    }
                });
            });
        if let Some(module) = selected {
            self.switch_module(module);
        }
    }

    /// One global status bar keeps the update and restart actions in the same
    /// position on Todo, Note, Project, Settings and full-screen Chat.
    pub(crate) fn status_bar(&mut self, ctx: &Context, now: chrono::DateTime<chrono::Local>) {
        let (status, is_error) = if self.right.settings_is_open() {
            ("设置".to_owned(), false)
        } else if self.right.is_expanded() && self.chat.visible {
            self.right.footer_status(&self.chat)
        } else {
            match self.module {
                Module::Todo => self.todo.footer_status(now),
                Module::Note => self.notes.footer_status(),
                Module::Project => self.project.footer_status(),
            }
        };
        egui::TopBottomPanel::bottom("app-status")
            .exact_height(32.)
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(12, 3)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.add(
                        egui::Label::new(RichText::new(&status).size(11.5).color(if is_error {
                            RED
                        } else {
                            MUTED
                        }))
                        .truncate(),
                    )
                    .on_hover_text(&status);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let _ = self.updates.restart_button(ui);
                        let label = if self.updates.error {
                            "更新失败 · 重试"
                        } else if self.updates.busy {
                            "正在更新…"
                        } else if !self.updates.can_check() {
                            "正在重启升级"
                        } else {
                            "检查更新"
                        };
                        if ui
                            .add_enabled(self.updates.can_check(), quiet_button(label))
                            .on_hover_text(&self.updates.status)
                            .clicked()
                        {
                            self.updates.start(ctx);
                        }
                        ui.label(
                            RichText::new(format!("v{}", updater::VERSION))
                                .size(11.5)
                                .color(MUTED),
                        );
                    });
                });
            });
    }
}

#[derive(Clone, Copy)]
enum RailIcon {
    Collapse,
    Todo,
    Note,
    Project,
    Chat,
    Settings,
}

fn rail_button(
    ui: &mut egui::Ui,
    text: &str,
    compact: bool,
    active: bool,
    icon: RailIcon,
) -> egui::Response {
    let r = ui.add_sized(
        [ui.available_width(), 37.],
        egui::Button::new(
            RichText::new(if compact { "" } else { text }).color(Color32::TRANSPARENT),
        )
        .frame(false),
    );
    let p = ui.painter();
    if active || r.hovered() {
        p.rect_filled(
            r.rect,
            6.,
            if active {
                Color32::from_rgb(231, 240, 250)
            } else {
                HOVER
            },
        );
    }
    let color = if active { BLUE } else { MUTED };
    let c = if compact {
        r.rect.center()
    } else {
        r.rect.left_center() + Vec2::new(17., 0.)
    };
    let stroke = Stroke::new(1.5_f32, color);
    let outline = |w: f32, h: f32| {
        p.rect_stroke(
            Rect::from_center_size(c, Vec2::new(w, h)),
            2.,
            stroke,
            egui::StrokeKind::Inside,
        )
    };
    let line = |a: (f32, f32), b: (f32, f32)| {
        p.line_segment([c + Vec2::new(a.0, a.1), c + Vec2::new(b.0, b.1)], stroke)
    };
    match icon {
        RailIcon::Collapse => {
            outline(18., 16.);
            line((-2., -7.), (-2., 7.));
            let sign = if compact { -1. } else { 1. };
            line((5. * sign, -3.), (2. * sign, 0.));
            line((2. * sign, 0.), (5. * sign, 3.));
        }
        RailIcon::Todo => {
            outline(17., 17.);
            line((-4., 0.), (-1., 3.));
            line((-1., 3.), (5., -4.));
        }
        RailIcon::Note => {
            outline(15., 17.);
            for y in [-4., 0., 4.] {
                line((-4., y), (4., y));
            }
        }
        RailIcon::Project => {
            p.add(egui::Shape::closed_line(
                [
                    (-9., -6.),
                    (-2., -6.),
                    (0., -3.),
                    (9., -3.),
                    (9., 7.),
                    (-9., 7.),
                ]
                .into_iter()
                .map(|(x, y)| c + Vec2::new(x, y))
                .collect(),
                stroke,
            ));
        }
        RailIcon::Chat => {
            p.add(egui::Shape::closed_line(
                [
                    (-9., -7.),
                    (9., -7.),
                    (9., 5.),
                    (-2., 5.),
                    (-8., 9.),
                    (-8., 5.),
                    (-9., 5.),
                ]
                .into_iter()
                .map(|(x, y)| c + Vec2::new(x, y))
                .collect(),
                stroke,
            ));
            line((-5., -3.), (5., -3.));
            line((-5., 1.), (3., 1.));
        }
        RailIcon::Settings => {
            p.circle_stroke(c, 4., stroke);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let u = Vec2::new(a.cos(), a.sin());
                p.line_segment([c + u * 6., c + u * 9.], stroke);
            }
        }
    }
    if !compact {
        p.text(
            r.rect.left_center() + Vec2::new(34., 0.),
            Align2::LEFT_CENTER,
            text,
            if active {
                heading(14.)
            } else {
                FontId::proportional(13.5)
            },
            if active { BLUE } else { TEXT },
        );
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rail_collapse_and_restore_are_clickable_with_global_status() {
        let root = tempfile::tempdir().unwrap();
        let ctx = Context::default();
        crate::theme::configure(&ctx);
        let mut app = crate::app::test_app(
            Module::Todo,
            root.path().to_path_buf(),
            crate::todo::Database::default(),
        );
        app.chat.visible = false;
        let frame = |app: &mut TodoApp, events: Vec<egui::Event>| {
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1280., 760.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.status_bar(ctx, chrono::Local::now());
                    app.navigation(ctx);
                    egui::CentralPanel::default().show(ctx, |_| {});
                },
            );
            fn has(s: &egui::Shape, txt: &str) -> bool {
                match s {
                    egui::Shape::Text(t) => t.galley.text() == txt,
                    egui::Shape::Vec(v) => v.iter().any(|s| has(s, txt)),
                    _ => false,
                }
            }
            for label in ["检查更新", "重启"] {
                assert!(
                    out.shapes.iter().any(|s| has(&s.shape, label)),
                    "missing global {label}"
                );
            }
            egui::containers::panel::PanelState::load(&ctx, egui::Id::new("module-nav"))
                .unwrap()
                .rect
                .width()
        };
        assert!((frame(&mut app, vec![]) - NAV_WIDTH).abs() < 3.);
        let pos = egui::pos2(25., 30.);
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut app, vec![egui::Event::PointerMoved(pos), click(true)]);
        frame(&mut app, vec![click(false)]);
        assert!(app.nav_compact);
        assert!((frame(&mut app, vec![]) - COMPACT_NAV_WIDTH).abs() < 3.);
        frame(&mut app, vec![egui::Event::PointerMoved(pos), click(true)]);
        frame(&mut app, vec![click(false)]);
        assert!(!app.nav_compact);
        assert!((frame(&mut app, vec![]) - NAV_WIDTH).abs() < 3.);
    }
}
