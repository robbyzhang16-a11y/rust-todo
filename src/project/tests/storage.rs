//! Corrupt data, autosave, legacy schema compatibility, and restart recovery.
use super::super::{
    model::{Node, ProjectDb, Target, Template, GLOBAL},
    storage::Recovery,
    Dialog, ProjectPanel, PropAction,
};
use super::props;
use crate::storage::AUTO_SAVE_DELAY;
use eframe::egui::Context;
use std::{fs, time::Instant};

#[test]
fn legacy_templates_retained_through_project_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("projects.json");
    let mut db = ProjectDb::default();
    let tid = db.alloc().unwrap();
    let child = db.alloc().unwrap();
    db.templates.push(Template {
        id: tid,
        nodes: vec![
            Node {
                id: tid,
                parent: None,
                name: "旧模板".into(),
                properties: props(&[("配置", "保留")]),
                public_keys: Default::default(),
            },
            Node {
                id: child,
                parent: Some(tid),
                name: "子节点".into(),
                properties: props(&[("键", "值")]),
                public_keys: Default::default(),
            },
        ],
    });
    db.save(&path).unwrap();
    let legacy = db.templates.clone();
    let mut panel = ProjectPanel::load(dir.path().to_path_buf());
    let p = panel
        .agent_write(None, None, Some("新项目".into()), None)
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    assert!(p > child);
    panel.copy_node(Target::project(p));
    panel.paste_node(None);
    assert_eq!(ProjectDb::load(&path).unwrap().templates, legacy);
    assert_eq!(panel.agent_list("").unwrap()["total"], 3);
}
#[test]
fn atomic_autosave_delete_and_invalid_file_protection() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = ProjectPanel::load(dir.path().to_path_buf());
    let root = panel
        .agent_write(None, None, Some("root".into()), None)
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let child = panel
        .agent_write(
            None,
            Some(root),
            Some("child".into()),
            Some(props(&[("K", "old")])),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let target = Target::project(child);
    panel.prop_action(target, PropAction::Edit("K".into(), "old".into()));
    panel.draft.as_mut().unwrap().value = "new\n世界".into();
    panel.observe_draft();
    panel.auto_save(&Context::default(), Instant::now() + AUTO_SAVE_DELAY);
    assert_eq!(
        ProjectDb::load(&panel.path).unwrap().props(target).unwrap()["K"],
        "new\n世界"
    );
    panel.draft.as_mut().unwrap().key = "".into();
    panel.observe_draft();
    assert!(!panel.flush());
    assert_eq!(
        ProjectDb::load(&panel.path).unwrap().props(target).unwrap()["K"],
        "new\n世界"
    );
    panel.draft.as_mut().unwrap().key = "renamed".into();
    assert!(panel.flush());
    panel.draft = None;
    assert!(!panel.db.props(target).unwrap().contains_key("K"));
    panel
        .apply_dialog(&Dialog::Delete {
            target: Target::project(root),
        })
        .unwrap();
    let disk = ProjectDb::load(&panel.path).unwrap();
    assert!(disk.projects.is_empty());
    assert_eq!(disk.selected, GLOBAL);
    fs::write(&panel.path, "invalid json").unwrap();
    let mut protected = ProjectPanel::load(dir.path().to_path_buf());
    assert!(protected.load_failed);
    assert!(protected
        .agent_write(None, None, Some("no".into()), None)
        .is_err());
    assert_eq!(fs::read_to_string(&panel.path).unwrap(), "invalid json");
}
#[test]
fn forced_update_preserves_invalid_draft_and_dialog_cancels_delete() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = ProjectPanel::load(dir.path().to_path_buf());
    let p = panel
        .agent_write(
            None,
            None,
            Some("P".into()),
            Some(props(&[("existing", "saved")])),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let t = Target::project(p);
    panel.prop_action(t, PropAction::Add);
    panel.draft.as_mut().unwrap().value = "未保存键值".into();
    panel.observe_draft();
    assert!(!panel.flush());
    assert!(panel.prepare_update_restart());
    assert!(Recovery::path(&panel.path).exists());
    let mut loaded = ProjectPanel::load(dir.path().to_path_buf());
    assert!(loaded.has_pending_recovery());
    assert_eq!(loaded.draft.as_ref().unwrap().value, "未保存键值");
    loaded.draft.as_mut().unwrap().key = "restored".into();
    assert!(loaded.flush());
    assert!(!Recovery::path(&loaded.path).exists());
    assert_eq!(
        ProjectDb::load(&loaded.path).unwrap().props(t).unwrap()["restored"],
        "未保存键值"
    );
    loaded.draft = None;
    loaded.begin_dialog(Dialog::Rename {
        target: t,
        name: "尚未提交".into(),
    });
    assert!(loaded.prepare_update_restart());
    let mut reopened = ProjectPanel::load(dir.path().to_path_buf());
    assert!(matches!(&reopened.dialog,Some(Dialog::Rename{name,..}) if name=="尚未提交"));
    assert_eq!(reopened.db.title(t), "P");
    reopened.dialog = Some(Dialog::Delete { target: t });
    assert!(reopened.prepare_update_restart());
    assert!(reopened.dialog.is_none());
    let again = ProjectPanel::load(dir.path().to_path_buf());
    assert!(again.dialog.is_none());
    assert!(again.db.exists(t));
}
#[test]
fn canceled_restart_clears_new_recovery_but_retains_editor() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = ProjectPanel::load(dir.path().to_path_buf());
    panel.new_project();
    if let Some(Dialog::CreateProject { name }) = panel.dialog.as_mut() {
        *name = "尚未提交".into();
    }
    assert!(panel.prepare_update_restart());
    assert!(Recovery::path(&panel.path).exists());
    assert!(panel.cancel_update_restart());
    assert!(!Recovery::path(&panel.path).exists());
    assert!(matches!(&panel.dialog,Some(Dialog::CreateProject{name}) if name=="尚未提交"));
    assert!(ProjectPanel::load(dir.path().to_path_buf())
        .dialog
        .is_none());
}

