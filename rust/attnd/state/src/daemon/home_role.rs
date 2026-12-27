use attn_rt::{CancelCtx, CancelGuard};
use attn_store::Fence;
use parking_lot::Mutex;
use tokio::sync::Notify;

pub enum State {
    /// This machine is an outpost, or the daemon is not started.
    Off,
    Active(
        CancelCtx,
        #[allow(dead_code, reason = "dropping it ends the context")] CancelGuard,
    ),
    Held,
    Yielded,
}

pub struct Role {
    pub state: State,
    /// While it exists, every write of the home's state is refused.
    pub fence: Option<Fence>,
}

pub struct HomeRole {
    pub role: Mutex<Role>,
    pub activated: Notify,
    /// One change of the role runs to its end before the next.
    pub changing: tokio::sync::Mutex<()>,
    /// The steps that make the home ready run once at a time.
    pub activating: tokio::sync::Mutex<()>,
}

impl Default for HomeRole {
    fn default() -> HomeRole {
        HomeRole {
            role: Mutex::new(Role {
                state: State::Off,
                fence: None,
            }),
            activated: Notify::new(),
            changing: tokio::sync::Mutex::default(),
            activating: tokio::sync::Mutex::default(),
        }
    }
}
