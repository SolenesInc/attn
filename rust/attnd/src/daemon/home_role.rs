//! Whether this daemon is the home, and what changes when that does.

use std::sync::Arc;

use attn_rt::{CancelCtx, CancelGuard};
use attn_store::Fence;
use parking_lot::Mutex;
use tokio::sync::Notify;

use super::Daemon;
use super::steps::{self, Step};

const HELD: &str =
    "this home is moving to another machine and holds everything until the move ends";
const YIELDED: &str = "this home rolled a move back and waits until the machine it moved to is its outpost again; roll the move back again to stop waiting";

enum State {
    /// This machine is an outpost, or the daemon is not started.
    Off,
    Active(
        CancelCtx,
        #[expect(dead_code, reason = "dropping it ends the context")] CancelGuard,
    ),
    Held,
    Yielded,
}

struct Role {
    state: State,
    /// While it exists, every write of the home's state is refused.
    fence: Option<Fence>,
}

pub struct HomeRole {
    role: Mutex<Role>,
    activated: Notify,
    /// One change of the role runs to its end before the next.
    changing: tokio::sync::Mutex<()>,
    /// The steps that make the home ready run once at a time.
    activating: tokio::sync::Mutex<()>,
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

    /// Why this daemon does not do what only a home does. None when it does.
    #[expect(dead_code, reason = "no command that only a home answers is converted")]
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
    #[expect(dead_code, reason = "nothing that waits for the home is converted")]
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

    fn activate(&self, role: &mut Role, parent: &CancelCtx) -> CancelCtx {
        if let State::Active(ctx, _) = &role.state
            && ctx.err().is_none()
        {
            return ctx.clone();
        }
        let (ctx, guard) = parent.with_cancel();
        role.state = State::Active(ctx.clone(), guard);
        self.activated.notify_waiters();
        ctx
    }
}

impl Daemon {
    /// Runs the work while this daemon is the active home, whose context it gets. False when it is not.
    #[expect(dead_code, reason = "no work of the home alone is converted")]
    pub fn spawn_at_home<F: Future<Output = ()> + Send + 'static>(
        &self,
        name: &str,
        work: impl FnOnce(CancelCtx) -> F,
    ) -> bool {
        match self.role.context() {
            Some(home) => self.life.go(name, work(home)),
            None => false,
        }
    }

    /// A daemon that starts in the middle of a move of its home begins held.
    #[expect(dead_code, reason = "a move of the home is not converted")]
    pub fn start_held(&self) {
        self.role.role.lock().state = State::Held;
    }

    /// A daemon that rolled a move back begins waiting for the other machine.
    #[expect(dead_code, reason = "a move of the home is not converted")]
    pub fn start_yielded(&self) {
        self.role.role.lock().state = State::Yielded;
    }

    /// Takes the role that the enrollment names, unless a move of the home holds it.
    pub fn start_home_role(&self) {
        let is_home = self.enrollment_status().is_home() && !self.life.ended();
        let mut role = self.role.role.lock();
        match role.state {
            _ if !is_home => role.state = State::Off,
            State::Held | State::Yielded => {}
            State::Off | State::Active(..) => {
                self.role.activate(&mut role, self.life.ctx());
            }
        }
    }

    pub fn fence_home(&self) {
        let mut role = self.role.role.lock();
        if matches!(role.state, State::Held | State::Yielded) && role.fence.is_none() {
            role.fence = Some(self.store.home().fence());
        }
    }

    /// Ends the home's work and keeps its state as it is, for a move to another machine.
    #[expect(dead_code, reason = "a move of the home is not converted")]
    pub async fn hold_home(self: &Arc<Self>, move_id: &str) -> Result<(), String> {
        let _changing = self.role.changing.lock().await;
        {
            let mut role = self.role.role.lock();
            if matches!(role.state, State::Held) {
                return Ok(());
            }
            role.state = State::Held;
        }
        self.run_steps(steps::HOLD_HOME, None).await?;
        self.logf(&format!("home move {move_id}: home jobs ended"));
        Ok(())
    }

    #[expect(dead_code, reason = "a move of the home is not converted")]
    pub async fn resume_home(self: &Arc<Self>) -> Result<(), String> {
        let _changing = self.role.changing.lock().await;
        let is_home = self.enrollment_status().is_home() && !self.life.ended();
        let resumed = {
            let mut role = self.role.role.lock();
            if !matches!(role.state, State::Held | State::Yielded) {
                return Ok(());
            }
            role.fence = None;
            role.state = State::Off;
            is_home.then(|| self.role.activate(&mut role, self.life.ctx()))
        };
        self.reconcile_home(&[Step::ConfigureOutposts]).await?;
        self.make_home_ready("resumeHomeAfterHold", resumed).await
    }

    /// Takes the role of a changed enrollment. `unchanged` names the steps that this change does not call for.
    #[expect(dead_code, reason = "joining and leaving a home are not converted")]
    pub async fn apply_enrollment(self: &Arc<Self>, unchanged: &[Step]) -> Result<(), String> {
        let _changing = self.role.changing.lock().await;
        let status = self.enrollment_status();
        let mut unchanged = unchanged.to_vec();
        let promoted = {
            let mut role = self.role.role.lock();
            let was_home = !matches!(role.state, State::Off);
            if was_home != status.is_home() {
                unchanged.retain(|step| *step != Step::ConfigureOutposts);
            }
            if !status.is_home() || self.life.ended() {
                role.fence = None;
                role.state = State::Off;
                None
            } else if !was_home {
                Some(self.role.activate(&mut role, self.life.ctx()))
            } else {
                None
            }
        };
        if !status.is_home() {
            self.run_steps(steps::LEAVE_HOME, None).await?;
            self.features.reset_home(self);
        }
        self.file_cache_belongs_to(status.copied_from()).await;
        self.reconcile_home(&unchanged).await?;
        self.make_home_ready("activateHomeAfterPromotion", promoted)
            .await
    }

    async fn reconcile_home(self: &Arc<Self>, unchanged: &[Step]) -> Result<(), String> {
        let home = self.role.context();
        self.run_steps_but(steps::RECONCILE_HOME, home.as_ref(), unchanged)
            .await
    }

    async fn make_home_ready(
        self: &Arc<Self>,
        name: &str,
        home: Option<CancelCtx>,
    ) -> Result<(), String> {
        let Some(home) = home else {
            return Ok(());
        };
        {
            let _activating = self.role.activating.lock().await;
            self.run_steps(steps::PREPARE_HOME, Some(&home)).await?;
        }
        let d = self.clone();
        self.life.go(name, async move {
            if home.wait(d.recovery_settled()).await.is_err() {
                return;
            }
            let _activating = d.role.activating.lock().await;
            if let Err(err) = d.run_steps(steps::ACTIVATE_HOME, Some(&home)).await {
                d.logf(&format!("home: {err}"));
            }
        });
        Ok(())
    }

    /// The last steps of a recovery, which no activation of the home may run beside.
    pub async fn recover_home(self: &Arc<Self>, home: Option<&CancelCtx>) -> Result<(), String> {
        let _activating = self.role.activating.lock().await;
        self.run_steps(steps::RECOVER_HOME, home).await
    }
}
