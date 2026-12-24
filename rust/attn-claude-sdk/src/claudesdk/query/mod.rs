//! The SDK's query driver: it starts the CLI, steps the contract core over what the CLI and the caller do, and carries
//! out what the core decides.

mod close;
mod driver;
mod input;
mod mcp;
mod mcpserver;
mod methods;
mod process;
mod spare;

pub use driver::*;
pub use input::*;
pub use mcpserver::*;
pub use process::*;
pub use spare::*;
