use std::time::Instant;

/// A command that attn typed into a shell, by the blocks the shell had before.
#[derive(Clone, PartialEq)]
pub struct TypedCommand {
    pub last_block_id: String,
    pub prompt_block_id: String,
    pub typed_at: Instant,
}
