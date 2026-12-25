use attn_protocol::Session;

use super::Daemon;

/// The machine that something belongs to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Machine {
    id: String,
    here: bool,
    known: bool,
}

impl Machine {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn known(&self) -> bool {
        self.known
    }

    pub fn is_here(&self) -> bool {
        self.here
    }

    /// The id of an outpost, or nothing for this machine.
    pub fn outpost(&self) -> &str {
        if self.here { "" } else { &self.id }
    }
}

impl Daemon {
    /// An empty id is this machine.
    pub fn machine_for(&self, id: &str) -> Machine {
        let own = self.store.machine_id();
        let here = id.is_empty() || id == own;
        Machine {
            id: if here {
                own.to_string()
            } else {
                id.to_string()
            },
            here,
            known: true,
        }
    }

    pub async fn session_place(&self, session: &str) -> Machine {
        if session.is_empty() {
            return Machine::default();
        }
        match self.store.session_host(session).await {
            None => Machine::default(),
            Some((_, true)) => self.machine_for(""),
            Some((host, false)) => self.machine_for(&host),
        }
    }

    /// Whether the id is the one of this machine. An empty one is.
    pub fn is_here(&self, host: &str) -> bool {
        host.is_empty() || host == self.store.machine_id()
    }

    /// Go's runsHere: neither on an outpost nor copied from one.
    pub async fn runs_here(&self, session: &Session) -> bool {
        if session.host.is_some() {
            return false;
        }
        let place = self.store.session_host(&session.id).await;
        let copied = place.is_some_and(|(_, copied)| copied);
        !copied
            && self
                .store
                .session_runtime_records(&session.id)
                .await
                .home_id
                .is_empty()
    }

    /// The folder of a session of this machine, or "".
    pub async fn local_directory(&self, session: &Session) -> String {
        let place = self.store.session_host(&session.id).await;
        let here = place.is_some_and(|(host, copied)| copied || self.is_here(&host));
        match here && !session.id.is_empty() {
            true => session.directory.trim().into(),
            false => String::new(),
        }
    }
}
