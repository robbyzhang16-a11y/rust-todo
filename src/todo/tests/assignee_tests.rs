use super::*;
#[test]
fn legacy_data_defaults_to_empty_assignee_and_roundtrips() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("tasks.json");
    let mut db = Database::default();
    let mut task = Task::blank();
    task.title = "原有任务".into();
    task.description = "原描述".into();
    let id = db.upsert(task).unwrap();
    // A fixture in the old JSON format that never contained an assignee.
    let mut json = serde_json::to_value(&db).unwrap();
    json["tasks"][0].as_object_mut().unwrap().remove("assignee");
    fs::write(&p, serde_json::to_vec(&json).unwrap()).unwrap();
    let mut loaded = Database::load(&p).unwrap();
    assert_eq!(loaded.tasks[0].assignee, "");
    assert_eq!(loaded.tasks[0].id, id);
    let mut t = loaded.tasks[0].clone();
    t.assignee = "  张三  ".into();
    loaded.upsert(t).unwrap();
    loaded.save(&p).unwrap();
    let saved = Database::load(&p).unwrap();
    assert_eq!(saved.tasks[0].assignee, "张三");
    assert_eq!(saved.tasks[0].title, "原有任务");
    assert_eq!(saved.tasks[0].description, "原描述");
}
#[test]
fn instance_lock_excludes_second_writer_and_releases() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("tasks.json");
    let lock = lock_instance(&p).unwrap();
    assert!(
        lock_instance(&p).is_err(),
        "second writer must not load a stale task snapshot"
    );
    let mut db = Database::default();
    let mut t = Task::blank();
    t.title = "保留此任务".into();
    t.assignee = "李四".into();
    db.upsert(t).unwrap();
    db.save(&p).unwrap();
    drop(lock);
    let _next = lock_instance(&p).unwrap();
    assert_eq!(Database::load(&p).unwrap().tasks[0].assignee, "李四");
}
