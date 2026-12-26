//! Tool definitions, application approval details, and the worker-to-GUI
//! request protocol. Tool effects are owned by the application.
use eframe::egui::Context;
use serde_json::Value;
use std::sync::mpsc;
use tokio::sync::oneshot;
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(tag = "tool", content = "arguments", rename_all = "snake_case")]
pub enum ToolOp {
    ListTasks {
        #[serde(default)]
        query: String,
    },
    ReadTask {
        id: u64,
    },
    CreateTask {
        title: String,
        description: Option<String>,
        assignee: Option<String>,
        priority: Option<String>,
        due: Option<String>,
    },
    UpdateTask {
        id: u64,
        title: Option<String>,
        description: Option<String>,
        assignee: Option<String>,
        status: Option<String>,
        priority: Option<String>,
        due: Option<String>,
    },
    ListNotes {
        #[serde(default)]
        query: String,
    },
    ReadNote {
        id: u64,
    },
    WriteNote {
        id: Option<u64>,
        title: Option<String>,
        body: Option<String>,
    },
    ListProjects {
        #[serde(default)]
        query: String,
    },
    ReadProject {
        id: u64,
    },
    WriteProject {
        id: Option<u64>,
        parent: Option<u64>,
        title: Option<String>,
        properties: Option<std::collections::BTreeMap<String, String>>,
    },
    ApproveNative {
        description: String,
    },
    NativeInput {
        input: crate::chat::native_interaction::NativeInput,
    },
}
impl ToolOp {
    pub fn is_write(&self) -> bool {
        matches!(
            self,
            Self::CreateTask { .. }
                | Self::UpdateTask { .. }
                | Self::WriteNote { .. }
                | Self::WriteProject { .. }
        )
    }
    pub(in crate::chat) fn requires_approval(&self, full_access: bool) -> bool {
        matches!(self, Self::ApproveNative { .. } | Self::NativeInput { .. })
            || (!full_access && self.is_write())
    }
    pub(in crate::chat) fn details(&self) -> String {
        match self {
            Self::CreateTask {
                title,
                description,
                assignee,
                priority,
                due,
            } => format!(
                "新建任务：{title}\n负责人：{}\n优先级：{}\n截止：{}\n描述：{}",
                assignee.as_deref().unwrap_or("未指定"),
                priority.as_deref().unwrap_or("中"),
                due.as_deref().unwrap_or("无"),
                description.as_deref().unwrap_or("")
            ),
            Self::UpdateTask {
                id,
                title,
                description,
                assignee,
                status,
                priority,
                due,
            } => format!(
                "修改任务 #{id}\n{}",
                [
                    ("标题", title),
                    ("负责人", assignee),
                    ("状态", status),
                    ("优先级", priority),
                    ("截止", due),
                    ("描述", description)
                ]
                .into_iter()
                .filter_map(|(k, v)| v.as_ref().map(|v| format!("{k}：{v}")))
                .collect::<Vec<_>>()
                .join("\n")
            ),
            Self::WriteNote { id, title, body } => format!(
                "{}\n{}{}",
                id.map_or("新建笔记".into(), |id| format!("修改笔记 #{id}")),
                title
                    .as_ref()
                    .map_or(String::new(), |s| format!("标题：{s}\n")),
                body.as_ref()
                    .map_or(String::new(), |s| format!("正文：\n{s}"))
            ),
            Self::WriteProject {
                id,
                parent,
                title,
                properties,
            } => format!(
                "{}\n父节点：{:?}\n名称：{}\n属性：{}",
                id.map_or("新建项目节点".into(), |id| format!(
                    "修改项目节点 #{id}"
                )),
                parent,
                title.as_deref().unwrap_or("保持原值"),
                serde_json::to_string_pretty(properties).unwrap_or_default()
            ),
            Self::ApproveNative { description } => description.clone(),
            Self::NativeInput { .. } => "Codex 请求用户输入".into(),
            _ => "读取数据".into(),
        }
    }
}
pub struct ToolRequest {
    pub op: ToolOp,
    pub reply: oneshot::Sender<Result<Value, String>>,
}
impl ToolRequest {
    pub fn finish(self, result: Result<Value, String>) {
        let _ = self.reply.send(result);
    }
}
pub(in crate::chat) enum WorkerEvent {
    Metrics(crate::chat::metrics::MetricUpdate),
    RunDiagnostic(crate::chat::run_diagnostics::RunDiagnosticEvent),
    ToolOutput {
        call_id: String,
        output: String,
    },
    ModelCatalog(Vec<crate::chat::native_interaction::ModelChoice>),
    ThreadReady {
        id: String,
        model: String,
        ack: oneshot::Sender<bool>,
    },
    TurnStarted(String),
    Steered,
    TextComplete(String),
    Text(String),
    ToolStarted {
        call_id: String,
        name: String,
        args: String,
    },
    ToolFinished {
        call_id: String,
        name: String,
        result: String,
        failed: bool,
    },
    Request(ToolRequest),
    Done(Option<String>),
}
#[derive(Clone)]
pub(super) struct Bridge {
    pub(super) tx: mpsc::Sender<WorkerEvent>,
    pub(super) ctx: Context,
}
impl Bridge {
    pub(super) fn emit(&self, event: WorkerEvent) -> bool {
        let ok = self.tx.send(event).is_ok();
        self.ctx.request_repaint();
        ok
    }
}
