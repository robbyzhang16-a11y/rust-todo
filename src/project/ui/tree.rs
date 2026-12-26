//! Registry tree rows, indentation, disclosure controls, and copy/paste menu.
use super::super::{
    model::{Area, Node, ProjectDb, Target, GLOBAL},
    ProjectExcerpt, ProjectPanel, TreeAction,
};
use crate::theme::{heading, quiet_button, BLUE, HOVER, MUTED, SELECT_ROW, TEXT};
use eframe::egui::{self, Align, Color32, FontId, Layout, Rect, RichText, Sense, Stroke, Vec2};
use std::collections::HashMap;

impl ProjectPanel {
    fn draw_tree(&self, ui: &mut egui::Ui, area: Area, max_height: f32) -> Option<TreeAction> {
        let mut action = None;
        let selected = self.selected(area);
        let expanded = &self.db.expanded;
        let nodes = self.db.nodes(area);
        let mut children: HashMap<Option<u64>, Vec<&Node>> = HashMap::new();
        for n in nodes {
            children.entry(n.parent).or_default().push(n);
        }
        let mut stack: Vec<_> = children
            .get(&None)
            .into_iter()
            .flat_map(|v| v.iter().rev().map(|n| (*n, 0_usize)))
            .collect();
        egui::ScrollArea::vertical()
            .id_salt(("project-tree-scroll", area))
            .auto_shrink([false, true])
            .max_height(max_height.max(60.))
            .show(ui, |ui| {
                if area == Area::Projects {
                    if let Some(a) = tree_row(
                        ui,
                        Target::project(GLOBAL),
                        "公共配置",
                        0,
                        false,
                        false,
                        selected.id == GLOBAL,
                        self.load_failed,
                        self.clipboard.is_some(),
                        None,
                    ) {
                        action = Some(a);
                    }
                }
                while let Some((n, depth)) = stack.pop() {
                    let has_children = children.get(&Some(n.id)).is_some_and(|v| !v.is_empty());
                    let open = expanded.contains(&n.id);
                    let target = Target { area, id: n.id };
                    if let Some(a) = tree_row(
                        ui,
                        target,
                        &n.name,
                        depth,
                        has_children,
                        open,
                        selected == target,
                        self.load_failed,
                        self.clipboard.is_some(),
                        n.parent,
                    ) {
                        action = Some(a);
                    }
                    if open {
                        if let Some(v) = children.get(&Some(n.id)) {
                            stack.extend(v.iter().rev().map(|n| (*n, depth + 1)));
                        }
                    }
                }
            });
        action
    }
    pub(super) fn project_tree_ui(
        &mut self,
        ui: &mut egui::Ui,
        max_height: f32,
    ) -> Option<ProjectExcerpt> {
        let mut create = false;
        let mut paste_root = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("项目").font(heading(16.)).color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                create = ui
                    .add_enabled(
                        !self.load_failed,
                        quiet_button("＋").min_size(Vec2::new(25., 29.)),
                    )
                    .on_hover_text("新建项目")
                    .clicked();
                if self.clipboard.is_some() {
                    paste_root = ui
                        .add_enabled(!self.load_failed, quiet_button("粘贴"))
                        .on_hover_text("粘贴为顶级项目")
                        .clicked();
                }
            });
        });
        ui.separator();
        if create {
            self.new_project();
        }
        if paste_root {
            self.paste_node(None);
        }
        if !self.clipboard_notice.is_empty() {
            ui.label(RichText::new(&self.clipboard_notice).size(11.).color(MUTED));
        }
        let tree_height = (max_height - 76.).max(55.);
        let action = self.draw_tree(ui, Area::Projects, tree_height);
        if max_height > 250. {
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                ui.label(
                    RichText::new("Ctrl+Q  添加节点到 AI")
                        .size(11.)
                        .color(MUTED),
                );
                ui.separator();
            });
        }
        action.and_then(|a| self.tree_action(a, ui.ctx()))
    }
}

