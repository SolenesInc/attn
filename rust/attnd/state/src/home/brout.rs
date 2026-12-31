use std::sync::{Arc, OnceLock};

use attn_rt::CancelGuard;
use brout::gateway::Gateway;
use brout::server::Server;
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

pub struct Running {
    pub gateway: Arc<Gateway>,
    pub server: Server,
}

/// What the daemon keeps of Brout.
#[derive(Default)]
pub struct Brout {
    pub running: OnceLock<Running>,
    pub load: Mutex<Load>,
    /// Held while the document is read or replaced, also over the keychain's writes.
    pub reloading: tokio::sync::Mutex<()>,
    pub endpoint: Endpoint,
}

#[derive(Default)]
pub struct Load {
    pub read: bool,
    pub loading: bool,
    pub err: Option<String>,
    pub generation: u64,
    /// Ends the load that runs when it is dropped.
    pub cancel: Option<CancelGuard>,
    /// The secrets, when the load has them already.
    pub secrets: Option<Result<String, String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EndpointState {
    #[default]
    Unknown,
    Serving {
        text: String,
    },
    NoRouting {
        detail: String,
    },
    ListenOff {
        detail: String,
    },
    Error {
        detail: String,
    },
}

impl EndpointState {
    pub fn state_text(&self) -> String {
        match self {
            EndpointState::Unknown => String::new(),
            EndpointState::Serving { text } => text.clone(),
            EndpointState::NoRouting { detail }
            | EndpointState::ListenOff { detail }
            | EndpointState::Error { detail } => format!("off: {detail}"),
        }
    }

    pub fn detail(&self) -> &str {
        match self {
            EndpointState::Unknown => "",
            EndpointState::Serving { text } => text,
            EndpointState::NoRouting { detail }
            | EndpointState::ListenOff { detail }
            | EndpointState::Error { detail } => detail,
        }
    }
}

#[derive(Default)]
pub struct Endpoint {
    pub configuring: tokio::sync::Mutex<()>,
    pub listening: Mutex<Option<Listening>>,
    pub state: Mutex<EndpointState>,
}

pub struct Listening {
    pub address: String,
    pub bound: String,
    pub stop: CancellationToken,
    /// Cancelled once the port is free again.
    pub closed: CancellationToken,
}
