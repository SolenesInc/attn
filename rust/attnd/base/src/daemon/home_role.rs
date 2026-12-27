use attn_rt::CancelCtx;

use attnd_macros::methods;
use attnd_state::daemon::home_role::{HomeRole, State};

const HELD: &str =
    "this home is moving to another machine and holds everything until the move ends";

const YIELDED: &str = "this home rolled a move back and waits until the machine it moved to is its outpost again; roll the move back again to stop waiting";

#[methods]
impl HomeRole {
    pub fn active(&self) -> bool {
        matches!(self.role.lock().state, State::Active(..))
    }

    /// Why neither the home nor an outpost works here. None while one does.
    pub fn idle_reason(&self) -> Option<&'static str> {
        match self.role.lock().state {
            State::Held => Some(HELD),
            State::Yielded => Some(YIELDED),
            State::Off | State::Active(..) => None,
        }
    }

    /// Whether the home moves to another machine.
    pub fn held(&self) -> bool {
        matches!(self.role.lock().state, State::Held)
    }

    /// Why the home waits here for the machine that a move was rolled back from. None when it does not.
    pub fn yielded(&self) -> Option<&'static str> {
        matches!(self.role.lock().state, State::Yielded).then_some(YIELDED)
    }

    /// Why this daemon does not do what only a home does. None when it does.
    pub fn refusal(&self, not_home: &str) -> Option<String> {
        match self.role.lock().state {
            State::Active(..) => None,
            State::Held => Some(HELD.into()),
            State::Yielded => Some(YIELDED.into()),
            State::Off => Some(not_home.into()),
        }
    }

    /// Ends when this machine stops being the active home. None while it is not.
    pub fn context(&self) -> Option<CancelCtx> {
        match &self.role.lock().state {
            State::Active(ctx, _) => Some(ctx.clone()),
            _ => None,
        }
    }

    /// False when `ctx` ended first.
    pub async fn wait_active(&self, ctx: &CancelCtx) -> bool {
        loop {
            let activated = self.activated.notified();
            tokio::pin!(activated);
            activated.as_mut().enable();
            if self.active() {
                return true;
            }
            if ctx.wait(activated).await.is_err() {
                return false;
            }
        }
    }
}
