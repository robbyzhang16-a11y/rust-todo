//! AI runtime facade: tool bridge, isolated worker and UI-thread lifecycle.
mod bridge;
mod dispatch;
mod lifecycle;
mod worker;
#[cfg(test)]
pub(super) use bridge::Bridge;
pub(super) use bridge::WorkerEvent;
pub use bridge::{ToolOp, ToolRequest};
pub(super) use lifecycle::tool_name;
#[cfg(test)]
pub(super) use lifecycle::UPDATE_INTERRUPTED;
pub(super) use worker::build_user_prompt;
#[cfg(test)]
pub(super) use worker::{run_agent, safe_error};
