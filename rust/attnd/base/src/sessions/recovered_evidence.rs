use attn_terminals::ptybackend::SessionInfo;

/// A session's terminal that runs. No info when its host could not be asked.
pub struct LiveTerminal {
    pub terminal: String,
    pub info: Option<SessionInfo>,
}
