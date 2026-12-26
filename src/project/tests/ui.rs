//! Actual egui interactions and narrow-window rendering.
use super::super::{
    model::{Target, GLOBAL},
    ProjectPanel, PropAction,
};
use super::{key, props};
use crate::project::ProjectExcerpt;
use eframe::egui::{self, Context, Rect, Vec2};

fn find(s: &egui::Shape, text: &str) -> Option<egui::Pos2> {
    match s {
        egui::Shape::Text(t) if t.galley.text() == text => Some(t.pos + t.galley.rect.size() * 0.5),
        egui::Shape::Vec(v) => v.iter().find_map(|s| find(s, text)),
        _ => None,
    }
}
fn label(out: &egui::FullOutput, text: &str) -> egui::Pos2 {
    out.shapes
        .iter()
        .find_map(|s| find(&s.shape, text))
        .unwrap_or_else(|| panic!("missing project label: {text}"))
}
#[test]
fn project_tree_click_ctrl_q_and_inheritance_override_ui() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = ProjectPanel::load(dir.path().to_path_buf());
    panel
        .agent_write(
            Some(GLOBAL),
            None,
            None,
            Some(props(&[("Redis 地址", "127.0.0.1")])),
        )
        .unwrap();
    let p = panel
        .agent_write(None, None, Some("短信平台".into()), None)
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let c = panel
        .agent_write(None, Some(p), Some("测试环境".into()), None)
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    panel.select(Target::project(GLOBAL));
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let size = Vec2::new(900., 650.);
    let mut attached = None;
    let frame = |panel: &mut ProjectPanel,
                 events: Vec<egui::Event>,
                 attached: &mut Option<ProjectExcerpt>,
                 modifiers: egui::Modifiers| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                modifiers,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    if let Some(e) = panel.show(ui) {
                        *attached = Some(e);
                    }
                });
            },
        )
    };
    let none = egui::Modifiers::NONE;
    frame(&mut panel, vec![], &mut attached, none);
    let out = frame(&mut panel, vec![], &mut attached, none);
    let pos = label(&out, "测试环境");
    for pressed in [true, false] {
        frame(
            &mut panel,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: none,
                },
            ],
            &mut attached,
            none,
        );
    }
    assert_eq!(panel.db.selected, c);
    // Verify clicking the actual public-reference menu is required before the
    // key appears in the table or in the Ctrl+Q context.
    assert!(panel
        .db
        .effective(Target::project(c), true)
        .iter()
        .all(|e| e.key != "Redis 地址"));
    let out = frame(&mut panel, vec![], &mut attached, none);
    let menu = label(&out, "引用公共配置 (0)");
    for pressed in [true, false] {
        frame(
            &mut panel,
            vec![
                egui::Event::PointerMoved(menu),
                egui::Event::PointerButton {
                    pos: menu,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: none,
                },
            ],
            &mut attached,
            none,
        );
    }
    frame(&mut panel, vec![], &mut attached, none);
    let out = frame(&mut panel, vec![], &mut attached, none);
    let checkbox = label(&out, "Redis 地址");
    for pressed in [true, false] {
        frame(
            &mut panel,
            vec![
                egui::Event::PointerMoved(checkbox),
                egui::Event::PointerButton {
                    pos: checkbox,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: none,
                },
            ],
            &mut attached,
            none,
        );
    }
    assert!(panel
        .db
        .direct_public_keys(Target::project(c))
        .unwrap()
        .contains("Redis 地址"));
    assert_eq!(
        key(&panel.db, Target::project(c), "Redis 地址").source,
        GLOBAL
    );
    // Dismiss the popup and explicitly focus the selected tree row.
    for _ in 0..2 {
        for pressed in [true, false] {
            frame(
                &mut panel,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: none,
                    },
                ],
                &mut attached,
                none,
            );
        }
    }
    let ctrl = egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    frame(
        &mut panel,
        vec![egui::Event::Key {
            key: egui::Key::Q,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: ctrl,
        }],
        &mut attached,
        ctrl,
    );
    let e = attached.take().expect("selected node attached");
    assert_eq!(e.id, c);
    assert!(e.text.contains("Redis 地址"));
    assert_eq!(e.path, "短信平台 / 测试环境");
    let out = frame(&mut panel, vec![], &mut attached, none);
    let row = label(&out, "Redis 地址");
    frame(
        &mut panel,
        vec![egui::Event::PointerMoved(row)],
        &mut attached,
        none,
    );
    let out = frame(&mut panel, vec![], &mut attached, none);
    let over = label(&out, "覆盖");
    for pressed in [true, false] {
        frame(
            &mut panel,
            vec![
                egui::Event::PointerMoved(over),
                egui::Event::PointerButton {
                    pos: over,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: none,
                },
            ],
            &mut attached,
            none,
        );
    }
    assert_eq!(key(&panel.db, Target::project(c), "Redis 地址").source, c);
    assert!(panel.draft.is_some());
    // A focused editor cannot attach the tree selection by accident.
    frame(&mut panel, vec![], &mut attached, none);
    frame(
        &mut panel,
        vec![egui::Event::Key {
            key: egui::Key::Q,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: ctrl,
        }],
        &mut attached,
        ctrl,
    );
    assert!(attached.is_none());
}
#[test]
fn project_view_renders_at_narrow_width_and_has_no_template_controls() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = ProjectPanel::load(dir.path().to_path_buf());
    panel
        .agent_write(
            None,
            None,
            Some("项目".into()),
            Some(props(&[("url", "example.local")])),
        )
        .unwrap();
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    for size in [Vec2::new(310., 600.), Vec2::new(900., 650.)] {
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    panel.show(ui);
                });
            },
        );
        assert!(!ctx.tessellate(out.shapes, out.pixels_per_point).is_empty());
    }
    panel.new_project();
    assert!(panel.dialog.is_some());
    let draw_dialog = |panel: &mut ProjectPanel| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900., 650.))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| panel.show(ui));
            },
        )
    };
    draw_dialog(&mut panel);
    let out = draw_dialog(&mut panel);
    assert!(out
        .shapes
        .iter()
        .any(|s| find(&s.shape, "项目名称").is_some()));
    assert!(!out
        .shapes
        .iter()
        .any(|s| find(&s.shape, "项目模板").is_some()));
}
#[test]
fn keyboard_copy_paste_tree_only_and_menu_paste() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = ProjectPanel::load(dir.path().to_path_buf());
    let src = panel
        .agent_write(
            None,
            None,
            Some("源项目".into()),
            Some(props(&[("K", "v")])),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let child = panel
        .agent_write(None, Some(src), Some("复制子节点".into()), None)
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let dest = panel
        .agent_write(None, None, Some("目标项目".into()), None)
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let size = Vec2::new(900., 650.);
    let frame = |panel: &mut ProjectPanel, events: Vec<egui::Event>, modifiers: egui::Modifiers| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                modifiers,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| panel.show(ui));
            },
        )
    };
    let none = egui::Modifiers::NONE;
    let ctrl = egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    let click = |panel: &mut ProjectPanel, pos: egui::Pos2, button| {
        for pressed in [true, false] {
            frame(
                panel,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers: none,
                    },
                ],
                none,
            );
        }
    };
    frame(&mut panel, vec![], none);
    let out = frame(&mut panel, vec![], none);
    click(
        &mut panel,
        label(&out, "源项目"),
        egui::PointerButton::Primary,
    );
    frame(
        &mut panel,
        vec![
            egui::Event::Key {
                key: egui::Key::C,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: ctrl,
            },
            egui::Event::Copy,
        ],
        ctrl,
    );
    assert_eq!(panel.clipboard.as_ref().unwrap().nodes.len(), 2);
    let out = frame(&mut panel, vec![], none);
    click(
        &mut panel,
        label(&out, "目标项目"),
        egui::PointerButton::Primary,
    );
    frame(
        &mut panel,
        vec![egui::Event::Key {
            key: egui::Key::V,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: ctrl,
        }],
        ctrl,
    );
    let pasted = panel.db.selected;
    assert_ne!(pasted, src);
    assert_eq!(
        panel.db.node(Target::project(pasted)).unwrap().parent,
        Some(dest)
    );
    assert_eq!(panel.db.descendants(Target::project(pasted)).len(), 2);
    assert!(panel.db.exists(Target::project(child)));
    // Normal clipboard event + release must not paste twice; an empty
    // system clipboard has only a Ctrl+V release in the winit integration.
    frame(
        &mut panel,
        vec![egui::Event::Key {
            key: egui::Key::V,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: ctrl,
        }],
        ctrl,
    );
    let out = frame(&mut panel, vec![], none);
    click(
        &mut panel,
        label(&out, "目标项目"),
        egui::PointerButton::Primary,
    );
    let count = panel.db.projects.len();
    frame(
        &mut panel,
        vec![egui::Event::Key {
            key: egui::Key::V,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: ctrl,
        }],
        ctrl,
    );
    assert_eq!(panel.db.projects.len(), count + 2);
    // Text input focus receives Ctrl+V normally; it must not clone any tree nodes.
    let target = Target::project(pasted);
    panel.prop_action(target, PropAction::Edit("K".into(), "v".into()));
    frame(&mut panel, vec![], none);
    let before = panel.db.projects.len();
    frame(&mut panel, vec![egui::Event::Paste(" edited".into())], ctrl);
    assert_eq!(panel.db.projects.len(), before);
    panel.draft = None;
    let out = frame(&mut panel, vec![], none);
    click(
        &mut panel,
        label(&out, "公共配置"),
        egui::PointerButton::Secondary,
    );
    let out = frame(&mut panel, vec![], none);
    click(
        &mut panel,
        label(&out, "粘贴为顶级项目"),
        egui::PointerButton::Primary,
    );
    assert_eq!(panel.db.projects.len(), before + 2);
    assert_eq!(
        panel
            .db
            .node(Target::project(panel.db.selected))
            .unwrap()
            .parent,
        None
    );
}

