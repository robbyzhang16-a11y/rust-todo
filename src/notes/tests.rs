//! Note-domain, persistence and UI regression tests from the pre-refactor workspace.
use super::{model::excerpt_for_selection, *};
use eframe::egui::{self, Rect, TextEdit, Vec2};
use std::fs;

#[test]
fn selected_reference_preserves_unicode_and_logical_lines() {
    let body = "第一行\n第二行🙂\n第三行\n";
    let e = excerpt_for_selection(3, "会议记录", body, 4, 9).unwrap();
    assert_eq!((e.start_line, e.end_line), (2, 2));
    assert_eq!(e.text, "第二行🙂\n");
    let e = excerpt_for_selection(3, "会议记录", body, 10, 5).unwrap();
    assert_eq!((e.start_line, e.end_line), (2, 3));
    assert_eq!(e.text, "二行🙂\n第");
    assert!(excerpt_for_selection(3, "会议记录", body, 2, 2).is_none());
    let e = excerpt_for_selection(4, "CRLF", "a\r\nb\r\nc", 3, 6).unwrap();
    assert_eq!((e.start_line, e.end_line), (2, 2));
    assert_eq!(e.text, "b\r\n");
}
#[test]
fn automatic_names_persist_per_day_after_rename_and_delete() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("notes.json");
    let mut db = NoteDb::default();
    let id = db.add("20261225", None, String::new()).unwrap();
    assert_eq!(db.notes[0].title, "20261225-1");
    db.notes[0].title = "改名".into();
    db.add("20261225", None, String::new()).unwrap();
    db.notes.retain(|n| n.id != id);
    db.notes.clear();
    db.save(&p).unwrap();
    let mut db = NoteDb::load(&p).unwrap();
    db.add("20261225", None, String::new()).unwrap();
    db.add("20261226", None, String::new()).unwrap();
    assert_eq!(db.notes[0].title, "20261225-3");
    assert_eq!(db.notes[1].title, "20261226-1");
}
#[test]
fn autosave_plain_text_and_tab_lifecycle() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.json");
    let mut ws = NoteWorkspace::load(path.clone());
    let ctx = Context::default();
    ws.new_note();
    let first = ws.db.active.unwrap();
    ws.db.notes[0].title = "接口记录".into();
    ws.db.notes[0].body = "# literal\n  **原文**\n".into();
    let now = Instant::now();
    ws.edit_changed(first, now);
    ws.auto_save(&ctx, now);
    assert_eq!(NoteDb::load(&path).unwrap().notes[0].body, "");
    ws.auto_save(&ctx, now + NOTE_AUTOSAVE_INTERVAL);
    assert_eq!(
        NoteDb::load(&path).unwrap().notes[0].body,
        "# literal\n  **原文**\n"
    );
    ws.new_note();
    let second = ws.db.active.unwrap();
    assert_ne!(first, second);
    ws.db.notes[1].body = "第二篇".into();
    ws.edit_changed(second, Instant::now());
    ws.navigate(Some(first));
    assert_eq!(NoteDb::load(&path).unwrap().notes[1].body, "第二篇");
    ws.navigate(Some(second));
    assert_eq!(ws.db.tabs, vec![first, second]);
    ws.close_tab(second);
    assert_eq!(NoteDb::load(&path).unwrap().notes.len(), 2);
    assert_eq!(ws.db.active, Some(first));
    ws.navigate(None);
    assert_eq!(ws.db.active, None);
    ws.navigate(Some(second));
    assert_eq!(ws.db.tabs, vec![first, second]);
    let mut reopened = NoteWorkspace::load(path.clone());
    assert_eq!(reopened.db.active, Some(second));
    assert_eq!(reopened.db.tabs, vec![first, second]);
    reopened.delete(second);
    assert_eq!(NoteDb::load(&path).unwrap().notes.len(), 1);
    assert_eq!(reopened.db.active, Some(first));
    assert!(reopened.can_restart());
}
#[test]
fn continuous_typing_saves_every_dirty_interval_and_clean_frames_do_not_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.json");
    let mut ws = NoteWorkspace::load(path.clone());
    let ctx = Context::default();
    ws.new_note();
    let id = ws.db.active.unwrap();
    let start = Instant::now();
    for seconds in 0..=4 {
        let now = start + Duration::from_secs(seconds);
        ws.db.notes[0].body.push('字');
        ws.edit_changed(id, now);
        assert_eq!(ws.next_save, Some(start + Duration::from_secs(5)));
        ws.auto_save(&ctx, now);
        assert_eq!(NoteDb::load(&path).unwrap().notes[0].body, "");
    }
    // Typing on the deadline still saves the latest content, rather than
    // delaying the first write until the user stops.
    let first_deadline = start + Duration::from_secs(5);
    ws.db.notes[0].body.push('字');
    ws.edit_changed(id, first_deadline);
    ws.auto_save(&ctx, first_deadline);
    assert_eq!(NoteDb::load(&path).unwrap().notes[0].body, "字".repeat(6));
    assert!(!ws.dirty);
    assert_eq!(ws.next_save, None);

    // A second uninterrupted batch receives its own fixed deadline.
    for seconds in 6..=10 {
        let now = start + Duration::from_secs(seconds);
        ws.db.notes[0].body.push('字');
        ws.edit_changed(id, now);
        assert_eq!(ws.next_save, Some(start + Duration::from_secs(11)));
        ws.auto_save(&ctx, now);
        assert_eq!(NoteDb::load(&path).unwrap().notes[0].body, "字".repeat(6));
    }
    ws.auto_save(&ctx, start + Duration::from_secs(11));
    assert_eq!(NoteDb::load(&path).unwrap().notes[0].body, "字".repeat(11));

    // Replacing a fixture file after a successful save makes any redundant
    // clean-state write observable without relying on timestamp granularity.
    fs::write(&path, "unchanged external fixture").unwrap();
    ws.auto_save(&ctx, start + Duration::from_secs(30));
    assert!(ws.flush());
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "unchanged external fixture"
    );
}

