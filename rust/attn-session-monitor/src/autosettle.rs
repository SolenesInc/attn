use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::protocol::AGENT_SHELL;
use attn_harness::{attention, sessionstate};
use attn_machine::statetrace::{Observation, Outcome};
use attn_protocol::SessionState;
use attn_rt::clock::FuncTimer;

use crate::commands::{Command, CommandKind};
use crate::lane::RunRef;
use crate::registry::{Locked, Monitor};
use attn_harness::runtime::Settler;

const HOLD_QUIET_WINDOW: Duration = Duration::from_secs(5);

pub const AUTO_SETTLE_TIMER: &str = "autoSettle";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AutoSettlePhase {
    Arming = 0,
    Counting = 1,
    Held = 2,
}

pub(crate) struct AutoSettleTimer {
    id: u64,
    _timer: FuncTimer,
    pub phase: AutoSettlePhase,
    /// The phase that a held one goes back to.
    resume: AutoSettlePhase,
    pub fires_at: SystemTime,
    run: Option<RunRef>,
    opened: Option<SystemTime>,
}

impl AutoSettleTimer {
    pub(crate) fn visible(&self) -> bool {
        match self.phase {
            AutoSettlePhase::Arming => false,
            AutoSettlePhase::Counting => true,
            AutoSettlePhase::Held => self.resume == AutoSettlePhase::Counting,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutoSettleSettings {
    pub enabled: bool,
    pub arm: Duration,
    pub countdown: Duration,
}

/// Whether the user turned the countdown down for the next run, or for the one that runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Dismissal {
    #[default]
    Off,
    Armed,
    Covered,
}

/// What came of the user's answer to a countdown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CountdownAnswer {
    pub answered: bool,
    pub had_pending: bool,
    pub rearmed: bool,
}

impl Locked<'_> {
    pub(crate) fn sync_auto_settle(&mut self) {
        self.observe_phase();
        if self.state.state != SessionState::Working {
            if self.dismissal == Dismissal::Covered {
                self.dismissal = Dismissal::Off;
            }
            self.auto_settle = None;
            return;
        }
        if self.quiet_notification_run()
            && !self.input.notification_keeps_turn()
            && self.turn_owed()
            && self.input.run_started_after(self.turn.opened_at)
            && !self.turn_by_agent()
            && self.policy.quiet_notifications
        {
            let now = self.wall();
            self.settle_for_agent(now, Settler::Attn);
            let line = format!("turn settled by a notification run: session={}", self.label);
            self.host().log(line);
        }
        if self.dismissal != Dismissal::Off {
            self.dismissal = Dismissal::Covered;
        }
        self.arm_auto_settle();
    }

    pub(crate) fn arm_auto_settle_for_user_input(&mut self, run: RunRef) {
        if self.input.current_user_run() == Some(run) {
            self.arm_auto_settle();
        }
    }

    fn arm_auto_settle(&mut self) {
        let arm = self.policy.auto_settle.arm;
        if self.policy.auto_settle.enabled
            && self.state.state == SessionState::Working
            && self.dismissal == Dismissal::Off
            && self.owes_user()
            && self.input.current_user_run().is_some()
            && self.auto_settle.is_none()
        {
            self.start_auto_settle(AutoSettlePhase::Arming, arm);
        }
    }

    fn owes_user(&self) -> bool {
        self.turn_owed() && !attention::excluded(self.agent == AGENT_SHELL)
    }

    fn hold_auto_settle(&mut self, resume: AutoSettlePhase, window: Duration) {
        self.start_auto_settle(AutoSettlePhase::Held, window);
        if let Some(timer) = &mut self.auto_settle {
            timer.resume = resume;
        }
    }

    fn start_auto_settle(&mut self, phase: AutoSettlePhase, window: Duration) {
        self.auto_settle = None;
        self.timers += 1;
        let (monitor, id) = (self.monitor.clone(), self.timers);
        let host = self.host();
        let fires_at = host.clock().wall() + window;
        let timer = host
            .life()
            .after_func(host.clock(), AUTO_SETTLE_TIMER, window, move || {
                Box::pin(async move { monitor.auto_settle_fire(id).await })
            });
        self.auto_settle = Some(AutoSettleTimer {
            id,
            _timer: timer,
            phase,
            resume: AutoSettlePhase::Arming,
            fires_at,
            run: self.input.current_user_run(),
            opened: self.turn.opened_at,
        });
    }

