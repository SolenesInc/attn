use attn_documents::files::{Scope, Tickets};
use attn_rt::CancelCtx;
use parking_lot::Mutex;

/// The tickets that were given in each profile that a client shows. They end when it leaves the profile.
#[derive(Default)]
pub struct FileTickets {
    pub tickets: Tickets,
    pub scopes: Mutex<Vec<ShownScope>>,
}

pub struct ShownScope {
    pub shown: CancelCtx,
    pub tickets: Scope,
}
