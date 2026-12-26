use super::*;
use eframe::egui;
#[test]
fn right_panel_tabs_and_full_width_drag() {
    let d = tempfile::tempdir().unwrap();
    let mut chat = ChatPanel::load(d.path().to_path_buf());
    let mut workspace = RightWorkspace::load(d.path());
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let frame = |workspace: &mut RightWorkspace, chat: &mut ChatPanel, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200., 720.),
            )),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            workspace.show(ctx, chat);
            egui::CentralPanel::default().show(ctx, |_| {});
        });
    };
    frame(&mut workspace, &mut chat, vec![]);
    frame(&mut workspace, &mut chat, vec![]);
    let panel = egui::containers::panel::PanelState::load(&ctx, egui::Id::new("right-workspace"))
        .expect("initial panel");
    assert!(panel.rect.width() < 800.);
    let edge = egui::pos2(panel.rect.left(), 280.);
    let press = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        &mut workspace,
        &mut chat,
        vec![egui::Event::PointerMoved(edge), press(edge, true)],
    );
    let target = egui::pos2(8., 280.);
    frame(
        &mut workspace,
        &mut chat,
        vec![egui::Event::PointerMoved(target)],
    );
    frame(
        &mut workspace,
        &mut chat,
        vec![egui::Event::PointerMoved(target)],
    );
    frame(&mut workspace, &mut chat, vec![press(target, false)]);
    let panel = egui::containers::panel::PanelState::load(&ctx, egui::Id::new("right-workspace"))
        .expect("expanded panel");
    assert!(
        panel.rect.width() > 1100.,
        "drag must expand panel width: {:?}",
        panel.rect
    );
    assert!(workspace.is_expanded());
}
#[test]
fn settings_are_main_content_with_chat_visible() {
    let d = tempfile::tempdir().unwrap();
    let mut chat = ChatPanel::load(d.path().to_path_buf());
    let mut workspace = RightWorkspace::load(d.path());
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    chat.visible = true;
    workspace.open_settings(&mut chat);
    let input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1127., 650.),
        )),
        ..Default::default()
    };
    let _ = ctx.run(input(), |ctx| {
        egui::SidePanel::left("settings-test-nav")
            .exact_width(132.)
            .show(ctx, |ui| {
                ui.label("Todo");
            });
        workspace.show(ctx, &mut chat);
        workspace.settings_page(ctx, &mut chat);
    });
    let out = ctx.run(input(), |ctx| {
        egui::SidePanel::left("settings-test-nav")
            .exact_width(132.)
            .show(ctx, |ui| {
                ui.label("Todo");
            });
        workspace.show(ctx, &mut chat);
        workspace.settings_page(ctx, &mut chat);
    });
    fn contains(s: &egui::Shape, t: &str) -> bool {
        match s {
            egui::Shape::Text(v) => v.galley.text() == t,
            egui::Shape::Vec(v) => v.iter().any(|s| contains(s, t)),
            _ => false,
        }
    }
    for label in ["设置", "通用", "AI", "Bash", "AI Chat"] {
        assert!(
            out.shapes.iter().any(|s| contains(&s.shape, label)),
            "missing {label}"
        );
    }
    assert!(!out.shapes.iter().any(|s| contains(&s.shape, "Project")));
    assert!(ctx
        .memory(|m| m.area_rect(egui::Id::new("unified-settings")))
        .is_none());
    assert!(!workspace.is_expanded());
    assert!(workspace.settings_is_open());
    workspace.draft.as_mut().unwrap().bash_path = "unapplied-bash-path".into();
    assert!(workspace.prepare_update_restart());
    let reopened = RightWorkspace::load(d.path());
    assert!(reopened.settings_is_open());
    assert_eq!(reopened.draft.unwrap().bash_path, "unapplied-bash-path");
    assert!(
        reopened.settings.bash_path.is_empty(),
        "draft must not change saved config"
    );
}
#[test]
fn general_settings_roundtrip_and_default() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("settings.json");
    assert!(GeneralSettings::load(&p).unwrap().bash_path.is_empty());
    let settings = GeneralSettings {
        bash_path: r"C:\Program Files\Git\bin\bash.exe".into(),
    };
    settings.save(&p).unwrap();
    assert_eq!(GeneralSettings::load(&p).unwrap(), settings);
}

#[test]
fn expand_control_restores_previous_dock_width() {
    let tmp = tempfile::tempdir().unwrap();
    let mut chat = ChatPanel::load(tmp.path().to_path_buf());
    let mut workspace = RightWorkspace::load(tmp.path());
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let frame = |w: &mut RightWorkspace, c: &mut ChatPanel, events: Vec<egui::Event>| {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 720.),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                w.show(ctx, c);
                egui::CentralPanel::default().show(ctx, |_| {});
            },
        );
        egui::containers::panel::PanelState::load(&ctx, egui::Id::new("right-workspace"))
            .unwrap()
            .rect
            .width()
    };
    frame(&mut workspace, &mut chat, vec![]);
    let normal = frame(&mut workspace, &mut chat, vec![]);
    assert!(normal < 600.);
    workspace.resize_request = Some(true);
    let expanded = frame(&mut workspace, &mut chat, vec![]);
    assert!(expanded > 1160., "expanded width {expanded}");
    assert!(workspace.is_expanded());
    workspace.restore_width();
    let restored = frame(&mut workspace, &mut chat, vec![]);
    assert!(
        (restored - normal).abs() < 3.,
        "restored {restored} vs {normal}"
    );
    assert!(!workspace.is_expanded());
}
