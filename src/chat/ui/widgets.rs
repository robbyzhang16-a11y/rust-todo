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
    self, Align, Align2, Color32, FontId, Frame, Layout, Rect, RichText, Sense, Stroke, TextEdit,
    Vec2,
};
use serde_json::Value;
#[derive(Clone, Copy)]
pub(super) enum Icon {
    Plus,
    CloseSmall,
    Send,
    Stop,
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
        p.circle_filled(
            c,
            14.,
            if enabled {
                BLUE
            } else {
                Color32::from_rgb(220, 222, 223)
            },
        );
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
            p.rect_filled(
                Rect::from_center_size(c, Vec2::splat(9.)),
                1.,
                Color32::WHITE,
            );
        }
    }
    response.on_hover_text(hint)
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
pub(in crate::chat) fn user_bubble(ui: &mut egui::Ui, line: &ChatLine) -> egui::Response {
    let m = (ui.available_width() * 0.84 - 18.).max(68.);
    let font = FontId::proportional(14.);
    let text_width = ui
        .painter()
        .layout(line.text.clone(), font, TEXT, m)
        .size()
        .x;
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
    let width = text_width.max(ref_width).max(65.).min(m);
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        Frame::new()
            .fill(Color32::from_rgb(232, 240, 251))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(12, 9))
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
                            egui::Label::new(RichText::new(&line.text).size(14.).color(TEXT))
                                .wrap(),
                        );
                    }
                });
            })
            .response
    })
    .inner
}
pub(super) fn tool_row(
    ui: &mut egui::Ui,
    t: &ToolTrace,
    expanded: bool,
    has_details: bool,
) -> egui::Response {
    let (r, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), 25.),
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
    let c = r.left_center() + Vec2::new(8., 0.);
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
        r.min + Vec2::new(22., 0.),
        egui::pos2(r.right() - 78., r.bottom()),
    );
    p.with_clip_rect(text_rect).text(
        text_rect.left_center(),
        Align2::LEFT_CENTER,
        &label,
        FontId::proportional(12.),
        MUTED,
    );
    p.text(
        r.right_center() - Vec2::new(if has_details { 17. } else { 3. }, 0.),
        Align2::RIGHT_CENTER,
        status,
        FontId::proportional(11.),
        MUTED,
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
                        egui::Label::new(RichText::new(readable_json(&t.args)).size(12.))
                            .wrap()
                            .selectable(true),
                    );
                    if !t.result.is_empty() {
                        ui.separator();
                        ui.label(RichText::new("结果").font(heading(11.)).color(MUTED));
                        ui.add(
                            egui::Label::new(RichText::new(readable_json(&t.result)).size(12.))
                                .wrap()
                                .selectable(true),
                        );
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
pub(in crate::chat) fn chat_input(
    ui: &mut egui::Ui,
    text: &mut String,
    enabled: bool,
    ime: &mut bool,
    focus: &mut bool,
    has_reference: bool,
) -> bool {
    let id = egui::Id::new("ai-chat-message");
    let focused = ui.memory(|m| m.has_focus(id));
    let mut composing = *ime;
    let mut ime_event = false;
    let enter=ui.input(|i|{
        for ev in &i.events{
            if focused{if let egui::Event::Ime(event)=ev{
                ime_event=true;
                match event{egui::ImeEvent::Enabled=>composing=true,egui::ImeEvent::Preedit(s)=>composing=!s.is_empty(),egui::ImeEvent::Commit(_)|egui::ImeEvent::Disabled=>composing=false}
            }}
        }
        i.events.iter().any(|ev|matches!(ev,egui::Event::Key{key:egui::Key::Enter,pressed:true,repeat:false,modifiers,..} if !modifiers.shift&&!modifiers.alt))
    });
    if !focused {
        composing = false;
    }
    *ime = composing;
    let input = ui.add_enabled(
        enabled,
        TextEdit::multiline(text)
            .id(id)
            .return_key(egui::KeyboardShortcut::new(
                egui::Modifiers::SHIFT,
                egui::Key::Enter,
            ))
            .desired_width(f32::INFINITY)
            .desired_rows(3)
            .frame(false)
            .margin(egui::Margin::symmetric(1, 3))
            .hint_text("输入消息…（Enter 发送）"),
    );
    if enabled && *focus {
        input.request_focus();
        *focus = false;
    }
    enabled
        && input.has_focus()
        && enter
        && !composing
        && !ime_event
        && (!text.trim().is_empty() || has_reference)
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
