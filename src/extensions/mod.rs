//! Reuse the local Codex user's MCP configuration and Skills, read-only.
//! No duplicate extension config or OAuth/session credential retrieval.

mod config;
mod isolation;
mod mcp;
mod output;
mod runtime;
mod skills;
mod ui;

pub(crate) use isolation::handle_command_line;
pub use runtime::ExtensionRuntime;
pub use ui::ExtensionPanel;

/// Check incoming tool arguments before an approval card or transport allocates
/// an encoded copy. The runtime enforces the same cap independently.
pub(crate) fn args_within_limit(args: &serde_json::Value) -> bool {
    output::serialized_len_within(args, 64 * 1024).is_some()
}

#[cfg(test)]
mod tests;