#[test]
fn automatic_save_failure_retains_text_and_retries_at_five_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.json");
    let blocked = dir.path().join("blocked");
    fs::write(&blocked, "keep").unwrap();
    let mut ws = NoteWorkspace::load(path.clone());
    let ctx = Context::default();
    ws.new_note();
    let id = ws.db.active.unwrap();
    let start = Instant::now();
    ws.db.notes[0].body = "不能丢失".into();
    ws.edit_changed(id, start);
    ws.path = blocked.join("notes.json");
    let deadline = start + NOTE_AUTOSAVE_INTERVAL;
    ws.auto_save(&ctx, deadline);
    assert!(ws.dirty);
    assert!(ws.error.is_some());
    assert_eq!(ws.next_save, Some(deadline + NOTE_AUTOSAVE_INTERVAL));
    ws.path = path.clone();
    ws.auto_save(&ctx, deadline + Duration::from_secs(4));
    assert_eq!(NoteDb::load(&path).unwrap().notes[0].body, "");
    ws.auto_save(&ctx, deadline + NOTE_AUTOSAVE_INTERVAL);
    assert_eq!(NoteDb::load(&path).unwrap().notes[0].body, "不能丢失");
    assert!(!ws.dirty);
    assert!(ws.error.is_none());
    assert_eq!(fs::read_to_string(blocked).unwrap(), "keep");
}

#[test]
fn editor_text_input_keeps_first_save_deadline_and_flush_preserves_latest_input() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.json");
    let mut ws = NoteWorkspace::load(path.clone());
    ws.new_note();
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let size = Vec2::new(1200., 760.);
    let frame = |ws: &mut NoteWorkspace, events: Vec<egui::Event>| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| ws.show(ctx),
        )
    };
    frame(&mut ws, vec![]);
    frame(&mut ws, vec![]);
    assert!(ctx.memory(|m| m.focused()).is_some());
    frame(&mut ws, vec![egui::Event::Text("第一段".into())]);
    let deadline = ws.next_save.expect("UI editor schedules the first save");
    frame(&mut ws, vec![egui::Event::Text("第二段".into())]);
    assert_eq!(ws.next_save, Some(deadline));
    assert_eq!(ws.db.notes[0].body, "第一段第二段");
    ws.auto_save(&ctx, deadline - Duration::from_millis(1));
    assert_eq!(NoteDb::load(&path).unwrap().notes[0].body, "");
    ws.auto_save(&ctx, deadline);
    assert_eq!(NoteDb::load(&path).unwrap().notes[0].body, "第一段第二段");

    frame(&mut ws, vec![egui::Event::Text("最后一段".into())]);
    assert!(ws.dirty);
    assert!(ws.flush(), "exit / upgrade flush must not wait for timer");
    assert_eq!(
        NoteDb::load(&path).unwrap().notes[0].body,
        "第一段第二段最后一段"
    );
    assert_eq!(ws.next_save, None);
}