pub(super) fn row_id(t: Target) -> egui::Id {
    egui::Id::new(("project-tree-row", t))
}
fn tree_row(
    ui: &mut egui::Ui,
    t: Target,
    title: &str,
    depth: usize,
    has_children: bool,
    open: bool,
    selected: bool,
    read_only: bool,
    has_clip: bool,
    parent: Option<u64>,
) -> Option<TreeAction> {
    let width = ui.available_width().max(1.);
    let (r, _) = ui.allocate_exact_size(Vec2::new(width, 32.), Sense::hover());
    let menu_w = if selected && width >= 100. { 25. } else { 0. };
    let indent = (depth as f32 * 16.).min((width - 78. - menu_w).max(0.));
    let chevron = Rect::from_min_size(
        r.left_top() + Vec2::new(indent + 2., 0.),
        Vec2::new(17., 32.),
    );
    let content = Rect::from_min_max(
        egui::pos2(chevron.right().min(r.right() - menu_w), r.top()),
        egui::pos2(r.right() - menu_w, r.bottom()),
    );
    let response = ui.interact(content, row_id(t), Sense::click());
    let arrow =
        has_children.then(|| ui.interact(chevron, row_id(t).with("expand"), Sense::click()));
    let p = ui.painter();
    if selected || response.hovered() || arrow.as_ref().is_some_and(|a| a.hovered()) {
        p.rect_filled(r, 5., if selected { SELECT_ROW } else { HOVER });
    }
    if has_children {
        let c = chevron.center();
        let stroke = Stroke::new(1.3_f32, TEXT);
        if open {
            p.line_segment([c + Vec2::new(-4., -2.), c + Vec2::new(0., 2.)], stroke);
            p.line_segment([c + Vec2::new(0., 2.), c + Vec2::new(4., -2.)], stroke);
        } else {
            p.line_segment([c + Vec2::new(-2., -4.), c + Vec2::new(2., 0.)], stroke);
            p.line_segment([c + Vec2::new(2., 0.), c + Vec2::new(-2., 4.)], stroke);
        }
    }
    let c = content.left_center() + Vec2::new(10., 0.);
    let stroke = Stroke::new(1.25_f32, Color32::from_rgb(195, 137, 54));
    // A small vector folder icon rather than depending on emoji/font glyphs.
    p.rect_filled(
        Rect::from_center_size(c + Vec2::new(0., 1.), Vec2::new(16., 11.)),
        2.,
        Color32::from_rgb(255, 243, 217),
    );
    p.rect_stroke(
        Rect::from_center_size(c + Vec2::new(0., 1.), Vec2::new(16., 11.)),
        2.,
        stroke,
        egui::StrokeKind::Inside,
    );
    p.line_segment([c + Vec2::new(-7., -5.), c + Vec2::new(-7., -7.)], stroke);
    p.line_segment([c + Vec2::new(-7., -7.), c + Vec2::new(-1., -7.)], stroke);
    p.line_segment([c + Vec2::new(-1., -7.), c + Vec2::new(1., -4.)], stroke);
    let title_rect = Rect::from_min_max(content.min + Vec2::new(24., 0.), content.max);
    super::properties::clipped_text(
        ui,
        title_rect,
        title,
        if selected { BLUE } else { TEXT },
        if selected {
            heading(13.)
        } else {
            FontId::proportional(13.)
        },
    );
    let mut action = None;
    if arrow.as_ref().is_some_and(|a| a.clicked()) {
        action = Some(TreeAction::Toggle(t));
    } else if response.clicked() {
        response.request_focus();
        action = Some(TreeAction::Select(t));
    }
    let mut menu = |ui: &mut egui::Ui| {
        if t.area == Area::Projects
            && ui
                .add(egui::Button::new("添加到 AI").shortcut_text("Ctrl+Q"))
                .clicked()
        {
            action = Some(TreeAction::Attach(t.id));
            ui.close_menu();
        }
        ui.separator();
        if ui
            .add_enabled(
                !read_only,
                egui::Button::new("复制节点").shortcut_text("Ctrl+C"),
            )
            .clicked()
        {
            action = Some(TreeAction::Copy(t));
            ui.close_menu();
        }
        if ui
            .add_enabled(!read_only, egui::Button::new("复制文本"))
            .on_hover_text("复制此节点及所有下级节点的原始键值到系统剪贴板（可能含敏感信息）")
            .clicked()
        {
            action = Some(TreeAction::CopyText(t));
            ui.close_menu();
        }
        let is_global = ProjectDb::is_global(t);
        if ui
            .add_enabled(
                !read_only && has_clip,
                egui::Button::new(if is_global {
                    "粘贴为顶级项目"
                } else {
                    "粘贴为子节点"
                })
                .shortcut_text("Ctrl+V"),
            )
            .clicked()
        {
            action = Some(TreeAction::Paste((!is_global).then_some(t.id)));
            ui.close_menu();
        }
        if !is_global
            && ui
                .add_enabled(!read_only && has_clip, egui::Button::new("粘贴为同级节点"))
                .clicked()
        {
            action = Some(TreeAction::Paste(parent));
            ui.close_menu();
        }
        ui.separator();
        if !ProjectDb::is_global(t) {
            if ui
                .add_enabled(!read_only, egui::Button::new("新建子节点"))
                .clicked()
            {
                action = Some(TreeAction::Add(t));
                ui.close_menu();
            }
            if ui
                .add_enabled(!read_only, egui::Button::new("重命名"))
                .clicked()
            {
                action = Some(TreeAction::Rename(t));
                ui.close_menu();
            }
            if ui
                .add_enabled(!read_only, egui::Button::new("删除节点"))
                .clicked()
            {
                action = Some(TreeAction::Delete(t));
                ui.close_menu();
            }
        }
    };
    response.clone().context_menu(&mut menu);
    if menu_w > 0. {
        let rect = Rect::from_min_max(egui::pos2(r.right() - menu_w, r.top()), r.right_bottom());
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(row_id(t).with("more"))
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.set_clip_rect(ui.clip_rect().intersect(rect));
        child.menu_button(RichText::new("···").color(BLUE).size(15.), &mut menu);
    }
    response.on_hover_text(title);
    action
}
