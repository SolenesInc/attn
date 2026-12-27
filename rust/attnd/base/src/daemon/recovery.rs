/// What recovery made of one session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Settling {
    Unchanged,
    Adopted,
    MissingMetadata,
    StateUpdated,
    Recoverable,
    Reaped,
    LikelyAlive,
    LivenessUnknown,
    UpdatedSince,
    HostIncomplete,
    CloseWaits,
}

/// What recovery found of a session that no running terminal shows.
pub struct Missing<'a> {
    pub running: Result<bool, String>,
    /// Settle it now, rather than in a later pass.
    pub settle: bool,
    /// The outpost that was asked, and the terminals that it was asked about.
    pub asked: Option<(&'a str, &'a [String])>,
}
