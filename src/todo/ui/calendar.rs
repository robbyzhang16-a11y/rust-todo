//! Date picker widget.
use super::super::model::{choose_date, days_of_month, due_date, month_start};
use crate::theme::*;
use chrono::{Datelike, Local, Months, NaiveDate};
use eframe::egui::{
    self, Align2, Color32, ComboBox, FontId, Rect, RichText, Stroke, TextEdit, Vec2,
};
pub(super) fn calendar_picker(ui: &mut egui::Ui, due: &mut String, month: &mut NaiveDate) {
    let shown = if due.is_empty() {
        "选择截止时间".to_owned()
    } else {
        due.clone()
    };
    let response = ui
        .scope(|ui| {
            ui.spacing_mut().interact_size.y = 36.;
            ComboBox::from_id_salt("due-calendar")
                .icon(chevron)
                .width(ui.available_width())
                .selected_text(RichText::new(&shown).color(Color32::TRANSPARENT))
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| {
                    ui.set_min_width(245.);
                    ui.spacing_mut().interact_size.y = 27.;
                    ui.horizontal(|ui| {
                        if ui.button("‹").clicked() {
                            if let Some(m) = month.checked_sub_months(Months::new(1)) {
                                *month = m;
                            }
                        }
                        ui.label(RichText::new(month.format("%Y 年 %m 月").to_string()).strong());
                        if ui.button("›").clicked() {
                            if let Some(m) = month.checked_add_months(Months::new(1)) {
                                *month = m;
                            }
                        }
                    });
                    egui::Grid::new("month-grid")
                        .spacing(Vec2::new(3., 3.))
                        .show(ui, |ui| {
                            for week in ["一", "二", "三", "四", "五", "六", "日"] {
                                ui.add_sized(
                                    [31., 20.],
                                    egui::Label::new(RichText::new(week).size(11.).color(MUTED)),
                                );
                            }
                            ui.end_row();
                            let offset = month.weekday().num_days_from_monday() as i32;
                            let last = days_of_month(*month) as i32;
                            for slot in 0..42 {
                                let day = slot - offset + 1;
                                if day > 0 && day <= last {
                                    let date = month.with_day(day as u32).unwrap();
                                    let selected = due_date(due) == Some(date);
                                    if chip(ui, &day.to_string(), 31., selected, 28.).clicked() {
                                        choose_date(due, date);
                                    }
                                } else {
                                    ui.allocate_space(Vec2::new(31., 28.));
                                }
                                if slot % 7 == 6 {
                                    ui.end_row();
                                }
                            }
                        });
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("今天").clicked() {
                            let today = Local::now().date_naive();
                            *month = month_start(today);
                            choose_date(due, today);
                        }
                        if ui.button("清除").clicked() {
                            due.clear();
                        }
                        if ui.button("确定").clicked() {
                            ui.close_menu();
                        }
                    });
                    ui.label(
                        RichText::new("可选日期，或手动填写日期及时间")
                            .size(11.)
                            .color(MUTED),
                    );
                    let r = ui.add(
                        TextEdit::singleline(due)
                            .hint_text("YYYY-MM-DD HH:MM")
                            .desired_width(220.),
                    );
                    if r.changed() {
                        if let Some(date) = due_date(due) {
                            *month = month_start(date);
                        }
                    }
                })
                .response
        })
        .inner;
    let c = response.rect.left_center() + Vec2::new(15., 0.);
    let p = ui.painter();
    let stroke = Stroke::new(1_f32, MUTED);
    p.rect_stroke(
        Rect::from_center_size(c, Vec2::new(13., 12.)),
        2.,
        stroke,
        egui::StrokeKind::Inside,
    );
    p.line_segment([c + Vec2::new(-6., -2.), c + Vec2::new(6., -2.)], stroke);
    for x in [-3., 3.] {
        p.line_segment([c + Vec2::new(x, -8.), c + Vec2::new(x, -4.)], stroke);
    }
    let text_rect = Rect::from_min_max(
        response.rect.min + Vec2::new(31., 0.),
        response.rect.max - Vec2::new(30., 0.),
    );
    p.with_clip_rect(text_rect).text(
        text_rect.left_center(),
        Align2::LEFT_CENTER,
        &shown,
        FontId::proportional(13.5),
        if due.is_empty() { MUTED } else { TEXT },
    );
}
