use attn_rt::pausepoint;

use crate::prelude::*;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::terminals::pty_size_owner::{ClientId, PtySize, TerminalSizes};

#[methods]
impl TerminalSizes {
    pub fn claim(&self, client: ClientId, terminal: &str) -> bool {
        let mut terminals = self.by_terminal.lock();
        let claims = terminals.entry(terminal.into()).or_default();
        let Some(size) = claims.request_of(client) else {
            claims.claimed_before_asked = Some(client);
            return false;
        };
        claims.claimed_before_asked = None;
        claims.most_recent(client, size);
        claims.owner.replace(client) != Some(client)
    }

    /// Go holds one mutex per terminal across the call to the host, so the keyed lock here is held across an await.
    pub async fn apply_if_owner<F: Future<Output = ()>>(
        &self,
        client: ClientId,
        terminal: &str,
        apply: impl FnOnce(PtySize) -> F,
    ) {
        let _applying = self.applying.lock(terminal.to_string()).await;
        let owned = self
            .by_terminal
            .lock()
            .get(terminal)
            .filter(|claims| claims.owner == Some(client))
            .and_then(|claims| claims.request_of(client));
        if let Some(size) = owned {
            pausepoint::at(pausepoints::PTY_SIZE_OWNER_CHECKED).await;
            apply(size).await;
        }
    }

    /// Answers the client the terminal's size goes to now that this one has gone.
    pub fn release(&self, client: ClientId, terminal: &str) -> Option<ClientId> {
        let mut terminals = self.by_terminal.lock();
        let claims = terminals.get_mut(terminal)?;
        claims.requests.retain(|(asker, _)| *asker != client);
        if claims.claimed_before_asked == Some(client) {
            claims.claimed_before_asked = None;
        }
        let mut handed_on = None;
        if claims.owner == Some(client) {
            claims.owner = claims.requests.last().map(|(asker, _)| *asker);
            handed_on = claims.owner;
        }
        if claims.requests.is_empty() && claims.claimed_before_asked.is_none() {
            terminals.remove(terminal);
        }
        handed_on
    }

    pub fn release_all(&self, client: ClientId) -> Vec<(ClientId, String)> {
        let terminals: Vec<String> = self.by_terminal.lock().keys().cloned().collect();
        terminals
            .into_iter()
            .filter_map(|terminal| self.release(client, &terminal).map(|next| (next, terminal)))
            .collect()
    }
}
