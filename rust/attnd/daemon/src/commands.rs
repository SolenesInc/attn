use attn_protocol::SocketCaller as CallerFields;
use attn_rt::CancelCtx;
use attn_rt::receive::SocketCaller;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// The session whose terminal sent the frame. Another machine says itself which one of its own it was.
    pub async fn socket_caller_of(&self, ctx: &CancelCtx, frame: &[u8]) -> SocketCaller {
        let (session, profile) = match self.origin_of(ctx) {
            Some(origin) => (origin.caller.clone(), origin.caller_profile.clone()),
            None => {
                let fields: CallerFields = serde_json::from_slice(frame).unwrap_or_default();
                let terminal = fields.caller_id.unwrap_or_default();
                self.terminal_identity(terminal.as_str()).await
            }
        };
        SocketCaller {
            session,
            profile,
            ctx: ctx.clone(),
        }
    }
}
