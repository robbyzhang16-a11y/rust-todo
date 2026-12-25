use super::*;
#[test]
fn split_defaults_to_sixty_forty_and_drag_changes_width() {
    let ctx = Context::default();
    configure(&ctx);
    let mut db = Database::default();
    let mut task = Task::blank();
    task.title = "拖拽测试".into();
    let _ = db.upsert(task).unwrap();
    let mut app = {
        let draft = Some(Draft::new(db.tasks[0].clone()));
        let mut a = crate::app::test_app(Module::Todo, PathBuf::from("unused-test-data"), db);
        a.todo.draft = draft;
        a.todo.message = String::new();
        a
    };
    let size = Vec2::new(1440., 900.);
    let mut frame = |events: Vec<egui::Event>| {
        let mut rect = None;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| {
                rect = app.todo.detail(ctx);
                app.todo.main_panel(ctx, Local::now(), &mut app.updates);
            },
        );
        rect.expect("details panel")
    };
    frame(vec![]);
    let initial = frame(vec![]);
    assert!(
        (initial.width() - size.x * 0.4).abs() <= 3.,
        "expected 40% right, got {:?}",
        initial
    );
    let mut drag = |start: egui::Pos2, end: egui::Pos2| {
        frame(vec![egui::Event::PointerMoved(start)]);
        frame(vec![egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]);
        frame(vec![egui::Event::PointerMoved(end)]);
        frame(vec![egui::Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        frame(vec![])
    };
    let start = egui::pos2(initial.left(), size.y * 0.65);
    let wider = drag(start, start - Vec2::new(120., 0.));
    assert!(
        wider.width() > initial.width() + 80.,
        "drag left should widen panel: {wider:?}"
    );
    let start = egui::pos2(wider.left(), size.y * 0.65);
    let narrower = drag(start, start + Vec2::new(200., 0.));
    assert!(
        narrower.width() < wider.width() - 150.,
        "drag right should narrow panel: {narrower:?}"
    );
    let start = egui::pos2(narrower.left(), size.y * 0.65);
    let min = drag(start, egui::pos2(size.x - 10., start.y));
    assert!(min.width() >= 339., "minimum detail width violated");
    assert!(min.width() <= 341., "drag reaches min");
    let start = egui::pos2(min.left(), size.y * 0.65);
    let max = drag(start, egui::pos2(10., start.y));
    assert!(max.width() <= size.x - 559., "minimum main width violated");
    let (initial, min, max) = detail_widths(995.);
    assert!((initial - 398.).abs() < 1. && min == 340. && max == 435.);
}
#[test]
fn global_chat_and_todo_render_at_minimum_window() {
    let ctx = Context::default();
    configure(&ctx);
    let mut db = Database::default();
    let mut task = Task::blank();
    task.title = "任务示例".into();
    db.upsert(task).unwrap();
    let mut app = {
        let draft = Some(Draft::new(db.tasks[0].clone()));
        let mut a = crate::app::test_app(Module::Todo, PathBuf::from("unused-test-data"), db);
        a.todo.draft = draft;
        a.todo.message = String::new();
        a
    };
    for size in [Vec2::new(1127., 650.), Vec2::new(1500., 860.)] {
        for module in [Module::Todo, Module::Note, Module::Project] {
            app.module = module;
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                },
                |ctx| {
                    app.navigation(ctx);
                    app.right.show(ctx, &mut app.chat);
                    match module {
                        Module::Todo => {
                            app.todo.detail(ctx);
                            app.todo.main_panel(ctx, Local::now(), &mut app.updates);
                        }
                        Module::Note => app.notes.show(ctx),
                        Module::Project => {
                            egui::CentralPanel::default().show(ctx, |ui| app.project.show(ui));
                        }
                    }
                },
            );
            fn found(s: &egui::Shape, t: &str) -> bool {
                match s {
                    egui::Shape::Text(v) => v.galley.text() == t,
                    egui::Shape::Vec(v) => v.iter().any(|s| found(s, t)),
                    _ => false,
                }
            }
            assert!(output.shapes.iter().any(|s| found(&s.shape, "AI Chat")));
            assert!(output.shapes.iter().any(|s| found(
                &s.shape,
                match module {
                    Module::Todo => "任务列表",
                    Module::Note => "全部笔记",
                    Module::Project => "项目",
                }
            )));
            assert!(!ctx
                .tessellate(output.shapes, output.pixels_per_point)
                .is_empty());
        }
    }
}
#[test]
fn notion_style_layout_at_minimum_and_regular_width() {
    let ctx = Context::default();
    configure(&ctx);
    let mut db = Database::default();
    for status in Status::ALL {
        let mut t = Task::blank();
        t.title = format!("{}任务示例", status.label());
        t.assignee = "张三".into();
        t.description = "**描述**".into();
        t.status = status;
        db.upsert(t).unwrap();
    }
    let draft = Some(Draft::new(db.tasks[2].clone()));
    let mut app = crate::app::test_app(Module::Todo, PathBuf::from("unused-test-data"), db);
    app.todo.draft = draft;
    for (size, dpi) in [
        (Vec2::new(1127., 650.), 1.0),
        (Vec2::new(1360., 860.), 1.25),
        (Vec2::new(1360., 800.), 1.5),
        (Vec2::new(1360., 860.), 2.0),
    ] {
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        raw.viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(dpi);
        raw.system_theme = Some(egui::Theme::Dark);
        let output = ctx.run(raw, |ctx| {
            assert!(!ctx.style().visuals.dark_mode);
            assert_eq!(ctx.style().visuals.widgets.inactive.bg_stroke.color, LINE);
            app.navigation(ctx);
            let _ = app.todo.detail(ctx);
            app.todo.main_panel(ctx, Local::now(), &mut app.updates);
        });
        assert!(!output.shapes.is_empty());
        fn visible_text(shape: &egui::Shape, clip: Rect, needle: &str) -> bool {
            match shape {
                egui::Shape::Text(t) => {
                    t.galley.text() == needle && clip.contains(t.pos + Vec2::new(2., 2.))
                }
                egui::Shape::Vec(shapes) => shapes.iter().any(|s| visible_text(s, clip, needle)),
                _ => false,
            }
        }
        assert!(
            output
                .shapes
                .iter()
                .any(|s| visible_text(&s.shape, s.clip_rect, "任务列表")),
            "task list header must be visible at {size:?}"
        );
        assert!(
            !output
                .shapes
                .iter()
                .any(|s| visible_text(&s.shape, s.clip_rect, "我的任务")),
            "redundant top title must be removed"
        );
        fn top_button(s: &egui::Shape) -> bool {
            match s {
                egui::Shape::Text(t) => t.galley.text() == "＋ 新建任务" && t.pos.y < 85.,
                egui::Shape::Vec(v) => v.iter().any(top_button),
                _ => false,
            }
        }
        assert!(
            output.shapes.iter().any(|s| top_button(&s.shape)),
            "new task button should be in the list header"
        );

        assert!(
            output
                .shapes
                .iter()
                .any(|s| visible_text(&s.shape, s.clip_rect, "待办任务示例")),
            "task rows must remain visible at {size:?}"
        );
        assert!(
            output
                .shapes
                .iter()
                .any(|s| visible_text(&s.shape, s.clip_rect, "负责人")),
            "assignee column must be visible at {size:?}"
        );
        let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        assert!(!primitives.is_empty());
        assert_eq!(app.todo.db.tasks.len(), 4);
    }
}
