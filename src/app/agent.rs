//! Route tool calls to feature-owned services. No database access here.
use super::TodoApp;
use crate::{chat::ToolOp, todo::TaskCommand};
impl TodoApp {
    pub(crate) fn agent_tool(&mut self, op: ToolOp) -> Result<serde_json::Value, String> {
        use serde_json::json;
        match op {
            ToolOp::ApproveNative { .. } => Ok(json!({"approved":true})),
            ToolOp::NativeInput { .. } => Err("需要用户明确输入".into()),
            ToolOp::ListNotes { query } => self.notes.agent_list(&query),
            ToolOp::ReadNote { id } => self.notes.agent_read(id),
            ToolOp::WriteNote { id, title, body } => self.notes.agent_write(id, title, body),
            ToolOp::ListProjects { query } => self.project.agent_list(&query),
            ToolOp::ReadProject { id } => self.project.agent_read(id),
            ToolOp::WriteProject {
                id,
                parent,
                title,
                properties,
            } => self.project.agent_write(id, parent, title, properties),
            ToolOp::ListTasks { query } => self.todo.agent_tool(TaskCommand::List { query }),
            ToolOp::ReadTask { id } => self.todo.agent_tool(TaskCommand::Read { id }),
            ToolOp::CreateTask {
                title,
                description,
                assignee,
                priority,
                due,
            } => self.todo.agent_tool(TaskCommand::Create {
                title,
                description,
                assignee,
                priority,
                due,
            }),
            ToolOp::UpdateTask {
                id,
                title,
                description,
                assignee,
                status,
                priority,
                due,
            } => self.todo.agent_tool(TaskCommand::Update {
                id,
                title,
                description,
                assignee,
                status,
                priority,
                due,
            }),
        }
    }
}
