//! Chat composer input and small, reusable message/tool widgets.
use crate::chat::{
    abbrev,
    agent::tool_name,
    history::{ChatLine, ChatReference, TaskCard, ToolTrace},
};
use crate::theme::{heading, BG, BLUE, LINE, MUTED, RED, TEXT};
use crate::todo::presentation::status_color as color;
use crate::todo::Status;
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Frame, Layout, Rect, RichText, Sense, Stroke, Vec2,
};
use serde_json::Value;
#[derive(Clone, Copy)]
pub(super) enum Icon {
    Plus,
    CloseSmall,
    Send,
    Stop,
}
/// Flat, compact dock action; popup content keeps the ordinary egui menu.
pub(super) fn flat_menu<R>(
    ui: &mut egui::Ui,
    title: impl Into<egui::WidgetText>,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = Vec2::new(5., 3.);
        ui.spacing_mut().interact_size.y = 24.;
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.weak_bg_fill = Color32::TRANSPARENT;
        w.inactive.bg_stroke = Stroke::NONE;
        w.hovered.bg_stroke = Stroke::NONE;
        w.open.bg_stroke = Stroke::NONE;
        ui.menu_button(title, add_contents)
    })
    .inner
}

pub(super) fn chat_icon(
    ui: &mut egui::Ui,
    icon: Icon,
    enabled: bool,
    hint: &str,
) -> egui::Response {
    let small = matches!(icon, Icon::CloseSmall);
    let primary = matches!(icon, Icon::Send | Icon::Stop);
    let size = if small {
        20.
    } else if primary {
        30.
    } else {
        28.
    };
    let (r, response) = ui.allocate_exact_size(
        Vec2::splat(size),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let p = ui.painter();
    let c = r.center();
    let fg = if enabled {
        MUTED
    } else {
        Color32::from_rgb(181, 179, 174)
    };
    if primary {
        let bg = if !enabled {
            Color32::from_rgb(224, 226, 228)
        } else if matches!(icon, Icon::Stop) {
            Color32::from_rgb(238, 239, 241)
        } else {
            BLUE
        };
        p.circle_filled(c, 13., bg);
    } else if enabled && response.hovered() {
        p.rect_filled(r, 5., BG);
    }
    let stroke = Stroke::new(1.25_f32, if small { BLUE } else { fg });
    match icon {
        Icon::Plus => {
            p.line_segment([c - Vec2::new(5., 0.), c + Vec2::new(5., 0.)], stroke);
            p.line_segment([c - Vec2::new(0., 5.), c + Vec2::new(0., 5.)], stroke);
        }
        Icon::CloseSmall => {
            let r = if small { 3.5 } else { 5. };
            p.line_segment([c - Vec2::splat(r), c + Vec2::splat(r)], stroke);
            p.line_segment([c + Vec2::new(-r, r), c + Vec2::new(r, -r)], stroke);
        }
        Icon::Send => {
            let st = Stroke::new(2_f32, Color32::WHITE);
            p.line_segment([c + Vec2::new(0., 6.), c + Vec2::new(0., -5.)], st);
            p.line_segment([c + Vec2::new(-4., -1.), c + Vec2::new(0., -5.)], st);
            p.line_segment([c + Vec2::new(0., -5.), c + Vec2::new(4., -1.)], st);
        }
        Icon::Stop => {
            p.rect_filled(Rect::from_center_size(c, Vec2::splat(9.)), 1., TEXT);
        }
    }
    response.on_hover_text(hint)
}
pub(super) fn paint_attachment(ui: &egui::Ui, rect: Rect) {
    let c = rect.center();
    let points = [
        (-1., -4.),
        (3., -8.),
        (6., -8.),
        (8., -6.),
        (8., -3.),
        (-2., 7.),
        (-5., 8.),
        (-8., 5.),
        (-8., 2.),
        (2., -8.),
    ];
    let points = points
        .into_iter()
        .map(|(x, y)| c + Vec2::new(x * 0.72, y * 0.72))
        .collect();
    ui.painter()
        .add(egui::Shape::line(points, Stroke::new(1.4_f32, MUTED)));
    ui.painter().line_segment(
        [c + Vec2::new(-3., 2.), c + Vec2::new(3., -4.)],
        Stroke::new(1.4_f32, MUTED),
    );
}

pub(super) fn paint_note_icon(ui: &mut egui::Ui, color: Color32) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(14., 18.), Sense::hover());
    let c = r.center();
    let p = ui.painter();
    let st = Stroke::new(1_f32, color);
    p.rect_stroke(
        Rect::from_center_size(c, Vec2::new(12., 15.)),
        2.,
        st,
        egui::StrokeKind::Inside,
    );
    for y in [-4., 0., 4.] {
        p.line_segment([c + Vec2::new(-3., y), c + Vec2::new(3., y)], st);
    }
}
#[cfg(test)]
pub(in crate::chat) fn user_bubble(ui: &mut egui::Ui, line: &ChatLine) -> egui::Response {
    render_user_message(ui, line, false).0
}

