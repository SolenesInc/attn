use std::sync::atomic::AtomicBool;

use attn_links::messages::Credentials;
use tokio_util::sync::CancellationToken;

/// An app on another machine, which this home serves.
pub struct AppRelay {
    pub machine: String,
    pub credentials: Credentials,
    pub upgraded: AtomicBool,
    pub served: CancellationToken,
}
