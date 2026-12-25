use super::*;
#[test]
fn status_buttons_use_color_only() {
    let ctx = Context::default();
    configure(&ctx);
    let mut f = StatusFilter::default();
    let out = ctx.run(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(300., 280.))),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.vertical(|ui| {
                    status_controls(ui, &mut f);
                });
            });
        },
    );
    fn decorative(s: &egui::Shape) -> bool {
        match s {
            egui::Shape::Circle(_) | egui::Shape::LineSegment { .. } => true,
            egui::Shape::Vec(v) => v.iter().any(decorative),
            _ => false,
        }
    }
    assert!(
        out.shapes.iter().all(|s| !decorative(&s.shape)),
        "status choices must not draw decorative marks"
    );
    assert!(
        f.matches(Status::Todo)
            && f.matches(Status::Doing)
            && f.matches(Status::Blocked)
            && !f.matches(Status::Done)
    );
}

#[test]
fn click_status_controls() {
    let ctx = Context::default();
    configure(&ctx);
    let mut filter = StatusFilter::default();
    let mut controls = Vec::new();
    let frame = |events: Vec<egui::Event>, filter: &mut StatusFilter, controls: &mut Vec<Rect>| {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(300., 280.))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.vertical(|ui| {
                        *controls = status_controls(ui, filter);
                    });
                });
            },
        );
    };
    frame(vec![], &mut filter, &mut controls);
    frame(vec![], &mut filter, &mut controls);
    assert!(!filter.matches(Status::Done));
    assert!(
        controls
            .iter()
            .all(|r| (r.center().x - controls[0].center().x).abs() < 0.1
                && (r.height() - 32.).abs() < 0.1),
        "status filters must be vertically aligned and equally tall"
    );
    let click = |index: usize, filter: &mut StatusFilter, controls: &mut Vec<Rect>| {
        let pos = controls[index].center();
        for pressed in [true, false] {
            frame(
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                filter,
                controls,
            );
        }
    };
    click(2, &mut filter, &mut controls);
    assert!(!filter.matches(Status::Doing));
    assert!(filter.matches(Status::Todo) && filter.matches(Status::Blocked));
    click(0, &mut filter, &mut controls);
    assert!(filter.all());
    click(4, &mut filter, &mut controls);
    assert!(!filter.matches(Status::Done));
}
#[test]
fn calendar_leap_year_and_preserved_time() {
    let feb = NaiveDate::from_ymd_opt(2028, 2, 1).unwrap();
    assert_eq!(days_of_month(feb), 29);
    assert_eq!(
        days_of_month(NaiveDate::from_ymd_opt(2027, 2, 1).unwrap()),
        28
    );
    assert_eq!(month_start(feb.with_day(29).unwrap()), feb);
    let mut due = "2026-12-24 18:15".to_owned();
    choose_date(&mut due, feb.with_day(29).unwrap());
    assert_eq!(due, "2028-02-29 18:15");
    due.clear();
    choose_date(&mut due, feb);
    assert_eq!(due, "2028-02-01");
}