pub(super) fn user_message(ui: &mut egui::Ui, line: &ChatLine, editable: bool) -> bool {
    render_user_message(ui, line, editable).1
}

fn render_user_message(
    ui: &mut egui::Ui,
    line: &ChatLine,
    editable: bool,
) -> (egui::Response, bool) {
    // Reserve a small unobtrusive edit affordance beside the right-aligned bubble.
    let available = ui.available_width().max(32.);
    let m = (available * 0.84 - 18.)
        .min(available - if editable { 48. } else { 22. })
        .max(12.);
    let font = FontId::proportional(13.5);
    // Very large user messages still retain their original history text. Keep
    // preview layout bounded and expose exact content through clipboard.
    let display = abbrev(&line.text, 12_000);
    let text_width = ui.painter().layout(display.clone(), font, TEXT, m).size().x;
    let ref_width = line
        .references
        .iter()
        .map(|r| {
            ui.painter()
                .layout(reference_label(r), FontId::proportional(11.), BLUE, m)
                .size()
                .x
        })
        .fold(0_f32, f32::max);
    let min_width = (if available >= 700. {
        available * 0.39
    } else {
        available * 0.60
    })
    .max(64.);
    let width = text_width.max(ref_width).max(min_width).min(m);
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        let bubble = Frame::new()
            .fill(Color32::from_rgb(231, 240, 250))
            .corner_radius(9)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_min_width(width);
                ui.set_max_width(width);
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    for reference in &line.references {
                        ui.label(
                            RichText::new(reference_label(reference))
                                .size(11.)
                                .color(BLUE),
                        )
                        .on_hover_text(reference_tooltip(reference));
                    }
                    if !line.text.is_empty() {
                        ui.add(
                            egui::Label::new(RichText::new(display).size(13.5).color(TEXT))
                                .wrap()
                                .selectable(true),
                        );
                    }
                    if line.text.chars().count() > 12_000 {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("复制全文").size(11.).color(MUTED))
                                    .frame(false),
                            )
                            .clicked()
                        {
                            ui.ctx().copy_text(line.text.clone());
                        }
                    }
                });
            })
            .response;
        let mut clicked = false;
        if editable {
            let (r, edit) = ui.allocate_exact_size(Vec2::splat(21.), Sense::click());
            if ui.rect_contains_pointer(bubble.rect) || edit.hovered() || edit.has_focus() {
                let p = ui.painter();
                if edit.hovered() {
                    p.rect_filled(r, 4., BG);
                }
                let c = r.center();
                let st = Stroke::new(1.25_f32, MUTED);
                // Small pencil glyph, no separate repetitive editing row.
                p.line_segment([c + Vec2::new(-5., 5.), c + Vec2::new(3., -3.)], st);
                p.line_segment([c + Vec2::new(-2., 6.), c + Vec2::new(6., -2.)], st);
                p.line_segment([c + Vec2::new(3., -3.), c + Vec2::new(6., -2.)], st);
                p.line_segment([c + Vec2::new(-5., 5.), c + Vec2::new(-2., 6.)], st);
            }
            clicked = edit.on_hover_text("编辑这条消息并重新生成").clicked();
        }
        (bubble, clicked)
    })
    .inner
}

