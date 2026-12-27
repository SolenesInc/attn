use std::sync::Arc;

use attn_rt::CancelCtx;

use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::machines::bridge_session::BridgeSession;

/// The machine and the caller on whose behalf a command runs here.
pub struct Origin {
    pub host: String,
    pub name: String,
    pub caller: String,
    pub caller_profile: String,
    pub session: Arc<BridgeSession>,
}

#[methods]
impl Daemon {
    /// The machine that asked over its bridge. None for a caller on this one.
    pub fn origin_of(&self, ctx: &CancelCtx) -> Option<Arc<Origin>> {
        ctx.value()
    }

    /// The id of the machine that asked for a part over its bridge, or "" for this one.
    pub fn origin_host(&self, ctx: &CancelCtx) -> String {
        self.origin_of(ctx)
            .map(|origin| origin.host.clone())
            .unwrap_or_default()
    }
}