#[test]
fn failed_write_keeps_editor_and_blocks_exit_until_retry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.json");
    let mut ws = NoteWorkspace::load(path.clone());
    ws.new_note();
    let id = ws.db.active.unwrap();
    ws.db.notes[0].body = "不能丢失".into();
    ws.edit_changed(id, Instant::now());
    let file = dir.path().join("file");
    fs::write(&file, "keep").unwrap();
    ws.path = file.join("notes.json");
    ws.close_tab(id);
    assert_eq!(ws.db.active, Some(id));
    assert!(!ws.can_restart());
    assert!(ws.error.is_some());
    ws.path = path.clone();
    assert!(ws.flush());
    ws.close_tab(id);
    assert_eq!(NoteDb::load(&path).unwrap().notes[0].body, "不能丢失");
    assert_eq!(fs::read_to_string(file).unwrap(), "keep");
}
#[test]
fn corrupt_notes_never_overwrite_original_and_task_file_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("notes.json");
    let task = dir.path().join("tasks.json");
    fs::write(&p, "bad").unwrap();
    fs::write(&task, "legacy-task-data").unwrap();
    let mut ws = NoteWorkspace::load(p.clone());
    assert!(ws.load_failed);
    ws.new_note();
    assert!(ws.db.notes.is_empty());
    assert_eq!(fs::read_to_string(&p).unwrap(), "bad");
    assert_eq!(fs::read_to_string(task).unwrap(), "legacy-task-data");
}
#[test]
fn ui_click_new_type_title_and_switch_tab() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.json");
    let mut ws = NoteWorkspace::load(path.clone());
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let size = Vec2::new(1200., 760.);
    let frame = |ws: &mut NoteWorkspace, events: Vec<egui::Event>| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| ws.show(ctx),
        )
    };
    fn find(shape: &egui::Shape, needle: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == needle => {
                Some(t.pos + t.galley.rect.size() * 0.5)
            }
            egui::Shape::Vec(v) => v.iter().find_map(|s| find(s, needle)),
            _ => None,
        }
    }
    let locate = |out: &egui::FullOutput, needle: &str| {
        out.shapes
            .iter()
            .find_map(|s| find(&s.shape, needle))
            .unwrap_or_else(|| panic!("missing UI text: {needle}"))
    };
    let click = |ws: &mut NoteWorkspace, pos: egui::Pos2| {
        for pressed in [true, false] {
            frame(
                ws,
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
    };
    frame(&mut ws, vec![]);
    let out = frame(&mut ws, vec![]);
    let new = locate(&out, "＋ 新建笔记");
    click(&mut ws, new);
    let id = ws.db.active.expect("new note opened by click");
    let out = frame(&mut ws, vec![]);
    let automatic = ws.db.notes[0].title.clone();
    assert!(automatic.ends_with("-1"));
    assert_eq!(automatic.len(), 10);
    let tab_pos = out
        .shapes
        .iter()
        .filter_map(|s| find(&s.shape, &automatic))
        .find(|p| p.y < 90.)
        .unwrap();
    click(&mut ws, tab_pos);
    click(&mut ws, tab_pos);
    frame(&mut ws, vec![]);
    assert_eq!(ws.rename_tab, Some(id), "double click starts inline rename");
    frame(&mut ws, vec![egui::Event::Text("中文标题".into())]);
    let renamed = format!("{automatic}中文标题");
    assert_eq!(
        ws.rename_text, renamed,
        "inline rename preserves prior title and appends"
    );
    assert_eq!(ws.db.notes[0].title, automatic, "draft has not committed");
    let out = frame(&mut ws, vec![]);
    let body = locate(&out, "在这里输入笔记…");
    click(&mut ws, body);
    frame(&mut ws, vec![egui::Event::Text("纯文本 **不渲染**".into())]);
    assert_eq!(ws.db.notes[0].body, "纯文本 **不渲染**");
    let out = frame(&mut ws, vec![]);
    let all = locate(&out, "全部笔记");
    let open = out
        .shapes
        .iter()
        .filter_map(|s| find(&s.shape, &renamed))
        .find(|p| p.y < 90.)
        .expect("horizontal open tab");
    assert!(
        open.x > all.x && open.x < new.x,
        "tab must be between all-notes and new: {all:?} {open:?} {new:?}"
    );
    click(&mut ws, all);
    assert!(ws.db.active.is_none());
    assert_eq!(NoteDb::load(&path).unwrap().notes[0].title, renamed);
    assert_eq!(
        NoteDb::load(&path).unwrap().notes[0].body,
        "纯文本 **不渲染**"
    );
    let out = frame(&mut ws, vec![]);
    // The title appears in both the open tab and the table row; select the row below the tab bar.
    let row = out
        .shapes
        .iter()
        .filter_map(|s| find(&s.shape, &renamed))
        .find(|p| p.y > 90.)
        .expect("note table row");
    click(&mut ws, row);
    assert_eq!(ws.db.active, Some(id));
    assert_eq!(ws.db.tabs, vec![id]);
}
#[test]
fn note_right_click_adds_only_selected_content_with_line_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let mut ws = NoteWorkspace::load(dir.path().join("notes.json"));
    ws.new_note();
    ws.db.notes[0].title = "会议记录".into();
    ws.db.notes[0].body = "第一行\n第二行\n第三行".into();
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let size = Vec2::new(1200., 760.);
    let frame = |ws: &mut NoteWorkspace, events: Vec<egui::Event>| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| ws.show(ctx),
        )
    };
    frame(&mut ws, vec![]);
    frame(&mut ws, vec![]);
    let id = ctx
        .memory(|m| m.focused())
        .expect("new note body has focus");
    let mut state = TextEdit::load_state(&ctx, id).unwrap();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(4),
            egui::text::CCursor::new(7),
        )));
    state.store(&ctx, id);
    let out = frame(&mut ws, vec![]);
    fn find(s: &egui::Shape, needle: &str) -> Option<egui::Pos2> {
        match s {
            egui::Shape::Text(t) if t.galley.text().contains(needle) => {
                Some(t.pos + Vec2::new(20., 18.))
            }
            egui::Shape::Vec(v) => v.iter().find_map(|x| find(x, needle)),
            _ => None,
        }
    }
    let pos = out
        .shapes
        .iter()
        .find_map(|s| find(&s.shape, "第一行"))
        .expect("note body text");
    for pressed in [true, false] {
        frame(
            &mut ws,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    let out = frame(&mut ws, vec![]);
    fn menu(s: &egui::Shape) -> Option<egui::Pos2> {
        match s {
            egui::Shape::Text(t) if t.galley.text() == "添加到 AI" => {
                Some(t.pos + t.galley.rect.size() * 0.5)
            }
            egui::Shape::Vec(v) => v.iter().find_map(menu),
            _ => None,
        }
    }
    let click = out
        .shapes
        .iter()
        .find_map(|s| menu(&s.shape))
        .expect("add to AI context menu");
    for pressed in [true, false] {
        frame(
            &mut ws,
            vec![
                egui::Event::PointerMoved(click),
                egui::Event::PointerButton {
                    pos: click,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    let excerpt = ws.take_ai_excerpt().expect("selected content attached");
    assert_eq!(excerpt.title, "会议记录");
    assert_eq!((excerpt.start_line, excerpt.end_line), (2, 2));
    assert_eq!(excerpt.text, "第二行");
}

fn find_label(shape: &egui::Shape, needle: &str) -> Option<egui::Pos2> {
    match shape {
        egui::Shape::Text(t) if t.galley.text() == needle => {
            Some(t.pos + t.galley.rect.size() * 0.5)
        }
        egui::Shape::Vec(v) => v.iter().find_map(|s| find_label(s, needle)),
        _ => None,
    }
}
fn label_pos(out: &egui::FullOutput, needle: &str) -> egui::Pos2 {
    out.shapes
        .iter()
        .find_map(|s| find_label(&s.shape, needle))
        .unwrap_or_else(|| panic!("missing UI label: {needle}"))
}

#[test]
fn all_open_tabs_wrap_and_keep_new_note_accessible() {
    let dir = tempfile::tempdir().unwrap();
    let mut ws = NoteWorkspace::load(dir.path().join("notes.json"));
    for i in 0..12 {
        ws.db
            .add("20261225", Some(format!("Tab {i}")), "body".into())
            .unwrap();
    }
    ws.mark_dirty(Instant::now());
    assert!(ws.flush());
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let size = Vec2::new(610., 720.);
    let draw = |ws: &mut NoteWorkspace| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |ctx| ws.show(ctx),
        )
    };
    draw(&mut ws);
    let out = draw(&mut ws);
    let new = label_pos(&out, "＋ 新建笔记");
    let all = label_pos(&out, "全部笔记");
    let mut positions = vec![];
    for i in 0..12 {
        let title = format!("Tab {i}");
        let (clip, pos) = out
            .shapes
            .iter()
            .find_map(|s| find_label(&s.shape, &title).map(|pos| (s.clip_rect, pos)))
            .unwrap_or_else(|| panic!("missing wrapped tab {title}"));
        assert!(
            clip.contains(pos),
            "tab is clipped: {title} {pos:?} {clip:?}"
        );
        assert!(
            pos.x > 0. && pos.x < new.x && pos.y < size.y,
            "in-bounds tab: {title} {pos:?}"
        );
        positions.push(pos);
    }
    assert!(
        positions.iter().any(|p| p.y > all.y + 25.),
        "expected multiple rows"
    );
    for (i, a) in positions.iter().enumerate() {
        assert!(
            positions
                .iter()
                .skip(i + 1)
                .all(|b| (a.y - b.y).abs() > 20. || (a.x - b.x).abs() > 100.),
            "tabs overlap"
        );
    }
}

#[test]
fn all_notes_search_and_delete_closes_tab_without_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.json");
    let mut ws = NoteWorkspace::load(path.clone());
    let first = ws
        .db
        .add("20261225", Some("Unrelated".into()), "其他内容".into())
        .unwrap();
    let target = ws
        .db
        .add(
            "20261225",
            Some("Target".into()),
            "第一行\nAPI_ENDPOINT".into(),
        )
        .unwrap();
    ws.mark_dirty(Instant::now());
    assert!(ws.flush());
    ws.navigate(None);
    assert!(note_matches(&ws.db.notes[1], "api_endpoint"));
    assert!(note_matches(&ws.db.notes[1], "target"));
    assert!(!note_matches(&ws.db.notes[0], "api_endpoint"));
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let size = Vec2::new(900., 690.);
    let frame = |ws: &mut NoteWorkspace, events: Vec<egui::Event>| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| ws.show(ctx),
        )
    };
    frame(&mut ws, vec![]);
    let out = frame(&mut ws, vec![]);
    let search = label_pos(&out, "搜索所有笔记标题或正文…");
    let click = |ws: &mut NoteWorkspace, pos: egui::Pos2| {
        for pressed in [true, false] {
            frame(
                ws,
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
    };
    click(&mut ws, search);
    frame(&mut ws, vec![egui::Event::Text("api_endpoint".into())]);
    assert_eq!(ws.search, "api_endpoint");
    let out = frame(&mut ws, vec![]);
    assert!(out
        .shapes
        .iter()
        .any(|s| find_label(&s.shape, "找到 1 篇笔记").is_some()));
    let delete = label_pos(&out, "删除");
    click(&mut ws, delete);
    assert!(ws.confirm_delete.is_none());
    assert!(ws.db.active.is_none());
    assert_eq!(ws.db.tabs, vec![first]);
    assert!(!ws.db.notes.iter().any(|n| n.id == target));
    let disk = NoteDb::load(&path).unwrap();
    assert_eq!(disk.tabs, vec![first]);
    assert_eq!(disk.notes.len(), 1);
}

#[test]
fn control_q_and_bash_menu_preserve_selected_multiline_text() {
    let dir = tempfile::tempdir().unwrap();
    let mut ws = NoteWorkspace::load(dir.path().join("notes.json"));
    ws.new_note();
    ws.db.notes[0].title = "脚本".into();
    let selected = concat!("printf '%s' ", "\\", "\n", "  '你好'\n");
    ws.db.notes[0].body = format!("前言\n{selected}后记");
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let size = Vec2::new(1200., 760.);
    let frame = |ws: &mut NoteWorkspace, events: Vec<egui::Event>, modifiers: egui::Modifiers| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                modifiers,
                ..Default::default()
            },
            |ctx| ws.show(ctx),
        )
    };
    let none = egui::Modifiers::NONE;
    let ctrl = egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    frame(&mut ws, vec![], none);
    frame(&mut ws, vec![], none);
    let edit_id = ctx.memory(|m| m.focused()).expect("body focused");
    let select = || {
        let mut state = TextEdit::load_state(&ctx, edit_id).unwrap();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(3),
                egui::text::CCursor::new(3 + selected.chars().count()),
            )));
        state.store(&ctx, edit_id);
    };
    select();
    frame(
        &mut ws,
        vec![egui::Event::Key {
            key: egui::Key::Q,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: ctrl,
        }],
        ctrl,
    );
    let excerpt = ws.take_ai_excerpt().expect("Ctrl+Q attaches selection");
    assert_eq!(excerpt.text, selected);
    assert_eq!((excerpt.start_line, excerpt.end_line), (2, 3));
    assert!(ws.take_bash_command().is_none());
    frame(
        &mut ws,
        vec![egui::Event::Key {
            key: egui::Key::Q,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: ctrl,
        }],
        none,
    );
    select();
    let out = frame(&mut ws, vec![], none);
    let pos = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text().contains("前言") => {
                Some(t.pos + Vec2::new(15., 12.))
            }
            _ => None,
        })
        .expect("body text");
    for pressed in [true, false] {
        frame(
            &mut ws,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: none,
                },
            ],
            none,
        );
    }
    let out = frame(&mut ws, vec![], none);
    let bash = label_pos(&out, "在 Bash 中执行");
    assert!(
        ws.take_bash_command().is_none(),
        "opening the menu cannot run a command"
    );
    for pressed in [true, false] {
        frame(
            &mut ws,
            vec![
                egui::Event::PointerMoved(bash),
                egui::Event::PointerButton {
                    pos: bash,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: none,
                },
            ],
            none,
        );
    }
    assert_eq!(ws.take_bash_command().as_deref(), Some(selected));
    assert!(ws.take_bash_command().is_none());
    assert!(ws.take_ai_excerpt().is_none());
}

