use std::sync::Arc;

use attn_rt::receive::{Client, in_order, send_in_order};

use crate::prelude::*;
use attnd_base::terminals::ws_pty::Unanswered;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Starts a send in the client's order on the terminal. A send to an outpost does not wait for the answers of those before
    /// it: `send` drops what it is given once its own answer has come, and other work on the terminal waits for that.
    pub async fn send_in_terminal_order<C: Client, F: Future<Output = ()> + Send + 'static>(
        self: &Arc<Self>,
        client: &Arc<C>,
        terminal: &str,
        send: impl FnOnce(Unanswered) -> F + Send + 'static,
    ) {
        if self.on_outpost(terminal).await {
            let send = |answered| send(Some(answered));
            send_in_order(&self.life, client, terminal, send).await;
        } else {
            in_order(client, terminal, send(None)).await;
        }
    }
}
