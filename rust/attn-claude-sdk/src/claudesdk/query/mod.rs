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

use attn_rt::Lifetime;

pub use driver::*;
pub use input::*;
pub use mcpserver::*;
pub use process::*;
pub use spare::*;

fn spawn_task(life: &Lifetime, name: &str, work: impl Future<Output = ()> + Send + 'static) {
    if let Err(work) = life.go_or_hand_back(name, work)
        && let Ok(runtime) = tokio::runtime::Handle::try_current()
    {
        #[expect(
            clippy::disallowed_methods,
            reason = "SDK driver spawns onto the caller-provided runtime"
        )]
        runtime.spawn(work);
    }
}
