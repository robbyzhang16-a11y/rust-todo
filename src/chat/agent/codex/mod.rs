//! Native Codex app-server transport and protocol.
mod process;
mod protocol;
mod transport;
pub(super) use protocol::run;
pub(crate) use transport::handle_command_line;
#[cfg(test)]
mod tests;
