use serde::{Deserialize, Serialize};

use super::opt::{is_false, zero};
use super::{Cancel, Effects, Ended, Error, ExitError, Exited, Resolve, RunEnd, State};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ErrorsState {
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub result_error: bool,
    #[serde(deserialize_with = "zero", skip_serializing_if = "String::is_empty")]
    pub startup_failure_reason: String,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub model_less_turn_ended: bool,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub error_before_model_less_turns: bool,
}

impl State {
    pub(super) fn exited(&mut self, ev: Exited, to: &mut dyn Effects) {
        let ended = self.end_error(&ev);
        let unanswered = ended.clone().unwrap_or(Error::Closed);
        self.spare_ended(unanswered.clone(), to);
        let calls = std::mem::take(&mut self.d.calls);
        let asks = std::mem::take(&mut self.d.asks);
        self.d.ended = true;
        self.touch();
        for call in calls {
            to.resolve(Resolve {
                reference: call.reference,
                result: Err(unanswered.clone()),
            });
        }
        for ask in asks {
            to.cancel(Cancel { id: ask.id });
        }
        if self.d.frames.open {
            self.end_run(RunEnd::Exit, None, to);
        }
        to.ended(Ended {
            error: ended,
            no_grace: false,
        });
    }

    fn end_error(&self, ev: &Exited) -> Option<Error> {
        if self.d.lifecycle.aborted {
            return Some(Error::Aborted);
        }
        if self.d.lifecycle.closing || ev.code == Some(0) {
            return None;
        }
        let from_result = self.d.errors.result_error
            || (self.d.errors.model_less_turn_ended && self.d.errors.error_before_model_less_turns);
        let startup_failure_reason = if self.d.errors.result_error {
            self.d.errors.startup_failure_reason.clone()
        } else {
            String::new()
        };
        Some(Error::Exit(Box::new(ExitError {
            code: ev.code,
            signal: ev.signal.clone(),
            stderr: ev.stderr.clone(),
            from_result,
            startup_failure_reason,
        })))
    }
}