#[test]
fn older_project_files_preserve_local_and_global_data_but_do_not_auto_link() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("projects.json");
    // v1.6.0 and older project nodes did not include public_keys.
    fs::write(&path,r#"{"schema_version":1,"next_id":3,"global":{"public":"live"},"projects":[{"id":1,"parent":null,"name":"old","properties":{"local":"keep"}},{"id":2,"parent":1,"name":"child","properties":{}}],"templates":[],"selected":1,"expanded":[1]}"#).unwrap();
    let mut panel = ProjectPanel::load(dir.path().to_path_buf());
    let t = Target::project(1);
    let child = Target::project(2);
    assert!(!panel.load_failed);
    assert_eq!(panel.db.global["public"], "live");
    assert_eq!(panel.db.props(t).unwrap()["local"], "keep");
    assert!(panel
        .db
        .effective(child, true)
        .iter()
        .all(|e| e.key != "public"));
    assert!(panel.db.direct_public_keys(t).unwrap().is_empty());
    panel.prop_action(t, PropAction::PublicReference("public".into(), true));
    let loaded = ProjectDb::load(&path).unwrap();
    assert!(loaded.direct_public_keys(t).unwrap().contains("public"));
    assert_eq!(super::key(&loaded, child, "public").value, "live");
    assert_eq!(super::key(&loaded, child, "local").value, "keep");
}

#[test]
fn invalid_property_never_traps_tree_or_module_navigation() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = ProjectPanel::load(dir.path().to_path_buf());
    let parent = p
        .agent_write(
            None,
            None,
            Some("父".into()),
            Some(props(&[("old", "saved")])),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let child = p
        .agent_write(None, Some(parent), Some("子".into()), None)
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let parent = Target::project(parent);
    let child = Target::project(child);
    assert!(!p.show_inherited);
    assert!(p.db.effective(child, false).is_empty());
    assert_eq!(p.db.effective(child, true)[0].value, "saved");

    p.select(parent);
    p.prop_action(parent, PropAction::Edit("old".into(), "saved".into()));
    p.draft.as_mut().unwrap().key = "".into();
    p.draft.as_mut().unwrap().value = "invalid edit".into();
    assert!(!p.flush());
    // AI calls are not explicit UI navigation and may not silently discard a draft.
    assert!(p
        .agent_write(
            Some(parent.id),
            None,
            None,
            Some(props(&[("new", "value")]))
        )
        .is_err());
    assert!(p.draft.is_some());
    p.select(child);
    assert_eq!(p.db.selected, child.id);
    assert!(p.draft.is_none());
    assert_eq!(p.db.props(parent).unwrap()["old"], "saved");
    p.prop_action(child, PropAction::Add);
    p.draft.as_mut().unwrap().value = "no key".into();
    assert!(!p.flush());
    assert!(p.can_leave());
    assert!(p.draft.is_none());
    assert!(p.db.props(child).unwrap().is_empty());

    // Valid edits still save on navigation.
    p.prop_action(child, PropAction::Add);
    p.draft.as_mut().unwrap().key = "own".into();
    p.draft.as_mut().unwrap().value = "keep".into();
    p.select(parent);
    assert_eq!(
        ProjectDb::load(&p.path).unwrap().props(child).unwrap()["own"],
        "keep"
    );
    assert!(!ProjectPanel::load(dir.path().to_path_buf()).show_inherited);
}
