use crate::daemon::Daemon;
use crate::monitor::presence::ClientPresence;

impl Daemon {
    pub fn is_outpost(&self) -> bool {
        self.enrollment_status().is_outpost()
    }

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
