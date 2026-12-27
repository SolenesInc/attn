use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::monitor::presence::ClientPresence;

#[methods]
impl Daemon {
    pub async fn session_host(&self, session: &str) -> String {
        self.session_place(session).await.outpost().into()
    }

    pub fn client_presences(&self) -> Vec<ClientPresence> {
        #[expect(
            clippy::disallowed_methods,
            reason = "it reads who is present and sends nothing"
        )]
        let clients = self.hub.clients();
        clients.iter().map(|client| client.presence()).collect()
    }
}
