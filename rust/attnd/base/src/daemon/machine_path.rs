use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// The machine that something belongs to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Machine {
    pub id: String,
    pub here: bool,
    known: bool,
}

/// A saved path that is known to be one of this machine; `why` says how. `scripts/rust-saved-paths` refuses any other way
/// for a session's, an execution's or a launch's saved path to reach this machine's files.
pub fn saved_here<'a>(path: &'a str, _why: &'static str) -> &'a str {
    path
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

#[methods]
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
}
