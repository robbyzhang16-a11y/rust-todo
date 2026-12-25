//! Chat tool adapter for task operations. Other features are routed by app.
use super::{editor::Draft, model::*, TodoWorkspace};

/// Commands accepted at the Todo feature boundary, independent of the AI runtime.
pub(crate) enum TaskCommand {
    List {
        query: String,
    },
    Read {
        id: u64,
    },
    Create {
        title: String,
        description: Option<String>,
        assignee: Option<String>,
        priority: Option<String>,
        due: Option<String>,
    },
    Update {
        id: u64,
        title: Option<String>,
        description: Option<String>,
        assignee: Option<String>,
        status: Option<String>,
        priority: Option<String>,
        due: Option<String>,
    },
}
impl TodoWorkspace {
    pub(crate) fn agent_tool(&mut self, op: TaskCommand) -> Result<serde_json::Value, String> {
        use serde_json::json;
        if self.load_failed || self.confirm_delete || !self.save_draft() {
            return Err("请先完成任务编辑，确保任务数据已保存".into());
        }
        match op {
            TaskCommand::List { query } => {
                let q = query.to_lowercase();
                let tasks: Vec<_> = self
                    .db
                    .tasks
                    .iter()
                    .filter(|t| {
                        q.is_empty()
                            || t.title.to_lowercase().contains(&q)
                            || t.assignee.to_lowercase().contains(&q)
                            || t.description.to_lowercase().contains(&q)
                    })
                    .collect();
                let total = tasks.len();
                let items:Vec<_>=tasks.into_iter().take(150).map(|t|json!({"id":t.id,"title":t.title,"assignee":t.assignee,"status":t.status.label(),"priority":t.priority.label(),"due":t.due,"summary":t.description.chars().take(150).collect::<String>()})).collect();
                Ok(json!({"total":total,"tasks":items}))
            }
            TaskCommand::Read { id } => {
                let t = self
                    .db
                    .tasks
                    .iter()
                    .find(|t| t.id == id)
                    .ok_or("找不到任务")?;
                Ok(
                    json!({"id":t.id,"title":t.title,"assignee":t.assignee,"description":t.description.chars().take(30000).collect::<String>(),"status":t.status.label(),"priority":t.priority.label(),"due":t.due}),
                )
            }
            TaskCommand::Create {
                title,
                description,
                assignee,
                priority,
                due,
            } => {
                let mut task = Task::blank();
                task.title = title;
                task.description = description.unwrap_or_default();
                task.assignee = assignee.unwrap_or_default();
                if let Some(p) = priority {
                    task.priority = parse_priority(&p)?;
                }
                if let Some(d) = due {
                    task.due = normalize_due(&d)?;
                }
                self.agent_commit_task(task)
            }
            TaskCommand::Update {
                id,
                title,
                description,
                assignee,
                status,
                priority,
                due,
            } => {
                let mut task = self
                    .db
                    .tasks
                    .iter()
                    .find(|t| t.id == id)
                    .cloned()
                    .ok_or("找不到任务")?;
                if let Some(t) = title {
                    task.title = t;
                }
                if let Some(d) = description {
                    task.description = d;
                }
                if let Some(a) = assignee {
                    task.assignee = a;
                }
                if let Some(s) = status {
                    task.status = parse_status(&s)?;
                }
                if let Some(p) = priority {
                    task.priority = parse_priority(&p)?;
                }
                if let Some(d) = due {
                    task.due = normalize_due(&d)?;
                }
                self.agent_commit_task(task)
            }
        }
    }
    fn agent_commit_task(&mut self, task: Task) -> Result<serde_json::Value, String> {
        if task.description.len() > 1024 * 1024 {
            return Err("任务描述过长".into());
        }
        let mut db = self.db.clone();
        let id = db.upsert(task)?;
        if !self.commit(db) {
            return Err(self.message.clone());
        }
        // Make a fresh draft if the agent changed the open task to prevent later stale autosave.
        if self.draft.as_ref().is_some_and(|d| d.task.id == id) {
            self.draft = self
                .db
                .tasks
                .iter()
                .find(|t| t.id == id)
                .cloned()
                .map(Draft::new);
        }
        let saved = self
            .db
            .tasks
            .iter()
            .find(|t| t.id == id)
            .ok_or("已保存的任务不存在")?;
        Ok(
            serde_json::json!({"id":id,"title":saved.title,"status":saved.status.label(),"saved":true}),
        )
    }
}
fn parse_status(s: &str) -> Result<Status, String> {
    match s.trim().to_lowercase().as_str() {
        "todo" | "待办" => Ok(Status::Todo),
        "doing" | "in progress" | "进行中" => Ok(Status::Doing),
        "blocked" | "阻塞" => Ok(Status::Blocked),
        "done" | "已完成" => Ok(Status::Done),
        _ => Err("状态必须为 Todo、Doing、Blocked 或 Done".into()),
    }
}
fn parse_priority(s: &str) -> Result<Priority, String> {
    match s.trim().to_lowercase().as_str() {
        "high" | "高" => Ok(Priority::High),
        "medium" | "中" => Ok(Priority::Medium),
        "low" | "低" => Ok(Priority::Low),
        _ => Err("优先级必须为 High、Medium 或 Low".into()),
    }
}
