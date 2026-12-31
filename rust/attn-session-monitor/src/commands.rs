use std::sync::Arc;
use std::time::SystemTime;

use attn_harness::Error;
use attn_machine::statetrace::{Observation, Outcome};
use attn_protocol::SessionState;
use attn_rt::pausepoint;

use crate::autosettle::Dismissal;
use crate::pausepoints;
use crate::registry::{Locked, Monitor};
use crate::turns::stamp;
use crate::view::{Key, View};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandKind {
    Settle,
    HandBack,
    Snooze,
    Wake,
    CancelCountdown,
}

#[derive(Clone, Debug)]
pub struct Command {
    pub key: Key,
    pub kind: CommandKind,
    pub turn: Option<SystemTime>,
    pub until: Option<SystemTime>,
}

impl CommandKind {
    fn action(self) -> &'static str {
        match self {
            CommandKind::Snooze => "snooze",
            CommandKind::Wake => "unsnooze",
            _ => "settle",
        }
    }
}

impl Monitor {
    /// Changes the turn as the command says, and answers with the view for the caller to publish. Go calls it Do.
    pub fn decide(self: &Arc<Self>, mut command: Command, now: SystemTime) -> Result<View, Error> {
        let mut locked = self.lock();
        if locked.key() != command.key {
            return Err("the session moved to another terminal or conversation".into());
        }
        let applied = match command.kind {
            CommandKind::Settle => locked.settle(command.turn, now),
            CommandKind::HandBack => {
                let settled = locked.settle(command.turn, now);
                if settled {
                    locked.turn.agent_at = locked.turn.settled_at;
                }
                settled
            }
            CommandKind::Snooze => locked.snooze(command.turn, command.until, now),
            CommandKind::Wake => {
                command.until = command.until.or(locked.turn.snoozed_until);
                if command.until.is_none() {
                    return Ok(locked.snapshot());
                }
                locked.wake(command.until, now)
            }
            CommandKind::CancelCountdown => {
                locked.cancel_countdown();
                true
            }
        };
        match applied {
            true => Ok(locked.view()),
            false => Err(locked.refusal(&command).into()),
        }
    }

    pub fn key(self: &Arc<Self>) -> Key {
        self.lock().key()
    }

    pub fn revision(self: &Arc<Self>) -> u64 {
        self.lock().revision
    }

    pub async fn execute(
        self: &Arc<Self>,
        kind: CommandKind,
        turn: Option<SystemTime>,
        until: Option<SystemTime>,
        now: SystemTime,
    ) -> Result<(), Error> {
        let snoozes = kind == CommandKind::Snooze;
        if snoozes {
            pausepoint::at(pausepoints::SESSION_SNOOZE_ARRIVED).await;
        }
        let key = self.key();
        let command = Command {
            key,
            kind,
            turn,
            until,
        };
        let decided = self.decide(command, now);
        if snoozes {
            pausepoint::at(pausepoints::SESSION_SNOOZE_DECIDED).await;
        }
        let action = kind.action();
        let view = decided.map_err(|err| format!("{action} was not saved because {err}"))?;
        let state = view.record.core.state.as_str().to_owned();
        let reason = view.record.core.state_reason.clone();
        if !self.publish(view).await {
            let pending = format!("{action} is pending; attn will keep retrying until it is saved");
            return Err(pending.into());
        }
        if kind == CommandKind::Wake {
            self.trace_wake("user");
            return Ok(());
        }
        self.cancel_auto_settle("settled by user").await;
        let cause = match kind {
            CommandKind::HandBack => "ask answer",
            _ => "settle",
        };
        self.trace(Observation {
            source: "user".into(),
            claim: state,
            detail: reason,
            cause: cause.into(),
            outcome: Outcome::Applied,
            ..Observation::default()
        });
        Ok(())
    }
}

impl Locked<'_> {
    fn refusal(&self, command: &Command) -> String {
        if command.kind == CommandKind::Wake {
            return format!("the snooze until {} already ended", stamp(command.until));
        }
        format!(
            "the turn changed: the current turn opened at {}; {} again to apply it to that turn",
            stamp(self.turn.opened_at),
            command.kind.action()
        )
    }

    fn cancel_countdown(&mut self) {
        let removed = self.auto_settle.take().is_some();
        self.dismissal = if self.dismissal != Dismissal::Off && !removed {
            Dismissal::Off
        } else if self.state.state == SessionState::Working {
            Dismissal::Covered
        } else {
            Dismissal::Armed
        };
    }
}
