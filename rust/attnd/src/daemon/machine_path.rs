use super::Daemon;

/// The machine that something belongs to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Machine {
    id: String,
    here: bool,
    known: bool,
}

impl Machine {
    pub fn known(&self) -> bool {
        self.known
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
}
