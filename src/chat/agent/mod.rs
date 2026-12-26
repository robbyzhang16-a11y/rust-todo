//! Native Codex CLI adapter and GUI lifecycle.
mod bridge;
mod codex;
mod dispatch;
mod lifecycle;
mod worker;
pub(super) use bridge::WorkerEvent;
pub use bridge::{ToolOp, ToolRequest};
pub(crate) use codex::handle_command_line;
pub(super) use codex::CodexService;
pub(super) use lifecycle::tool_name;
#[cfg(test)]
pub(super) use lifecycle::UPDATE_INTERRUPTED;
pub(super) use worker::build_user_prompt;