#[test]
fn inheritance_toggle_defaults_hidden_but_still_renders_on_click() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = ProjectPanel::load(dir.path().to_path_buf());
    let root = panel
        .agent_write(
            None,
            None,
            Some("父项目".into()),
            Some(props(&[("parent-key", "parent-value")])),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let child = panel
        .agent_write(
            None,
            Some(root),
            Some("子节点".into()),
            Some(props(&[("child-key", "child-value")])),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    panel.select(Target::project(child));
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let frame = |panel: &mut ProjectPanel, events: Vec<egui::Event>| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900., 650.))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    panel.show(ui);
                });
            },
        )
    };
    frame(&mut panel, vec![]);
    let out = frame(&mut panel, vec![]);
    assert!(out
        .shapes
        .iter()
        .any(|s| find(&s.shape, "child-key").is_some()));
    assert!(!out
        .shapes
        .iter()
        .any(|s| find(&s.shape, "parent-key").is_some()));
    let pos = label(&out, "显示继承属性");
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
    assert!(panel.show_inherited);
    let out = frame(&mut panel, vec![]);
    assert!(out
        .shapes
        .iter()
        .any(|s| find(&s.shape, "parent-key").is_some()));
    // Model/AI resolution is independent of visual toggle.
    assert!(panel.agent_read(child).unwrap()["properties"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["key"] == "parent-key"));
}

