use tokio::sync::OnceCell;

pub const AGENT_KEY_BYTES: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub struct AgentKey(pub [u8; AGENT_KEY_BYTES]);

/// The key once it was read. A read that failed is tried again.
pub type LoadedKey = OnceCell<AgentKey>;
