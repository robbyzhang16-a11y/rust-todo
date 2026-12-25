use super::*;

fn app(path: PathBuf, db: Database) -> TodoApp {
    {
        let mut a = crate::app::test_app(Module::Todo, path.parent().unwrap().to_path_buf(), db);
        a.todo.path = path;
        a
    }
}
#[test]
fn upgrade_preparation_recovers_invalid_task_and_unsent_quick_add_without_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.json");
    let mut db = Database::default();
    let mut task = Task::blank();
    task.title = "原任务".into();
    let id = db.upsert(task).unwrap();
    db.save(&path).unwrap();
    let mut app = app(path.clone(), db);
    app.notes = NoteWorkspace::load(dir.path().join("notes.json"));
    app.project = ProjectPanel::load(dir.path().to_path_buf());
    app.chat = ChatPanel::load(dir.path().to_path_buf());
    app.right = RightWorkspace::load(dir.path());
    app.todo.open(id);
    let draft = app.todo.draft.as_mut().unwrap();
    draft.task.description = "尚未提交的编辑".into();
    draft.due = "2026-".into();
    app.todo.quick_add = "另一个草稿".into();
    app.todo.quick_open = true;
    app.todo.confirm_delete = true;
    app.right.open_settings(&mut app.chat);
    assert!(
        app.prepare_update_restart().is_ok(),
        "uncommitted edits and open settings do not delay restart"
    );
    let db = Database::load(&path).unwrap();
    assert_eq!(db.tasks.len(), 1);
    assert!(db.tasks[0].description.is_empty());
    let recovery =
        take_update_draft::<TodoRecovery>(&path.with_file_name("todo-update-draft.json")).unwrap();
    let (draft, quick, opened) = recovery.restore();
    let draft = draft.unwrap();
    assert_eq!(draft.task.id, id);
    assert_eq!(draft.task.description, "尚未提交的编辑");
    assert_eq!(draft.due, "2026-");
    assert!(draft.dirty());
    assert_eq!(quick, "另一个草稿");
    assert!(opened);
}
#[test]
fn ai_tool_writes_use_current_db_and_preserve_user_edits() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("tasks.json");
    let mut app = app(path.clone(), Database::default());
    app.notes = NoteWorkspace::empty(d.path().join("notes.json"));
    let res = app
        .agent_tool(ToolOp::CreateTask {
            title: "AI任务".into(),
            description: None,
            assignee: Some("张三".into()),
            priority: Some("High".into()),
            due: None,
        })
        .unwrap();
    let id = res["id"].as_u64().unwrap();
    app.todo.open(id);
    app.todo.draft.as_mut().unwrap().task.description = "手动修改".into();
    app.agent_tool(ToolOp::UpdateTask {
        id,
        title: None,
        description: None,
        assignee: None,
        status: Some("Blocked".into()),
        priority: None,
        due: None,
    })
    .unwrap();
    assert_eq!(
        app.todo.draft.as_ref().unwrap().task.status,
        Status::Blocked
    );
    let db = Database::load(&path).unwrap();
    assert_eq!(db.tasks[0].description, "手动修改");
    assert_eq!(db.tasks[0].assignee, "张三");
    assert!(app
        .agent_tool(ToolOp::UpdateTask {
            id,
            title: None,
            description: None,
            assignee: None,
            status: Some("invalid".into()),
            priority: None,
            due: None
        })
        .is_err());
    let note = app
        .agent_tool(ToolOp::WriteNote {
            id: None,
            title: None,
            body: Some("会议记录".into()),
        })
        .unwrap();
    let id = note["id"].as_u64().unwrap();
    assert_eq!(
        app.agent_tool(ToolOp::ReadNote { id }).unwrap()["body"],
        "会议记录"
    );
    assert_eq!(Database::load(&path).unwrap().tasks.len(), 1);
}
#[test]
fn project_agent_bridge_persists_project_nodes_and_preserves_other_data() {
    let d = tempfile::tempdir().unwrap();
    let mut app = app(d.path().join("tasks.json"), Database::default());
    app.project = ProjectPanel::load(d.path().to_path_buf());
    let created = app
        .agent_tool(ToolOp::WriteProject {
            id: None,
            parent: None,
            title: Some("消息平台".into()),
            properties: Some([("部署目录".into(), "/opt/test".into())].into()),
        })
        .unwrap();
    let id = created["id"].as_u64().expect("created project ID");
    let child = app
        .agent_tool(ToolOp::WriteProject {
            id: None,
            parent: Some(id),
            title: Some("测试环境".into()),
            properties: Some([("数据库".into(), "sandbox".into())].into()),
        })
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let read = app
        .agent_tool(ToolOp::ReadProject { id: child })
        .unwrap()
        .to_string();
    assert!(read.contains("测试环境") && read.contains("sandbox") && read.contains("/opt/test"));
    assert!(app
        .agent_tool(ToolOp::ListProjects {
            query: "消息平台".into()
        })
        .unwrap()
        .to_string()
        .contains("消息平台"));
    assert!(app.project.flush());
    let mut reopened = ProjectPanel::load(d.path().to_path_buf());
    let result = reopened.agent_read(child).unwrap().to_string();
    assert!(result.contains("sandbox"));
    assert!(!d.path().join("tasks.json").exists());
}
#[test]
fn debounce_creates_task_and_saves_all_fields_without_button() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.json");
    let mut a = app(path.clone(), Database::default());
    a.todo.new_task();
    let now = Instant::now();
    a.todo.auto_save_at(now);
    assert!(!path.exists());
    {
        let d = a.todo.draft.as_mut().unwrap();
        d.task.title = "  测试任务 ".into();
        d.task.assignee = "  张三 ".into();
        d.task.description = "**测试**".into();
        d.task.status = Status::Doing;
        d.task.priority = Priority::High;
        d.due = "2026-12-24 9:30".into();
    }
    a.todo.auto_save_at(now);
    a.todo.auto_save_at(now + Duration::from_millis(399));
    assert!(!path.exists());
    a.todo.auto_save_at(now + AUTO_SAVE_DELAY);
    let db = Database::load(&path).unwrap();
    assert_eq!(db.tasks.len(), 1);
    let t = &db.tasks[0];
    assert_eq!(t.title, "测试任务");
    assert_eq!(t.assignee, "张三");
    assert_eq!(t.description, "**测试**");
    assert_eq!(t.status, Status::Doing);
    assert_eq!(t.priority, Priority::High);
    assert_eq!(t.due.as_deref(), Some("2026-12-24 09:30"));
    let id = t.id;
    assert!(!a.todo.draft.as_ref().unwrap().dirty());
    assert_eq!(a.todo.draft.as_ref().unwrap().task.title, "  测试任务 ");
    assert_eq!(a.todo.draft.as_ref().unwrap().task.assignee, "  张三 ");
    assert_eq!(a.todo.draft.as_ref().unwrap().due, "2026-12-24 9:30");
    a.todo.auto_save_at(now + Duration::from_secs(5));
    assert_eq!(
        Database::load(&path).unwrap().tasks[0].updated_at,
        t.updated_at
    );
    {
        let d = a.todo.draft.as_mut().unwrap();
        d.task.status = Status::Done;
        d.due.clear();
        d.task.description.push_str(" 已完成");
    }
    let n = now + Duration::from_secs(6);
    a.todo.auto_save_at(n);
    a.todo.auto_save_at(n + AUTO_SAVE_DELAY);
    let db = Database::load(&path).unwrap();
    assert_eq!(db.tasks.len(), 1);
    assert_eq!(db.tasks[0].id, id);
    assert_eq!(db.tasks[0].status, Status::Done);
    assert!(db.tasks[0].completed_at.is_some());
    assert!(db.tasks[0].due.is_none());
}
#[test]
fn switching_flushes_and_invalid_edits_are_not_discarded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.json");
    let mut db = Database::default();
    let mut a = Task::blank();
    a.title = "A".into();
    let first = db.upsert(a).unwrap();
    let mut b = Task::blank();
    b.title = "B".into();
    let second = db.upsert(b).unwrap();
    db.save(&path).unwrap();
    let mut app = app(path.clone(), db);
    app.todo.open(first);
    app.todo.draft.as_mut().unwrap().task.description = "新描述".into();
    app.todo.open(second);
    assert_eq!(app.todo.draft.as_ref().unwrap().task.id, second);
    assert_eq!(
        Database::load(&path).unwrap().tasks[0].description,
        "新描述"
    );
    app.todo.draft.as_mut().unwrap().due = "bad-date".into();
    app.todo.open(first);
    assert_eq!(app.todo.draft.as_ref().unwrap().task.id, second);
    assert!(app.todo.draft.as_ref().unwrap().save_failed());
    assert!(Database::load(&path).unwrap().tasks[1].due.is_none());
    app.todo.draft.as_mut().unwrap().due = "2026-12-25".into();
    app.todo.open(first);
    assert_eq!(app.todo.draft.as_ref().unwrap().task.id, first);
    assert_eq!(
        Database::load(&path).unwrap().tasks[1].due.as_deref(),
        Some("2026-12-25")
    );
}
#[test]
fn failed_write_retains_draft_and_retry_saves() {
    let dir = tempfile::tempdir().unwrap();
    let bad_parent = dir.path().join("not-a-directory");
    std::fs::write(&bad_parent, "keep").unwrap();
    let mut a = app(bad_parent.join("tasks.json"), Database::default());
    a.todo.new_task();
    a.todo.draft.as_mut().unwrap().task.title = "不能丢失".into();
    assert!(!a.todo.can_switch());
    assert!(a.todo.draft.as_ref().unwrap().dirty());
    assert!(a.todo.draft.as_ref().unwrap().save_failed());
    assert_eq!(std::fs::read_to_string(&bad_parent).unwrap(), "keep");
    a.todo.path = dir.path().join("valid.json");
    assert!(a.todo.save_draft());
    assert!(!a.todo.draft.as_ref().unwrap().dirty());
    assert_eq!(
        Database::load(&a.todo.path).unwrap().tasks[0].title,
        "不能丢失"
    );
}
