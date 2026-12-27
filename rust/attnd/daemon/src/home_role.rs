//! Whether this daemon is the home, and what changes when that does.

use std::sync::Arc;
use std::time::Instant;

use attn_rt::CancelCtx;

use crate::prelude::*;
use crate::steps;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::home_role::{HomeRole, Role, State};
use attnd_state::daemon::steps::Step;

#[methods]
impl HomeRole {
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

#[methods]
impl Daemon {
    /// A daemon that starts in the middle of a move of its home begins held.
    pub fn start_held(&self) {
        self.role.role.lock().state = State::Held;
    }

    /// A daemon that rolled a move back begins waiting for the other machine.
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
    pub async fn hold_home(self: &Arc<Self>, move_id: &str) -> Result<(), String> {
        let _changing = self.role.changing.lock().await;
        {
            let mut role = self.role.role.lock();
            if matches!(role.state, State::Held) {
                return Ok(());
            }
            role.state = State::Held;
        }
        #[expect(clippy::disallowed_methods, reason = "it times real work, for the log")]
        let began = Instant::now();
        self.run_steps(steps::HOLD_HOME, None).await?;
        self.logf(&format!(
            "home move {move_id}: home jobs ended after {} ms",
            began.elapsed().as_millis()
        ));
        Ok(())
    }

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
