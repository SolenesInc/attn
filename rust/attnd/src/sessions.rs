mod awaited;
mod inject_test_session;
mod launch;
pub mod projections;
mod session_close;
mod session_lifecycle;
mod session_lifetime;
mod session_resolve;
mod session_runtime;
mod unconverted;
mod ws_session;

use std::sync::Arc;

pub use awaited::WorktreeReturnRefused;
pub use awaited::why_no_executable;
pub use launch::wire_launch;
pub use projections::SESSIONS_UPDATED;
use session_lifecycle::SessionLifecycles;
pub use session_lifecycle::{BeginClosing, SessionPhase};
pub use session_resolve::{NotOneSession, several_named};

use crate::daemon::Features;

#[derive(Default)]
pub struct Sessions {
    lifecycles: Arc<SessionLifecycles>,
}

impl Sessions {
    pub fn lifecycles(&self) -> &Arc<SessionLifecycles> {
        &self.lifecycles
    }
}

pub fn register(f: &mut Features) {
    inject_test_session::register(f);
    launch::register(f);
    session_close::register(f);
    session_lifecycle::register(f);
    ws_session::register(f);
    projections::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
