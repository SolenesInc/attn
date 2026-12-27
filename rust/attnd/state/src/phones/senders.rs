use attn_protocol::SenderPairingRequest;
use tokio::sync::{Mutex, oneshot};

pub struct SenderPairing {
    pub request: SenderPairingRequest,
    pub decided: oneshot::Sender<Decision>,
}

/// The program that waits for the user to allow or deny it. One at a time.
#[derive(Default)]
pub struct SenderPairings(pub Mutex<Option<SenderPairing>>);

pub enum Decision {
    Denied,
    AllowedIn { profile_id: String },
}
