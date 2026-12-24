use serde::{Deserialize, Serialize};

use super::opt::zero_list;
use super::opt::{Obj, Raw, is_false, present_raw, zero};
use super::{
    Cancel, Effects, Ended, Error, INITIALIZE_REF, PendingCall, Resolve, RunEnd, State,
    hooks_applied, settings_applied,
};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ControlState {
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub holds: bool,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub answered: bool,
    #[serde(
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub answer: Option<Raw>,
    #[serde(
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub commands: Option<Raw>,
    #[serde(deserialize_with = "zero_list", skip_serializing_if = "Vec::is_empty")]
    pub reads: Vec<String>,
    #[serde(
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub request: Option<Raw>,
}

impl ControlState {
    pub(super) fn is_zero(&self) -> bool {
        !self.holds
            && !self.answered
            && self.answer.is_none()
            && self.commands.is_none()
            && self.reads.is_empty()
            && self.request.is_none()
    }
}

#[derive(Debug, Clone, Default)]
pub struct InitializeResult {
    pub raw: Option<Raw>,
}

impl State {
    /// Applies the initialize answer and returns the Resolve its reference gets: the CLI's answer, or the refusal that
    /// ends the query when the answer does not confirm what initialize sent.
    pub(super) fn initialized(&mut self, resolve: Resolve, to: &mut dyn Effects) -> Resolve {
        self.stop_startup_clock();
        let reads = self.take_reads();
        let value = match &resolve.result {
            Ok(value) => value.clone(),
            Err(error) => {
                for reference in reads {
                    to.resolve(Resolve {
                        reference,
                        result: Err(error.clone()),
                    });
                }
                return resolve;
            }
        };
        let refusal = if self.d.mcp.sent_servers && !servers_applied(value.as_ref()) {
            Some(Error::McpServersNotApplied)
        } else if self.d.settings.sent_settings && !settings_applied(value.as_ref()) {
            Some(Error::SettingsNotApplied)
        } else if self.d.hooks.block && !hooks_applied(value.as_ref()) {
            Some(Error::HooksNotApplied)
        } else {
            None
        };
        if let Some(refusal) = refusal {
            self.refuse(Some(refusal.clone()), true, reads, to);
            return Resolve {
                reference: resolve.reference,
                result: Err(refusal),
            };
        }
        self.d.control.answered = true;
        self.d.control.answer = value.clone();
        let held = std::mem::take(&mut self.d.held);
        self.touch();
        for line in held {
            self.write(to, line.get());
        }
        for reference in reads {
            to.resolve(Resolve {
                reference,
                result: Ok(value.clone()),
            });
        }
        self.may_close_input(to);
        resolve
    }

    pub(super) fn refuse(
        &mut self,
        error: Option<Error>,
        no_grace: bool,
        reads: Vec<String>,
        to: &mut dyn Effects,
    ) {
        let failure = error.clone().unwrap_or(Error::Closed);
        self.spare_ended(failure.clone(), to);
        let calls = std::mem::take(&mut self.d.calls);
        let asks = std::mem::take(&mut self.d.asks);
        self.d.held.clear();
        self.d.ended = true;
        self.touch();
        let waiting = reads
            .into_iter()
            .chain(calls.into_iter().map(|call| call.reference));
        for reference in waiting {
            to.resolve(Resolve {
                reference,
                result: Err(failure.clone()),
            });
        }
        for ask in asks {
            to.cancel(Cancel { id: ask.id });
        }
        if self.d.frames.open {
            self.end_run(RunEnd::Exit, None, to);
        }
        self.close_input(to);
        to.ended(Ended { error, no_grace });
    }

    pub(super) fn read_answer(&mut self, reference: String, to: &mut dyn Effects) {
        if self.d.control.answered {
            let answer = self.d.control.answer.clone();
            to.resolve(Resolve {
                reference,
                result: Ok(answer),
            });
            return;
        }
        let initialize = self
            .d
            .calls
            .iter()
            .find(|c| c.reference == INITIALIZE_REF)
            .map(|c| c.id.clone());
        let Some(id) = initialize else {
            to.resolve(Resolve {
                reference,
                result: Err(Error::Closed),
            });
            return;
        };
        self.d.calls.push(PendingCall {
            id,
            reference: reference.clone(),
            redeliver: false,
        });
        self.d.control.reads.push(reference);
        self.touch();
    }

    fn take_reads(&mut self) -> Vec<String> {
        let reads = std::mem::take(&mut self.d.control.reads);
        if reads.is_empty() {
            return reads;
        }
        self.d.calls.retain(|c| !reads.contains(&c.reference));
        self.touch();
        reads
    }
}

fn servers_applied(answer: Option<&Raw>) -> bool {
    answer
        .and_then(|a| Obj::read(a.get()))
        .and_then(|a| a.checked::<bool>("mcp_servers_applied"))
        == Some(true)
}