#[test]
fn note_pages_render_at_window_minimum_and_regular_size() {
    let dir = tempfile::tempdir().unwrap();
    let mut ws = NoteWorkspace::load(dir.path().join("notes.json"));
    ws.new_note();
    let id = ws.db.active.unwrap();
    ws.db.notes[0].title = "会议记录".into();
    ws.db.notes[0].body = "纯文本 # * **".into();
    ws.edit_changed(id, Instant::now());
    ws.flush();
    ws.new_note();
    ws.navigate(Some(id));
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    for size in [Vec2::new(995., 650.), Vec2::new(1360., 860.)] {
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |ctx| ws.show(ctx),
        );
        assert!(!out.shapes.is_empty());
        assert!(!ctx.tessellate(out.shapes, out.pixels_per_point).is_empty());
    }
    ws.navigate(None);
    let out = ctx.run(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(1360., 860.),
            )),
            ..Default::default()
        },
        |ctx| ws.show(ctx),
    );
    assert!(!out.shapes.is_empty());
}

#[test]
fn invalid_note_rename_does_not_block_navigation_and_preserves_body() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.json");
    let mut ws = NoteWorkspace::load(path.clone());
    ws.new_note();
    let first = ws.db.active.unwrap();
    let original = ws.db.notes[0].title.clone();
    ws.new_note();
    let second = ws.db.active.unwrap();
    let ctx = Context::default();

    ws.begin_rename(first);
    ws.rename_text.clear();
    ws.db.notes[0].body = "保存正文".into();
    let now = Instant::now();
    ws.edit_changed(first, now);
    // The body still autosaves while an invalid rename is being edited.
    ws.auto_save(&ctx, now + NOTE_AUTOSAVE_INTERVAL);
    let disk = NoteDb::load(&path).unwrap();
    assert_eq!(disk.notes[0].title, original);
    assert_eq!(disk.notes[0].body, "保存正文");
    assert_eq!(ws.rename_tab, Some(first));

    ws.db.notes[0].body.push_str("和最新输入");
    ws.edit_changed(first, Instant::now());
    ws.navigate(Some(second));
    assert_eq!(ws.db.active, Some(second));
    assert_eq!(ws.rename_tab, None);
    let disk = NoteDb::load(&path).unwrap();
    assert_eq!(disk.notes[0].title, original);
    assert_eq!(disk.notes[0].body, "保存正文和最新输入");

    for invalid in ["  ".to_owned(), "多行\n名称".to_owned(), "长".repeat(201)] {
        ws.begin_rename(first);
        ws.rename_text = invalid;
        assert!(ws.can_leave(), "module switch must not be blocked");
        assert_eq!(ws.rename_tab, None);
        assert_eq!(ws.db.notes[0].title, original);
        assert!(ws.error.is_none());
    }
    ws.begin_rename(first);
    ws.rename_text = "有效名称".into();
    assert!(ws.can_leave());
    assert_eq!(NoteDb::load(&path).unwrap().notes[0].title, "有效名称");
    ws.begin_rename(first);
    ws.rename_text = "不要保存".into();
    ws.cancel_rename();
    assert_eq!(ws.db.notes[0].title, "有效名称");
}

