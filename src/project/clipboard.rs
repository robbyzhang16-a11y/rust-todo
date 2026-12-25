//! Explicit system-clipboard export, separate from node cloning and AI context.
use super::{
    model::{Area, ProjectDb, Target},
    ProjectPanel,
};
use eframe::egui::Context;

const TEXT_LIMIT: usize = 64 * 1024 * 1024;

fn append(out: &mut String, text: &str) -> Result<(), String> {
    if text.len() > TEXT_LIMIT.saturating_sub(out.len()) {
        return Err("复制文本超过 64 MB，请分节点复制。".into());
    }
    out.push_str(text);
    Ok(())
}

/// Export the clicked subtree, independent of the tree expansion state.
/// Respect the inherited-properties display option; never include unrelated
/// public keys. Unlike AI context this explicit local copy preserves raw values.
pub(super) fn subtree_text(
    db: &ProjectDb,
    target: Target,
    inherited: bool,
) -> Result<String, String> {
    if target.area != Area::Projects || !db.exists(target) {
        return Err("请选择有效项目节点。".into());
    }
    let mut out = String::new();
    for id in db.descendants(target) {
        let node = Target::project(id);
        if !out.is_empty() {
            append(&mut out, "\n")?;
        }
        append(&mut out, "[")?;
        append(&mut out, &db.path(node))?;
        append(&mut out, "]\n")?;
        for prop in db.effective(node, inherited) {
            append(&mut out, &prop.key)?;
            append(&mut out, " = ")?;
            append(&mut out, &prop.value)?;
            append(&mut out, "\n")?;
        }
    }
    Ok(out)
}

impl ProjectPanel {
    pub(super) fn copy_node_text(&mut self, target: Target, ctx: &Context) {
        if self.load_failed || !self.flush() {
            return;
        }
        match subtree_text(&self.db, target, self.show_inherited) {
            Ok(text) => {
                ctx.copy_text(text);
                self.clipboard_notice = "已复制文本".into();
            }
            Err(error) => self.error = Some(error),
        }
    }
}
