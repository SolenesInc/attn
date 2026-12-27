use attn_links::bridge::{Conn, NewChannel};
use attn_rt::CancelCtx;

use crate::prelude::*;
use attnd_base::machines::bridge_session;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Answers what the home opens, for as long as its bridge is there.
    pub fn serve_outpost_channel<F: Future<Output = ()> + Send + 'static>(
        &self,
        conn: &Conn,
        incoming: NewChannel,
        name: &str,
        answer: impl FnOnce(CancelCtx, NewChannel) -> F + Send + 'static,
    ) {
        match self.machines.outpost.session(&self.life, conn) {
            Some(session) => session.serve(name, incoming, answer),
            None => bridge_session::reject(incoming, self.life.ended()),
        }
    }
}
