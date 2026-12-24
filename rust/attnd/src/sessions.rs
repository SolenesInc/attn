mod launch;
mod session_close;
mod session_lifecycle;
mod session_runtime;

use std::sync::Arc;

pub use launch::wire_launch;
use session_lifecycle::SessionLifecycles;

#[derive(Default)]
pub struct Sessions {
    lifecycles: Arc<SessionLifecycles>,
}

impl Sessions {
    pub fn lifecycles(&self) -> &Arc<SessionLifecycles> {
        &self.lifecycles
    }
}
