//! Tree invariants, inheritance, cloning, and AI redaction.
use super::super::{
    context::{excerpt, REDACTED},
    model::{Area, ProjectDb, Target, GLOBAL},
    ProjectPanel,
};
use super::{key, props};

#[test]
fn nearest_inheritance_override_reset_global() {
    let mut db = ProjectDb::default();
    db.global = props(&[
        ("redis", "127.0.0.1"),
        ("timeout", "30s"),
        ("region", "local"),
    ]);
    let p = db
        .add(
            Area::Projects,
            None,
            "短信平台",
            props(&[("timeout", "60s"), ("部署目录", "/opt/sms")]),
        )
        .unwrap();
    let env = db
        .add(
            Area::Projects,
            Some(p),
            "测试环境",
            props(&[("database", "sms_test")]),
        )
        .unwrap();
    let n = db
        .add(
            Area::Projects,
            Some(env),
            "子系统",
            props(&[("timeout", "10s")]),
        )
        .unwrap();
    let t = Target::project(n);
    // Public keys start inactive; local and ancestor-local values still work.
    assert!(db
        .effective(t, true)
        .iter()
        .all(|e| e.key != "redis" && e.key != "region"));
    db.set_public_reference(Target::project(p), "redis", true)
        .unwrap();
    db.set_public_reference(Target::project(env), "timeout", true)
        .unwrap();
    assert!(db.effective(t, true).iter().all(|e| e.key != "region"));
    assert_eq!(key(&db, t, "timeout").source, n);
    assert_eq!(key(&db, t, "database").source, env);
    assert_eq!(key(&db, t, "部署目录").source, p);
    assert_eq!(key(&db, t, "redis").source, GLOBAL);
    assert_eq!(db.effective(t, false).len(), 1);
    db.override_key(t, "redis").unwrap();
    assert_eq!(key(&db, t, "redis").source, n);
    db.global.insert("redis".into(), "changed".into());
    assert_eq!(key(&db, t, "redis").value, "127.0.0.1");
    db.props_mut(t).unwrap().remove("redis");
    assert_eq!(key(&db, t, "redis").value, "changed");
    db.props_mut(t).unwrap().remove("timeout");
    assert_eq!(key(&db, t, "timeout").value, "60s");
    db.props_mut(Target::project(p)).unwrap().remove("timeout");
    assert_eq!(key(&db, t, "timeout").value, "30s");
    assert_eq!(db.path(t), "短信平台 / 测试环境 / 子系统");
}
#[test]
fn subtree_copy_paste_independent_and_inherits_destination() {
    let mut db = ProjectDb::default();
    db.global = props(&[
        ("公共键", "默认值"),
        ("源公共键", "源"),
        ("目标公共键", "目标"),
    ]);
    let p = db
        .add(
            Area::Projects,
            None,
            "源项目",
            props(&[("source-only", "源")]),
        )
        .unwrap();
    let c = db
        .add(Area::Projects, Some(p), "一级", props(&[("child", "c")]))
        .unwrap();
    let leaf = db
        .add(Area::Projects, Some(c), "二级", props(&[("leaf", "l")]))
        .unwrap();
    let dest = db
        .add(
            Area::Projects,
            None,
            "目标项目",
            props(&[("dest-only", "目标")]),
        )
        .unwrap();
    db.set_public_reference(Target::project(c), "公共键", true)
        .unwrap();
    db.set_public_reference(Target::project(p), "源公共键", true)
        .unwrap();
    db.set_public_reference(Target::project(dest), "目标公共键", true)
        .unwrap();
    let clip = db.copy_subtree(Target::project(c)).unwrap();
    let clone = db.paste_subtree(&clip, Some(dest)).unwrap();
    let cloned = db.descendants(Target::project(clone));
    assert_eq!(cloned.len(), 2);
    assert!(cloned.iter().all(|id| *id != c && *id != leaf));
    let cloned_leaf = Target::project(cloned[1]);
    assert_eq!(db.path(cloned_leaf), "目标项目 / 一级 / 二级");
    assert_eq!(key(&db, cloned_leaf, "公共键").value, "默认值");
    assert_eq!(key(&db, cloned_leaf, "dest-only").value, "目标");
    assert_eq!(key(&db, cloned_leaf, "目标公共键").value, "目标");
    assert!(db
        .effective(cloned_leaf, true)
        .iter()
        .all(|e| e.key != "源公共键"));
    assert_eq!(
        db.direct_public_keys(Target::project(clone)).unwrap().len(),
        1
    );
    assert!(db
        .effective(cloned_leaf, true)
        .iter()
        .all(|e| e.key != "source-only"));
    db.props_mut(Target::project(leaf))
        .unwrap()
        .insert("leaf".into(), "modified".into());
    db.props_mut(cloned_leaf)
        .unwrap()
        .insert("leaf".into(), "clone-only".into());
    assert_eq!(key(&db, Target::project(leaf), "leaf").value, "modified");
    let again = db.paste_subtree(&clip, Some(dest)).unwrap();
    assert_ne!(again, clone);
    assert_ne!(db.title(Target::project(again)), "一级");
    assert_eq!(
        key(
            &db,
            Target::project(db.descendants(Target::project(again))[1]),
            "leaf"
        )
        .value,
        "l"
    );
    let into_source = db.paste_subtree(&clip, Some(leaf)).unwrap();
    assert_eq!(db.descendants(Target::project(into_source)).len(), 2);
    let root = db.paste_subtree(&clip, None).unwrap();
    assert_eq!(db.node(Target::project(root)).unwrap().parent, None);
    let global_clip = db.copy_subtree(Target::project(GLOBAL)).unwrap();
    assert_eq!(global_clip.nodes.len(), 1);
    let global_copy = db.paste_subtree(&global_clip, Some(dest)).unwrap();
    db.global.insert("公共键".into(), "新全局值".into());
    assert_eq!(
        key(&db, Target::project(global_copy), "公共键").value,
        "默认值"
    );
    assert_eq!(key(&db, cloned_leaf, "公共键").value, "新全局值");
    db.validate().unwrap();
}
#[test]
fn cycle_and_duplicate_sibling_rejected_and_no_secret_context() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = ProjectPanel::load(dir.path().to_path_buf());
    let p = panel
        .agent_write(
            None,
            None,
            Some("P".into()),
            Some(props(&[
                ("TA_REDIS_PASSWORD", "not-real-secret"),
                ("URL", "example.local"),
            ])),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    assert!(panel
        .agent_write(None, None, Some("P".into()), None)
        .is_err());
    let c = panel
        .agent_write(
            None,
            Some(p),
            Some("C".into()),
            Some(props(&[("note", "有效内容")])),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    panel
        .agent_write(
            Some(GLOBAL),
            None,
            None,
            Some(props(&[
                ("public-visible", "selected-value"),
                ("public-hidden", "unselected-value"),
                ("public_token", "global-secret"),
            ])),
        )
        .unwrap();
    panel.prop_action(
        Target::project(p),
        super::super::PropAction::PublicReference("public-visible".into(), true),
    );
    panel.prop_action(
        Target::project(p),
        super::super::PropAction::PublicReference("public_token".into(), true),
    );
    let attached = excerpt(&panel.db, c).unwrap();
    assert!(attached.text.contains("example.local"));
    assert!(attached.text.contains("selected-value"));
    assert!(!attached.text.contains("unselected-value"));
    assert!(!attached.text.contains("global-secret"));
    assert!(!attached.text.contains("not-real-secret"));
    assert!(attached.text.contains(REDACTED));
    let data = panel.agent_read(c).unwrap().to_string();
    assert!(!data.contains("not-real-secret"));
    assert!(!data.contains("global-secret"));
    assert!(!data.contains("unselected-value"));
    assert!(data.contains("selected-value"));
    assert!(data.contains(REDACTED));
    panel
        .agent_write(Some(c), None, None, Some(props(&[("new", "x")])))
        .unwrap();
    assert_eq!(
        panel.db.props(Target::project(c)).unwrap()["note"],
        "有效内容"
    );
    let mut corrupt = panel.db.clone();
    corrupt.projects[0].parent = Some(c);
    assert!(corrupt.validate().is_err());
}

#[test]
fn direct_public_reference_unlink_and_global_rename_are_live() {
    let mut db = ProjectDb::default();
    db.global = props(&[("K", "v1"), ("new-global", "unselected")]);
    let p = db
        .add(Area::Projects, None, "P", props(&[("P", "parent-local")]))
        .unwrap();
    let a = db.add(Area::Projects, Some(p), "A", props(&[])).unwrap();
    let b = db.add(Area::Projects, None, "B", props(&[])).unwrap();
    let parent = Target::project(p);
    let child = Target::project(a);
    let unrelated = Target::project(b);
    assert!(db.effective(child, true).iter().all(|e| e.key != "K"));
    assert_eq!(key(&db, child, "P").value, "parent-local");
    db.set_public_reference(parent, "K", true).unwrap();
    assert_eq!(key(&db, child, "K").value, "v1");
    assert!(db.effective(unrelated, true).is_empty());
    assert!(db.direct_public_keys(child).unwrap().is_empty());
    assert!(db.inherited_public_keys(child).contains("K"));
    db.set_public_reference(child, "K", true).unwrap();
    db.set_public_reference(parent, "K", false).unwrap();
    assert_eq!(key(&db, child, "K").value, "v1");
    assert!(db.effective(parent, true).iter().all(|e| e.key != "K"));
    db.set_prop(Target::project(GLOBAL), Some("K"), "renamed", "v2")
        .unwrap();
    assert!(!db.direct_public_keys(child).unwrap().contains("K"));
    assert!(db.direct_public_keys(child).unwrap().contains("renamed"));
    assert_eq!(key(&db, child, "renamed").value, "v2");
    db.set_public_reference(child, "renamed", false).unwrap();
    assert!(db.effective(child, true).iter().all(|e| e.key != "renamed"));
    db.set_public_reference(parent, "renamed", true).unwrap();
    db.delete_prop(Target::project(GLOBAL), "renamed").unwrap();
    db.global.insert("renamed".into(), "re-created".into());
    assert!(db.direct_public_keys(parent).unwrap().is_empty());
    assert!(db.effective(child, true).iter().all(|e| e.key != "renamed"));
    assert!(db
        .effective(child, true)
        .iter()
        .all(|e| e.key != "new-global"));
}
