//! Desktop application shell: feature composition, routing and lifecycle.
mod agent;
mod lifecycle;
mod navigation;
use crate::{
    chat::ChatPanel, notes::NoteWorkspace, project::ProjectPanel, storage::data_path,
    theme::configure, todo::TodoWorkspace, updater, workspace::RightWorkspace,
};
pub(crate) use navigation::Module;
pub(crate) struct TodoApp {
    pub(crate) module: Module,
    pub(crate) todo: TodoWorkspace,
    pub(crate) notes: NoteWorkspace,
    pub(crate) project: ProjectPanel,
    pub(crate) chat: ChatPanel,
    pub(crate) right: RightWorkspace,
    pub(crate) updates: updater::UpdateUi,
    pub(crate) restore_blocked: Option<String>,
    pub(crate) nav_compact: bool,
}
impl TodoApp {
    pub(crate) fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let font_ok = configure(&cc.egui_ctx);
        let mut updates = updater::UpdateUi::default();
        updates.init(&cc.egui_ctx);
        let path = data_path();
        let folder = path
            .parent()
            .unwrap_or(std::path::Path::new("."))
            .to_path_buf();
        let notes = NoteWorkspace::load(path.with_file_name("notes.json"));
        let chat = ChatPanel::load_for_startup(folder.clone(), &cc.egui_ctx);
        let right = RightWorkspace::load(&folder);
        let project = ProjectPanel::load(folder);
        let todo = TodoWorkspace::load(path, font_ok);
        let module = if !todo.has_draft() && project.has_pending_recovery() {
            Module::Project
        } else {
            Module::Todo
        };
        Self {
            module,
            todo,
            notes,
            project,
            chat,
            right,
            updates,
            restore_blocked: None,
            nav_compact: false,
        }
    }
}
#[cfg(test)]
pub(crate) fn test_app(
    module: Module,
    dir: std::path::PathBuf,
    db: crate::todo::Database,
) -> TodoApp {
    let todo = TodoWorkspace::from_db(dir.join("tasks.json"), db);
    TodoApp {
        module,
        todo,
        notes: NoteWorkspace::empty(dir.join("notes.json")),
        project: ProjectPanel::empty(dir.clone()),
        chat: ChatPanel::load(dir.clone()),
        right: RightWorkspace::default(),
        updates: updater::UpdateUi::default(),
        restore_blocked: None,
        nav_compact: false,
    }
}
