use serde_json::Value;

use crate::sync_queue::{PendingMutations, RefusalOutcome};

/// How long editing pauses before the draft is saved: an annotation note's pause, measured to
/// clear an ordinary gap between keystrokes, 100 to 250 ms.
pub(crate) const PAUSE: f64 = 0.4;

/// Saves one draft whole after each pause in its editing, and says when another window's or
/// device's save may replace it.
pub(crate) struct DraftSync {
    queue: PendingMutations<Value>,
    next_generation: i64,
    confirmed_form: Value,
    last_seen_form: Value,
    sent_form: Option<Value>,
    debounce_at: Option<f64>,
}

pub(crate) struct Sending {
    op_id: String,
    pub(crate) generation: i64,
    pub(crate) form: Value,
}

pub(crate) enum Due {
    Now,
    At(f64),
    Nothing,
}

pub(crate) enum Saved {
    Lost,
    Stale(i64),
    Refused(String),
    OwnerGone,
    Done(i64),
}

/// How a draft edited out of the daemon's reach stands to the one the daemon holds.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Meeting {
    Ours,
    Theirs,
    Both,
}

impl Default for DraftSync {
    fn default() -> Self {
        Self::restored(0, Value::Null)
    }
}

impl DraftSync {
    pub(crate) fn restored(generation: i64, form: Value) -> Self {
        Self {
            queue: PendingMutations::new_latest_value(generation, 1),
            next_generation: generation,
            confirmed_form: form.clone(),
            last_seen_form: form,
            sent_form: None,
            debounce_at: None,
        }
    }

    pub(crate) fn unconfirmed(generation: i64, sent_form: Option<Value>) -> Self {
        Self {
            sent_form,
            ..Self::restored(generation, Value::Null)
        }
    }

    pub(crate) fn generation(&self) -> i64 {
        self.queue.confirmed_rev()
    }

    pub(crate) fn sent_form(&self) -> Option<&Value> {
        self.sent_form.as_ref()
    }

    pub(crate) fn last_error(&self) -> Option<&str> {
        self.queue.last_error()
    }

    pub(crate) fn holds(&self, form: &Value) -> bool {
        self.queue.is_synced() && *form == self.confirmed_form
    }

    pub(crate) fn can_adopt_remote(&self, remote_generation: i64, current_form: &Value) -> bool {
        remote_generation > self.queue.confirmed_rev() && self.holds(current_form)
    }

    pub(crate) fn set_synced(&mut self, generation: i64, form: Value) {
        self.queue.set_confirmed_rev(generation);
        self.queue.clear_error();
        self.next_generation = self.next_generation.max(generation);
        self.confirmed_form = form.clone();
        self.last_seen_form = form;
        self.sent_form = None;
        self.debounce_at = None;
    }

    /// Meets the daemon's draft after a time apart. `follows` is false while something here is not
    /// in the form, which theirs would wipe.
    pub(crate) fn meet(
        &mut self,
        stored: (i64, &Value),
        current_form: &Value,
        follows: bool,
    ) -> Meeting {
        let (generation, stored_form) = stored;
        let known = generation <= self.queue.confirmed_rev()
            || self.sent_form.as_ref() == Some(stored_form)
            || self.confirmed_form == *stored_form
            || current_form == stored_form;
        let unchanged_here = follows && *current_form == self.confirmed_form;
        if !known && unchanged_here {
            return Meeting::Theirs;
        }
        self.queue.restart(generation);
        if current_form == stored_form {
            self.queue.clear_error();
        }
        self.next_generation = generation;
        self.confirmed_form = stored_form.clone();
        self.last_seen_form = stored_form.clone();
        self.sent_form = None;
        self.debounce_at = None;
        match known {
            true => Meeting::Ours,
            false => Meeting::Both,
        }
    }

    pub(crate) fn on_disconnected(&mut self) {
        self.queue.on_disconnected();
        self.queue.resume();
    }

    pub(crate) fn note(&mut self, form: Value, now: f64, pause: f64) {
        if form == self.last_seen_form {
            return;
        }
        self.last_seen_form = form.clone();
        if form == self.confirmed_form && self.queue.is_synced() {
            self.debounce_at = None;
        } else {
            self.queue.replace_queued(form);
            self.debounce_at = Some(now + pause);
        }
    }

    pub(crate) fn due(&mut self, now: f64) -> Due {
        if !self.queue.has_ready_to_send() {
            self.debounce_at = None;
            return Due::Nothing;
        }
        let at = *self.debounce_at.get_or_insert(now + PAUSE);
        if now < at {
            return Due::At(at);
        }
        self.debounce_at = None;
        Due::Now
    }

    pub(crate) fn begin(&mut self, current: Value) -> Option<Sending> {
        if current != self.last_seen_form {
            self.last_seen_form = current.clone();
            self.queue.replace_queued(current);
        }
        let flight = self.queue.begin_send()?;
        let (op_id, form) = (flight.id.clone(), flight.op.clone());
        self.next_generation = self.next_generation.max(self.queue.confirmed_rev()) + 1;
        self.debounce_at = None;
        self.sent_form = Some(form.clone());
        Some(Sending {
            op_id,
            generation: self.next_generation,
            form,
        })
    }

    /// Lets what waits for a pause go at once.
    pub(crate) fn hurry(&mut self) {
        self.debounce_at = self.debounce_at.map(|_| f64::NEG_INFINITY);
    }

    /// Takes the daemon's answer. Answers whether the next save goes out at once.
    pub(crate) fn answered(&mut self, sent: Sending, saved: Saved) -> bool {
        match saved {
            Saved::Lost => {
                self.queue.on_transport_lost(&sent.op_id);
                false
            }
            Saved::Stale(generation) => {
                self.queue.set_confirmed_rev(generation);
                self.next_generation = self.next_generation.max(generation);
                self.queue.on_transport_lost(&sent.op_id);
                true
            }
            Saved::Refused(why) => {
                let outcome = self.queue.on_refused(Some(&sent.op_id), why);
                outcome == Some(RefusalOutcome::Retry) && self.debounce_at.is_none()
            }
            Saved::OwnerGone => {
                self.queue.ack(&sent.op_id, sent.generation);
                self.confirmed_form = sent.form;
                self.sent_form = None;
                false
            }
            Saved::Done(generation) => {
                let rev = sent.generation.max(generation);
                if self.queue.ack(&sent.op_id, rev).is_some() {
                    self.confirmed_form = sent.form;
                    self.sent_form = None;
                }
                self.queue.has_ready_to_send() && self.debounce_at.is_none()
            }
        }
    }
}
