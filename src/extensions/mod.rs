//! Reuse the local Codex user's MCP configuration and Skills, read-only.
//! No duplicate extension config or OAuth/session credential retrieval.

mod config;
mod mcp;
mod output;
mod runtime;
mod skills;
mod ui;

pub use runtime::ExtensionRuntime;
pub use ui::ExtensionPanel;

#[cfg(test)]
mod tests;
