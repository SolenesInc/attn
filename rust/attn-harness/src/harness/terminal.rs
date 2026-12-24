use super::SessionID;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalEvent {
    Started { session: SessionID, prompted: bool },
    Exited(Exited),
    Dropped,
    Handed { profile: String },
    Working { session: SessionID },
    Restarting,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Exited {
    pub code: i32,
    pub signal: String,
    pub lifecycle: String,
}
