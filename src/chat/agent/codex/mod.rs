//! Native Codex app-server transport and protocol.
mod process;
mod protocol;
mod service;
mod transport;
pub(in crate::chat) use service::CodexService;
pub(super) use service::RunJob;
pub(crate) use transport::handle_command_line;
#[cfg(test)]
mod tests;
