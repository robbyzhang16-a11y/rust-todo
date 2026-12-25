use super::*;
#[test]
fn save_reload_and_edit() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("tasks.json");
    let mut db = Database::default();
    let mut t = Task::blank();
    t.title = "  修复接口  ".into();
    t.description = "**测试**".into();
    t.status = Status::Blocked;
    t.due = Some("2026-12-24".into());
    let id = db.upsert(t).unwrap();
    db.save(&p).unwrap();
    let mut db = Database::load(&p).unwrap();
    assert_eq!(db.tasks[0].title, "修复接口");
    assert_eq!(db.tasks[0].id, id);
    let mut t = db.tasks[0].clone();
    t.set_status(Status::Done);
    db.upsert(t).unwrap();
    db.save(&p).unwrap();
    assert!(Database::load(&p).unwrap().tasks[0].completed_at.is_some());
    db.tasks.clear();
    db.save(&p).unwrap();
    assert!(Database::load(&p).unwrap().tasks.is_empty());
}
#[test]
fn dates_and_validation() {
    assert!(normalize_due("2026-02-29").is_err());
    assert!(normalize_due("2024-02-29").is_ok());
    assert!(normalize_due("").unwrap().is_none());
    assert_eq!(
        normalize_due("2026-12-24 9:30").unwrap(),
        Some("2026-12-24 09:30".into())
    );
    let mut db = Database::default();
    assert!(db.upsert(Task::blank()).is_err());
}
#[test]
fn completion_and_overdue() {
    let now = Local
        .with_ymd_and_hms(2026, 12, 24, 12, 0, 0)
        .single()
        .unwrap();
    let mut t = Task::blank();
    t.due = Some("2026-12-24".into());
    assert!(!t.overdue(now));
    assert!(t.due_today(now));
    t.due = Some("2026-12-24 09:00".into());
    assert!(t.overdue(now));
    t.set_status(Status::Done);
    assert!(!t.overdue(now));
    t.set_status(Status::Blocked);
    assert!(t.completed_at.is_none());
}
#[test]
fn multi_status_filter() {
    let mut f = StatusFilter::default();
    assert!(!f.all());
    assert!(f.matches(Status::Todo) && f.matches(Status::Doing) && f.matches(Status::Blocked));
    assert!(!f.matches(Status::Done));
    f.set_all(false);
    assert!(!f.matches(Status::Todo));
    *f.selected_mut(Status::Doing) = true;
    *f.selected_mut(Status::Blocked) = true;
    assert!(f.matches(Status::Doing) && f.matches(Status::Blocked));
    assert!(!f.matches(Status::Done));
    assert_eq!(f.label(), "进行中、阻塞");
    f.set_all(true);
    assert!(f.all());
    assert_eq!(f.label(), "全部状态");
}
#[test]
fn corrupt_file_refused() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("tasks.json");
    fs::write(&p, "broken").unwrap();
    assert!(Database::load(&p).is_err());
    assert_eq!(fs::read_to_string(&p).unwrap(), "broken");
}