#[test]
fn project_context_menu_copies_subtree_text_without_overwriting_node_clipboard() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = ProjectPanel::load(dir.path().to_path_buf());
    let root = panel
        .agent_write(
            None,
            None,
            Some("主项目".into()),
            Some(props(&[("branch", "dev")])),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let child = panel
        .agent_write(
            None,
            Some(root),
            Some("服务".into()),
            Some(props(&[("路径", r"D:\code\service"), ("命令", "one\ntwo")])),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let other = panel
        .agent_write(
            None,
            None,
            Some("其他项目".into()),
            Some(props(&[("other", "not copied")])),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    panel.db.expanded.remove(&root);
    panel.copy_node(Target::project(other));
    let before = panel.db.clone();
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let none = egui::Modifiers::NONE;
    let frame = |panel: &mut ProjectPanel, events: Vec<egui::Event>| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900., 650.))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| panel.show(ui));
            },
        )
    };
    let click = |panel: &mut ProjectPanel, pos: egui::Pos2, button| {
        let mut commands = Vec::new();
        for pressed in [true, false] {
            let out = frame(
                panel,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers: none,
                    },
                ],
            );
            commands.extend(out.platform_output.commands);
        }
        commands
    };
    frame(&mut panel, vec![]);
    let out = frame(&mut panel, vec![]);
    click(
        &mut panel,
        label(&out, "主项目"),
        egui::PointerButton::Secondary,
    );
    let out = frame(&mut panel, vec![]);
    let commands = click(
        &mut panel,
        label(&out, "复制文本"),
        egui::PointerButton::Primary,
    );
    let text = commands
        .iter()
        .find_map(|cmd| match cmd {
            egui::OutputCommand::CopyText(text) => Some(text.as_str()),
            _ => None,
        })
        .expect("copy text command from actual context menu");
    assert_eq!(
        text,
        "[主项目]\nbranch = dev\n\n[主项目 / 服务]\n命令 = one\ntwo\n路径 = D:\\code\\service\n"
    );
    assert_eq!(panel.db, before);
    assert_eq!(panel.clipboard.as_ref().unwrap().nodes[0].id, other);
    assert!(panel.db.exists(Target::project(child)));
}