#[test]
fn invalid_rename_ui_enter_escape_and_switch_tabs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.json");
    let mut ws = NoteWorkspace::load(path.clone());
    ws.new_note();
    let id = ws.db.active.unwrap();
    let original = ws.db.notes[0].title.clone();
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let frame = |ws: &mut NoteWorkspace, events: Vec<egui::Event>| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1200., 760.),
                )),
                events,
                ..Default::default()
            },
            |ctx| ws.show(ctx),
        )
    };
    let key = |key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    ws.begin_rename(id);
    frame(&mut ws, vec![]);
    frame(&mut ws, vec![]);
    // Use the live editor cursor state to replace the entire draft with nothing.
    let editor = ctx.memory(|m| m.focused()).expect("rename editor focus");
    let mut state = TextEdit::load_state(&ctx, editor).unwrap();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::new(original.chars().count()),
        )));
    state.store(&ctx, editor);
    frame(&mut ws, vec![key(egui::Key::Backspace)]);
    assert!(ws.rename_text.is_empty());
    let out = frame(&mut ws, vec![]);
    label_pos(&out, model::NOTE_TITLE_ERROR);
    frame(&mut ws, vec![key(egui::Key::Enter)]);
    assert_eq!(ws.rename_tab, Some(id), "let user correct invalid name");
    assert_eq!(ws.db.notes[0].title, original);
    frame(&mut ws, vec![key(egui::Key::Escape)]);
    assert_eq!(ws.rename_tab, None);
    assert_eq!(ws.db.notes[0].title, original);

    // Enter a new invalid draft then click the real all-notes tab.
    ws.begin_rename(id);
    ws.rename_text = " ".into();
    frame(&mut ws, vec![]);
    let out = frame(&mut ws, vec![]);
    let all = label_pos(&out, "全部笔记");
    for pressed in [true, false] {
        frame(
            &mut ws,
            vec![
                egui::Event::PointerMoved(all),
                egui::Event::PointerButton {
                    pos: all,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    assert_eq!(ws.db.active, None);
    assert_eq!(ws.rename_tab, None);
    let out = frame(&mut ws, vec![]);
    assert!(!out
        .shapes
        .iter()
        .any(|s| find_label(&s.shape, model::NOTE_TITLE_ERROR).is_some()));
    assert_eq!(NoteDb::load(&path).unwrap().notes[0].title, original);
}