    fn run_auto_settle(&mut self, fired: &AutoSettleTimer) -> &'static str {
        let settings = self.policy.auto_settle.clone();
        if !settings.enabled {
            return "disabled";
        }
        let policy = sessionstate::policy_for(&self.policy.signals);
        if sessionstate::classifier_verdict_pending(&self.evidence, &policy, self.wall()) {
            return "classifying";
        }
        if self.state.state != SessionState::Working {
            return "not-working";
        }
        let current = self.input.current_user_run();
        if current.is_none() || current != fired.run {
            return "wrong-run";
        }
        if self.turn.opened_at.is_none() || self.turn.opened_at != fired.opened {
            return "wrong-turn";
        }
        if !self.owes_user() {
            return "not-owed";
        }
        let held = fired.phase == AutoSettlePhase::Held;
        let phase = if held { fired.resume } else { fired.phase };
        let quiet = self.quiet_remaining(self.activity_at, HOLD_QUIET_WINDOW);
        if !quiet.is_zero() {
            self.hold_auto_settle(phase, quiet);
            return "held";
        }
        if held {
            let window = match phase {
                AutoSettlePhase::Counting => settings.countdown,
                _ => settings.arm,
            };
            self.start_auto_settle(phase, window);
            return "resumed";
        }
        if phase == AutoSettlePhase::Arming {
            self.start_auto_settle(AutoSettlePhase::Counting, settings.countdown);
            return "counting";
        }
        let now = self.wall();
        match self.settle(fired.opened, now) {
            true => "settled",
            false => "settle-failed",
        }
    }
}

impl Monitor {
    pub async fn sync_auto_settle(self: &Arc<Self>) {
        let view = {
            let mut locked = self.lock();
            locked.sync_auto_settle();
            locked.view()
        };
        self.publish(view).await;
    }

    pub fn arm_auto_settle(self: &Arc<Self>) {
        self.lock().arm_auto_settle();
    }

    pub async fn hold_auto_settle(self: &Arc<Self>) {
        let (view, resume) = {
            let mut locked = self.await_submit(true).await;
            let phase = locked.auto_settle.as_ref().map(|timer| timer.phase);
            let Some(resume) = phase.filter(|phase| *phase != AutoSettlePhase::Held) else {
                return;
            };
            locked.hold_auto_settle(resume, HOLD_QUIET_WINDOW);
            (locked.view(), resume)
        };
        self.publish(view).await;
        if self.registry.host.debug() {
            let (label, resume) = (self.label(), resume as i32);
            self.log(format!(
                "auto-settle held: session={label} resume_phase={resume}"
            ));
        }
    }

    pub async fn cancel_auto_settle(self: &Arc<Self>, reason: &str) {
        let view = {
            let mut locked = self.lock();
            if locked.auto_settle.take().is_none() {
                return;
            }
            locked.view()
        };
        self.publish(view).await;
        if self.registry.host.debug() {
            let label = self.label();
            self.log(format!(
                "auto-settle canceled: session={label} reason={reason}"
            ));
        }
    }

    pub fn stop_auto_settle(self: &Arc<Self>) {
        self.lock().auto_settle = None;
    }

    pub async fn clear_auto_settle(self: &Arc<Self>) {
        let view = {
            let mut locked = self.lock();
            let timer = locked.auto_settle.take();
            let was_visible = timer.is_some_and(|timer| timer.visible());
            let dismissal = std::mem::take(&mut locked.dismissal);
            if !was_visible && dismissal == Dismissal::Off {
                return;
            }
            locked.view()
        };
        self.publish(view).await;
    }

    async fn auto_settle_fire(self: &Arc<Self>, id: u64) {
        let (action, phase, view, label) = {
            let mut locked = self.lock();
            let Some(fired) = locked.auto_settle.take_if(|timer| timer.id == id) else {
                return;
            };
            let action = locked.run_auto_settle(&fired);
            (
                action,
                fired.phase as i32,
                locked.view(),
                locked.label.clone(),
            )
        };
        self.publish(view).await;
        if action == "settled" {
            self.trace_settle();
        }
        if self.registry.host.debug() {
            self.log(format!(
                "auto-settle fire: session={label} phase={phase} outcome={action}"
            ));
        }
    }

    pub fn trace_settle(self: &Arc<Self>) {
        let state = self.lock().state.state.as_str().to_owned();
        self.trace(Observation {
            source: "user".into(),
            claim: state,
            cause: "settle".into(),
            outcome: Outcome::Applied,
            ..Observation::default()
        });
    }

    pub async fn answer_countdown(self: &Arc<Self>) -> CountdownAnswer {
        let (had_pending, disarm, working, key) = {
            let locked = self.lock();
            let had_pending = locked.auto_settle.is_some();
            let disarm = locked.dismissal != Dismissal::Off && !had_pending;
            let working = locked.state.state == SessionState::Working;
            (had_pending, disarm, working, locked.key())
        };
        let cancel = Command {
            key,
            kind: CommandKind::CancelCountdown,
            turn: None,
            until: None,
        };
        let answered = match self.decide(cancel, self.registry.host.clock().wall()) {
            Ok(view) => self.publish(view).await,
            Err(_) => false,
        };
        if answered && disarm && working {
            self.arm_auto_settle();
        }
        CountdownAnswer {
            answered,
            had_pending,
            rearmed: answered && !disarm,
        }
    }
}
