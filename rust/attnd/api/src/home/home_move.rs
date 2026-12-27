use attn_links::bridge::{Conn, NewChannel};
use attn_rt::CancelCtx;

use crate::prelude::*;
use attnd_base::machines::bridge_session;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Serves a channel of the home on this outpost.
    pub fn serve_home_channel<F: Future<Output = ()> + Send + 'static>(
        &self,
        name: &str,
        conn: &Conn,
        incoming: NewChannel,
        answer: impl FnOnce(CancelCtx, NewChannel) -> F + Send + 'static,
    ) {
        match self.machines.outpost.session(&self.life, conn) {
            Some(session) => session.serve(name, incoming, answer),
            None => bridge_session::reject(incoming, self.life.ended()),
        }
    }
}
