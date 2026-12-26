//! Optional native-font mesh snapshot for the existing Windows CI review artifact.
use super::super::{
    context::excerpt,
    model::{Area, Target},
    ProjectPanel,
};
use super::props;
use eframe::egui::{self, Color32, Context, Frame, Rect, Vec2};
use serde_json::json;
use std::{collections::BTreeMap, fs, path::PathBuf};

#[test]
fn optional_project_snapshot() {
    use crate::{app::Module, chat::ChatPanel, todo::Database};
    let Some(dir) = std::env::var_os("TODO_UI_SNAPSHOT").map(PathBuf::from) else {
        return;
    };
    fs::create_dir_all(&dir).unwrap();
    let sandbox = tempfile::tempdir().unwrap();
    let ctx = Context::default();
    crate::theme::configure(&ctx);
    let mut project = ProjectPanel::load(sandbox.path().to_path_buf());
    project.db.global = props(&[("Redis 地址", "127.0.0.1:6379"), ("超时时间", "30s")]);
    let id = project
        .db
        .add(
            Area::Projects,
            None,
            "短信平台",
            props(&[("部署目录", "/opt/sms")]),
        )
        .unwrap();
    project
        .db
        .add(
            Area::Projects,
            Some(id),
            "基础信息",
            props(&[("说明", "消息平台")]),
        )
        .unwrap();
    project
        .db
        .add(
            Area::Projects,
            Some(id),
            "开发环境",
            props(&[("数据库", "sms_dev")]),
        )
        .unwrap();
    let test = project
        .db
        .add(
            Area::Projects,
            Some(id),
            "测试环境",
            props(&[
                ("API 地址", "https://test.example.com"),
                ("数据库", "sms_test"),
                ("备注", "测试环境配置"),
            ]),
        )
        .unwrap();
    project
        .db
        .add(Area::Projects, Some(id), "生产环境", BTreeMap::new())
        .unwrap();
    let root = project
        .db
        .add(Area::Projects, None, "通知系统", BTreeMap::new())
        .unwrap();
    project
        .db
        .add(Area::Projects, Some(root), "基础信息", BTreeMap::new())
        .unwrap();
    project.db.expanded.remove(&root);
    let root = project
        .db
        .add(Area::Projects, None, "数据分析", BTreeMap::new())
        .unwrap();
    project
        .db
        .add(Area::Projects, Some(root), "基础信息", BTreeMap::new())
        .unwrap();
    project.db.expanded.remove(&root);
    project
        .db
        .set_public_reference(Target::project(test), "Redis 地址", true)
        .unwrap();
    project
        .db
        .set_public_reference(Target::project(test), "超时时间", true)
        .unwrap();
    project.db.selected = test;
    let mut chat = ChatPanel::load(sandbox.path().to_path_buf());
    chat.add_project_context(excerpt(&project.db, test).unwrap());
    let mut app = crate::app::test_app(
        Module::Project,
        sandbox.path().to_path_buf(),
        Database::default(),
    );
    app.project = project;
    app.chat = chat;
    app.chat.visible = false;
    let size = Vec2::new(1450., 820.);
    let mut updates = vec![];
    let mut final_meshes = vec![];
    for i in 0..4 {
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        raw.viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.5);
        let output = ctx.run(raw, |ctx| {
            app.status_bar(ctx, chrono::Local::now());
            app.navigation(ctx);
            app.right.show(ctx, &mut app.chat);
            egui::CentralPanel::default()
                .frame(Frame::new().fill(Color32::WHITE))
                .show(ctx, |ui| app.project.show(ui));
        });
        for (n, (id, delta)) in output.textures_delta.set.into_iter().enumerate() {
            let size = delta.image.size();
            let pixels: Vec<u8> = match delta.image {
                egui::ImageData::Color(im) => im.pixels.iter().flat_map(|p| p.to_array()).collect(),
                egui::ImageData::Font(im) => {
                    im.srgba_pixels(None).flat_map(|p| p.to_array()).collect()
                }
            };
            let file = format!("project-texture-{i}-{n}.rgba");
            fs::write(dir.join(&file), pixels).unwrap();
            updates.push(json!({"id":format!("{id:?}"),"pos":delta.pos,"size":size,"file":file}));
        }
        final_meshes=ctx.tessellate(output.shapes,output.pixels_per_point).into_iter().filter_map(|p|{
            if let egui::epaint::Primitive::Mesh(m)=p.primitive{
                let vertices:Vec<_>=m.vertices.iter().map(|v|json!([v.pos.x,v.pos.y,v.uv.x,v.uv.y,v.color.to_array()])).collect();
                Some(json!({"clip":[p.clip_rect.min.x,p.clip_rect.min.y,p.clip_rect.max.x,p.clip_rect.max.y],"id":format!("{:?}",m.texture_id),"vertices":vertices,"indices":m.indices}))
            }else{None}
        }).collect();
    }
    fs::write(
        dir.join("scene-project.json"),
        serde_json::to_vec(
            &json!({"updates":updates,"meshes":final_meshes,"width":1450,"height":820}),
        )
        .unwrap(),
    )
    .unwrap();
}