#[test]
fn subtree_text_respects_inheritance_and_global_reference_scope() {
    use super::super::clipboard::subtree_text;
    let mut db = super::ProjectDb::default();
    let parent = db.create_project("父").unwrap();
    let root = db
        .add(
            super::super::model::Area::Projects,
            Some(parent),
            "子",
            props(&[("name", "服务")]),
        )
        .unwrap();
    let leaf = db
        .add(
            super::super::model::Area::Projects,
            Some(root),
            "叶",
            props(&[("port", "8080")]),
        )
        .unwrap();
    db.props_mut(Target::project(parent))
        .unwrap()
        .insert("env".into(), "test".into());
    db.global = props(&[("endpoint", "localhost"), ("unreferenced", "hidden")]);
    db.set_public_reference(Target::project(root), "endpoint", true)
        .unwrap();
    let t = Target::project(root);
    let exact = subtree_text(&db, t, false).unwrap();
    assert_eq!(
        exact,
        "[父 / 子]\nname = 服务\n\n[父 / 子 / 叶]\nport = 8080\n"
    );
    let full = subtree_text(&db, t, true).unwrap();
    assert_eq!(full.matches("env = test").count(), 2);
    assert_eq!(full.matches("endpoint = localhost").count(), 2);
    assert!(!full.contains("unreferenced"));
    assert_eq!(
        subtree_text(&db, Target::project(GLOBAL), false).unwrap(),
        "[公共配置]\nendpoint = localhost\nunreferenced = hidden\n"
    );
    assert!(subtree_text(&db, Target::project(leaf + 1), false).is_err());
}