pub(super) fn activity_group(
    ui: &mut egui::Ui,
    lines: &[ChatLine],
    expanded: bool,
) -> egui::Response {
    let states = lines.iter().map(|l| {
        l.trace
            .as_ref()
            .map(|t| t.state.clone())
            .unwrap_or_else(|| legacy_tool_trace(&l.text).state)
    });
    let mut failed = 0usize;
    let mut running = 0usize;
    let mut interrupted = 0usize;
    for state in states {
        match state.as_str() {
            "failed" => failed += 1,
            "cancelled" => interrupted += 1,
            "completed" => (),
            _ => running += 1,
        }
    }
    let (r, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width().max(1.), 23.), Sense::click());
    let p = ui.painter();
    if response.hovered() {
        p.rect_filled(r, 4., BG);
    }
    let status = if failed > 0 {
        format!("{failed} 项失败")
    } else if running > 0 {
        format!("{running} 项执行中")
    } else if interrupted > 0 {
        format!("{interrupted} 项中断")
    } else {
        "已完成".into()
    };
    let status_color = if failed > 0 {
        RED
    } else if running > 0 {
        BLUE
    } else {
        MUTED
    };
    let x = r.left_center() + Vec2::new(7., 0.);
    p.circle_filled(x, 3., status_color);
    let label = format!("执行了 {} 个工具", lines.len());
    let title_rect = Rect::from_min_max(
        r.min + Vec2::new(17., 0.),
        egui::pos2((r.right() - 90.).max(r.left() + 17.), r.bottom()),
    );
    p.with_clip_rect(title_rect).text(
        title_rect.left_center(),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.),
        MUTED,
    );
    p.text(
        r.right_center() - Vec2::new(16., 0.),
        Align2::RIGHT_CENTER,
        &status,
        FontId::proportional(11.),
        status_color,
    );
    let c = r.right_center() - Vec2::new(14., 0.);
    let dir = if expanded { -1. } else { 1. };
    p.line_segment(
        [c + Vec2::new(-3., -2. * dir), c + Vec2::new(0., 2. * dir)],
        Stroke::new(1_f32, MUTED),
    );
    p.line_segment(
        [c + Vec2::new(0., 2. * dir), c + Vec2::new(3., -2. * dir)],
        Stroke::new(1_f32, MUTED),
    );
    response.on_hover_text("点击展开工具执行记录、参数与结果")
}

