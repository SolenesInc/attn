use attnd_macros::methods;
use attnd_state::terminals::pty_size_owner::{ClientId, PtySize, SizeClaims, TerminalSizes};

#[methods]
impl SizeClaims {
    fn request_of(&self, client: ClientId) -> Option<PtySize> {
        self.requests
            .iter()
            .find(|(asker, _)| *asker == client)
            .map(|(_, size)| *size)
    }

    fn most_recent(&mut self, client: ClientId, size: PtySize) {
        self.requests.retain(|(asker, _)| *asker != client);
        self.requests.push((client, size));
    }
}

#[methods]
impl TerminalSizes {
    pub fn request(&self, client: ClientId, terminal: &str, size: PtySize) -> bool {
        let mut terminals = self.by_terminal.lock();
        let claims = terminals.entry(terminal.into()).or_default();
        claims.most_recent(client, size);
        if claims.owner.is_none() || claims.claimed_before_asked == Some(client) {
            claims.owner = Some(client);
            claims.claimed_before_asked = None;
        }
        claims.owner == Some(client)
    }

    pub fn owned(&self, terminal: &str) -> Option<PtySize> {
        let terminals = self.by_terminal.lock();
        let claims = terminals.get(terminal)?;
        claims.request_of(claims.owner?)
    }
}