#[test]
fn project_property_drag_and_compact_copy_keep_same_data() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = ProjectPanel::load(dir.path().to_path_buf());
    let original = "long-multi-line-value-".repeat(30) + "\nlast";
    let id = panel
        .agent_write(
            None,
            None,
            Some("拖动测试".into()),
            Some(props(&[("long-key", &original)])),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let frame = |panel: &mut ProjectPanel, width: f32, events: Vec<egui::Event>| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(width, 700.),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    panel.show(ui);
                });
            },
        )
    };
    let pointer = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&mut panel, 1200., vec![]);
    let out = frame(&mut panel, 1200., vec![]);
    let value_header = label(&out, "值");
    let first = egui::pos2(value_header.x - 16., value_header.y);
    let start = panel.property_columns;
    frame(&mut panel, 1200., vec![egui::Event::PointerMoved(first)]);
    frame(&mut panel, 1200., vec![pointer(first, true)]);
    let moved = first + Vec2::new(50., 0.);
    frame(&mut panel, 1200., vec![egui::Event::PointerMoved(moved)]);
    frame(&mut panel, 1200., vec![pointer(moved, false)]);
    assert!(
        panel.property_columns[0] > start[0] + 0.02,
        "{:?}",
        panel.property_columns
    );
    // Second boundary also respects value/source minimums.
    let out = frame(&mut panel, 1200., vec![]);
    let source_header = label(&out, "来源");
    let second = egui::pos2(source_header.x - 22., source_header.y);
    let start = panel.property_columns;
    frame(&mut panel, 1200., vec![egui::Event::PointerMoved(second)]);
    frame(&mut panel, 1200., vec![pointer(second, true)]);
    let moved = second - Vec2::new(50., 0.);
    frame(&mut panel, 1200., vec![egui::Event::PointerMoved(moved)]);
    frame(&mut panel, 1200., vec![pointer(moved, false)]);
    assert!(
        panel.property_columns[1] < start[1] - 0.02,
        "{:?}",
        panel.property_columns
    );
    // Narrow fallback keeps the same data and exposes the copy action.
    frame(&mut panel, 320., vec![]);
    let out = frame(&mut panel, 320., vec![]);
    let _ = label(&out, "long-key");
    // The compact action strip is visible even without hover. Exercise
    // the real copy button rather than relying on tooltip timing.
    let copy = label(&out, "复制");
    frame(&mut panel, 320., vec![egui::Event::PointerMoved(copy)]);
    frame(&mut panel, 320., vec![pointer(copy, true)]);
    let out = frame(&mut panel, 320., vec![pointer(copy, false)]);
    assert!(out
        .platform_output
        .commands
        .iter()
        .any(|c| matches!(c,egui::OutputCommand::CopyText(text) if text==&original)));
    assert_eq!(
        key(&panel.db, Target::project(id), "long-key").value,
        original
    );
}

#[test]
fn project_property_click_select_then_enter_edits() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = ProjectPanel::load(dir.path().to_path_buf());
    panel
        .agent_write(
            None,
            None,
            Some("编辑测试".into()),
            Some(props(&[("edit-key", "edit-value")])),
        )
        .unwrap();
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let frame = |panel: &mut ProjectPanel, events: Vec<egui::Event>| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1000., 680.),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    panel.show(ui);
                });
            },
        )
    };
    frame(&mut panel, vec![]);
    let out = frame(&mut panel, vec![]);
    let row = label(&out, "edit-key");
    for pressed in [true, false] {
        frame(
            &mut panel,
            vec![
                egui::Event::PointerMoved(row),
                egui::Event::PointerButton {
                    pos: row,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    assert!(panel.selected_property.is_some());
    assert!(panel.draft.is_none());
    frame(
        &mut panel,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(panel.draft.as_ref().unwrap().key, "edit-key");
}

#[test]
fn project_tree_resize_stays_draggable_and_reflows() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = ProjectPanel::load(dir.path().to_path_buf());
    panel
        .agent_write(
            None,
            None,
            Some("项目树拖动".into()),
            Some(props(&[("key", "value")])),
        )
        .unwrap();
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let frame = |panel: &mut ProjectPanel, width: f32, events: Vec<egui::Event>| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(width, 700.),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    panel.show(ui);
                });
            },
        )
    };
    let pointer = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&mut panel, 1100., vec![]);
    frame(&mut panel, 1100., vec![]);
    let state = || {
        egui::containers::panel::PanelState::load(&ctx, egui::Id::new("project-inner-tree"))
            .unwrap()
            .rect
    };
    let before = state();
    let edge = egui::pos2(before.right(), before.center().y);
    frame(
        &mut panel,
        1100.,
        vec![egui::Event::PointerMoved(edge), pointer(edge, true)],
    );
    let moved = edge + Vec2::new(60., 0.);
    frame(&mut panel, 1100., vec![egui::Event::PointerMoved(moved)]);
    frame(&mut panel, 1100., vec![egui::Event::PointerMoved(moved)]);
    frame(&mut panel, 1100., vec![pointer(moved, false)]);
    assert!(
        state().width() > before.width() + 30.,
        "{:?} -> {:?}",
        before,
        state()
    );
    frame(&mut panel, 300., vec![]);
    let out = frame(&mut panel, 300., vec![]);
    assert!(out.shapes.iter().any(|s| find(&s.shape, "key").is_some()));
}