pub(super) fn tool_row(
    ui: &mut egui::Ui,
    t: &ToolTrace,
    expanded: bool,
    has_details: bool,
    duration: Option<&str>,
) -> egui::Response {
    let (r, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(1.), 31.),
        if has_details {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let p = ui.painter();
    if response.hovered() {
        p.rect_filled(r, 5., BG);
    }
    p.rect_stroke(r, 5., Stroke::new(1_f32, LINE), egui::StrokeKind::Inside);
    let c = r.left_center() + Vec2::new(15., 0.);
    let (icon_color, icon_bg, status) = match t.state.as_str() {
        "completed" => (
            Color32::from_rgb(65, 126, 82),
            Color32::from_rgb(235, 243, 236),
            "已完成",
        ),
        "failed" => (RED, Color32::from_rgb(252, 239, 236), "未完成"),
        "cancelled" => (MUTED, BG, "已中断"),
        _ => (BLUE, Color32::from_rgb(230, 239, 250), "执行中"),
    };
    p.circle_filled(c, 7., icon_bg);
    let st = Stroke::new(1.2_f32, icon_color);
    if t.state == "completed" {
        p.line_segment([c + Vec2::new(-3.5, 0.), c + Vec2::new(-1., 2.5)], st);
        p.line_segment([c + Vec2::new(-1., 2.5), c + Vec2::new(4., -3.5)], st);
    } else if t.state == "failed" || t.state == "cancelled" {
        p.line_segment([c - Vec2::splat(3.), c + Vec2::splat(3.)], st);
        p.line_segment([c + Vec2::new(-3., 3.), c + Vec2::new(3., -3.)], st);
    } else {
        p.circle_stroke(c, 3.5, st);
    }
    let label = if t.subject.is_empty() {
        tool_name(&t.name).to_owned()
    } else {
        format!("{} · {}", tool_name(&t.name), t.subject)
    };
    let text_rect = Rect::from_min_max(
        r.min + Vec2::new(29., 0.),
        egui::pos2((r.right() - 88.).max(r.left() + 29.), r.bottom()),
    );
    p.with_clip_rect(text_rect).text(
        text_rect.left_center(),
        Align2::LEFT_CENTER,
        &label,
        FontId::proportional(12.),
        MUTED,
    );
    p.text(
        r.right_center() - Vec2::new(if has_details { 28. } else { 10. }, 0.),
        Align2::RIGHT_CENTER,
        if t.state == "completed" {
            duration.unwrap_or(status)
        } else {
            status
        },
        FontId::proportional(11.),
        if t.state == "completed" {
            MUTED
        } else {
            icon_color
        },
    );
    if has_details {
        let c = r.right_center() - Vec2::new(6., 0.);
        let dir = if expanded { -1. } else { 1. };
        p.line_segment(
            [c + Vec2::new(-3., -2. * dir), c + Vec2::new(0., 2. * dir)],
            Stroke::new(1_f32, MUTED),
        );
        p.line_segment(
            [c + Vec2::new(0., 2. * dir), c + Vec2::new(3., -2. * dir)],
            Stroke::new(1_f32, MUTED),
        );
    }
    response.on_hover_text(format!(
        "{label} · {status}{}",
        if has_details {
            "，点击查看参数及结果"
        } else {
            "（旧工具记录）"
        }
    ))
}
pub(super) fn legacy_tool_trace(text: &str) -> ToolTrace {
    let (name, state) = if let Some((name, outcome)) = text.rsplit_once(" · ") {
        (
            name,
            match outcome {
                "已完成" => "completed",
                "未完成" => "failed",
                _ => "cancelled",
            },
        )
    } else if let Some(name) = text.strip_suffix("：完成") {
        (name, "completed")
    } else if let Some(name) = text.strip_suffix("：未完成") {
        (name, "failed")
    } else {
        (text.strip_prefix("工具：").unwrap_or(text), "cancelled")
    };
    ToolTrace {
        call_id: String::new(),
        name: name.into(),
        subject: String::new(),
        args: String::new(),
        result: String::new(),
        state: state.into(),
        task: None,
    }
}
fn readable_json(s: &str) -> String {
    serde_json::from_str::<Value>(s)
        .ok()
        .and_then(|v| serde_json::to_string_pretty(&v).ok())
        .unwrap_or_else(|| s.to_owned())
}
pub(super) fn tool_details(ui: &mut egui::Ui, index: usize, t: &ToolTrace) {
    Frame::new()
        .fill(BG)
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(6)
        .inner_margin(8)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt(("tool-details", index))
                .max_height(155.)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.label(RichText::new("参数").font(heading(11.)).color(MUTED));
                    ui.add(
                        egui::Label::new(
                            RichText::new(abbrev(&readable_json(&t.args), 6000)).size(12.),
                        )
                        .wrap()
                        .selectable(true),
                    );
                    if t.args.chars().count() > 6000 && ui.button("复制参数").clicked() {
                        ui.ctx().copy_text(t.args.clone());
                    }
                    if !t.result.is_empty() {
                        ui.separator();
                        ui.label(RichText::new("结果").font(heading(11.)).color(MUTED));
                        ui.add(
                            egui::Label::new(
                                RichText::new(abbrev(&readable_json(&t.result), 6000)).size(12.),
                            )
                            .wrap()
                            .selectable(true),
                        );
                        if t.result.chars().count() > 6000 && ui.button("复制结果").clicked() {
                            ui.ctx().copy_text(t.result.clone());
                        }
                    }
                });
        });
}
pub(super) fn task_card(ui: &mut egui::Ui, card: &TaskCard) -> egui::Response {
    let w = (ui.available_width() * 0.74).clamp(158., 235.);
    let (r, response) = ui.allocate_exact_size(Vec2::new(w, 32.), Sense::click());
    let p = ui.painter();
    p.rect_filled(
        r,
        6.,
        if response.hovered() {
            Color32::from_rgb(236, 242, 249)
        } else {
            BG
        },
    );
    p.rect_stroke(r, 6., Stroke::new(1_f32, LINE), egui::StrokeKind::Inside);
    let c = r.left_center() + Vec2::new(15., 0.);
    p.rect_stroke(
        Rect::from_center_size(c, Vec2::splat(13.)),
        2.,
        Stroke::new(1_f32, MUTED),
        egui::StrokeKind::Inside,
    );
    let title_rect = Rect::from_min_max(
        r.min + Vec2::new(28., 0.),
        egui::pos2(r.right() - 75., r.bottom()),
    );
    p.with_clip_rect(title_rect).text(
        title_rect.left_center(),
        Align2::LEFT_CENTER,
        &card.title,
        FontId::proportional(13.),
        TEXT,
    );
    let badge = Rect::from_center_size(r.right_center() - Vec2::new(36., 0.), Vec2::new(60., 21.));
    let status = match card.status.as_str() {
        "进行中" => Status::Doing,
        "阻塞" => Status::Blocked,
        "已完成" => Status::Done,
        _ => Status::Todo,
    };
    let (fg, bg) = color(status);
    p.rect_filled(badge, 4., bg);
    p.text(
        badge.center(),
        Align2::CENTER_CENTER,
        status.label(),
        FontId::proportional(11.),
        fg,
    );
    response.on_hover_text(format!("打开任务：{}", card.title))
}
pub(super) fn reference_label(r: &ChatReference) -> String {
    match r {
        ChatReference::Note(v) => {
            format!("{} L{}–{}", abbrev(&v.title, 15), v.start_line, v.end_line)
        }
        ChatReference::Project(v) => format!("Project · {}", abbrev(&v.path, 24)),
    }
}
pub(super) fn reference_tooltip(r: &ChatReference) -> String {
    match r {
        ChatReference::Note(v) => format!(
            "笔记：{}（ID {}）\n第 {}–{} 行\n{}",
            v.title,
            v.id,
            v.start_line,
            v.end_line,
            abbrev(&v.text, 400)
        ),
        ChatReference::Project(v) => {
            format!("项目：{}（ID {}）\n{}", v.path, v.id, abbrev(&v.text, 400))
        }
    }
}
