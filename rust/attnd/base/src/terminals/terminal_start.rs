use attn_protocol::CopyRow;
use attn_terminals::ptybackend::SpawnOptions;

/// What the home sends to the machine that starts a session's terminal, or its chat.
#[derive(Clone, Debug, Default)]
pub struct MachineLaunch {
    pub launch: String,
    pub agent: Option<String>,
    pub host_name: Option<String>,
    pub copy: Option<Vec<CopyRow>>,
}

pub fn with_lifecycle_id(mut options: SpawnOptions) -> SpawnOptions {
    if options.lifecycle_id.is_empty() {
        options.lifecycle_id = uuid::Uuid::new_v4().to_string();
    }
    options
}
