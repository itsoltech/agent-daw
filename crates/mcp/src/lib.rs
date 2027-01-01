//! Agent DAW's MCP server (stdio) exposes the project command API as
//! well-designed tools for an LLM arranger/mix engineer.
//!
//! [`server`] is a thin `rmcp` adapter over the project functions in [`tools`]
//! and the stateless production references in [`cadenza_library::knowledge`].

pub mod convert;
pub mod error;
pub mod player;
pub mod server;
pub mod session;
pub mod tools;

pub use error::{McpError, ServeError};
pub use server::{CadenzaServer, ToolDefinition, serve_stdio};
pub use session::{ChangeKey, Session, SharedSession};
