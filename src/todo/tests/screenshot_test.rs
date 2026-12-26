use super::*;
#[test]
fn optional_ui_snapshot() {
    let Some(dir) = std::env::var_os("TODO_UI_SNAPSHOT").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let ctx = Context::default();
    configure(&ctx);
    let mut db = Database::default();
    for (title, status, priority, due) in [
        ("完善通知服务接口", Status::Doing, Priority::High, None),
        (
            "整理测试用例文档",
            Status::Todo,
            Priority::Medium,
            Some("2026-12-25"),
        ),
        (
            "确认接口鉴权方案",
            Status::Blocked,
            Priority::High,
            Some("2026-12-26"),
        ),
        (
            "更新 Android 客户端",
            Status::Doing,
            Priority::Medium,
            Some("2026-12-27"),
        ),
        (
            "优化数据库查询",
            Status::Todo,
            Priority::Low,
            Some("2026-12-29"),
        ),
        ("编写部署说明", Status::Todo, Priority::Low, None),
        (
            "提交代码审查",
            Status::Done,
            Priority::Medium,
            Some("2026-12-23"),
        ),
        (
            "确认版本发布",
            Status::Done,
            Priority::Low,
            Some("2026-12-22"),
        ),
    ] {
        let mut t = Task::blank();
        t.title = title.into();
        t.assignee = if priority == Priority::High {
            "张三"
        } else {
            "李四"
        }
        .into();
        t.status = status;
        t.priority = priority;
        t.due = due.map(str::to_owned);
        t.description="## 开发事项\n- [x] 定义消息读取接口\n- [ ] 完善认证及异常处理\n- [ ] 编写接口测试\n\n交付前验证接口和手机通知。".into();
        db.upsert(t).unwrap();
    }
    let mut app = {
        let draft = Some(Draft::new(db.tasks[0].clone()));
        let mut a = crate::app::test_app(Module::Todo, PathBuf::from("unused-test-data"), db);
        a.todo.draft = draft;
        a.todo.message = "本地存储 · 已保存".into();
        a
    };
    app.chat.visible = false;
    app.todo.draft.as_mut().unwrap().task.description.clear();
    app.todo
        .draft
        .as_mut()
        .unwrap()
        .original
        .description
        .clear();
    let size = Vec2::new(1360., 860.);
    let mut updates = vec![];
    let mut final_meshes = vec![];
    for i in 0..3 {
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        raw.system_theme = Some(egui::Theme::Dark);
        raw.viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.5);
        let output = ctx.run(raw, |ctx| {
            app.status_bar(ctx, Local::now());
            app.navigation(ctx);
            let _ = app.todo.detail(ctx);
            app.todo.main_panel(ctx, Local::now(), &mut app.updates);
        });
        for (n, (id, delta)) in output.textures_delta.set.into_iter().enumerate() {
            let size = delta.image.size();
            let pixels: Vec<u8> = match delta.image {
                egui::ImageData::Color(im) => im.pixels.iter().flat_map(|p| p.to_array()).collect(),
                egui::ImageData::Font(im) => {
                    im.srgba_pixels(None).flat_map(|p| p.to_array()).collect()
                }
            };
            let file = format!("texture-{i}-{n}.rgba");
            std::fs::write(dir.join(&file), pixels).unwrap();
            updates.push(
                serde_json::json!({"id":format!("{id:?}"),"pos":delta.pos,"size":size,"file":file}),
            );
        }
        final_meshes=ctx.tessellate(output.shapes,output.pixels_per_point).into_iter().filter_map(|p|{
       if let egui::epaint::Primitive::Mesh(m)=p.primitive {
        let vertices:Vec<_>=m.vertices.iter().map(|v|serde_json::json!([v.pos.x,v.pos.y,v.uv.x,v.uv.y,v.color.to_array()])).collect();
        Some(serde_json::json!({"clip":[p.clip_rect.min.x,p.clip_rect.min.y,p.clip_rect.max.x,p.clip_rect.max.y],"id":format!("{:?}",m.texture_id),"vertices":vertices,"indices":m.indices}))
       }else{None}
     }).collect();
    }
    std::fs::write(
        dir.join("scene.json"),
        serde_json::to_vec(
            &serde_json::json!({"updates":updates,"meshes":final_meshes,"width":1360,"height":860}),
        )
        .unwrap(),
    )
    .unwrap();
}
