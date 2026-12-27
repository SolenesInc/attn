use attn_asks::ask;

/// A block that a terminal is being opened for.
pub struct AskCommandOpen {
    pub stored: attn_store::Ask,
    pub command: ask::Command,
    /// The shell that the block names, as a path on its machine.
    pub shell: String,
    pub refused: String,
    /// The session where the block runs already. No other one opens.
    pub open_shell: String,
}
