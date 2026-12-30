use std::collections::VecDeque;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InFlight<Op> {
    pub(crate) id: String,
    pub(crate) op: Op,
    pub(crate) base_rev: i64,
    pub(crate) refusals: u32,
    pub(crate) dispatched: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RefusalOutcome {
    Retry,
    Halted,
}

#[derive(Clone, Debug)]
struct Queued<Op> {
    id: Option<String>,
    op: Op,
}

#[derive(Clone, Debug)]
pub(crate) struct PendingMutations<Op> {
    confirmed_rev: i64,
    in_flight: Option<InFlight<Op>>,
    queued: VecDeque<Queued<Op>>,
    last_error: Option<String>,
    halted: bool,
    max_refusals: u32,
    superseding: bool,
    id_prefix: String,
    next_seq: u64,
}

impl<Op> PendingMutations<Op> {
    pub(crate) fn new(confirmed_rev: i64, max_refusals: u32) -> Self {
        Self::build(confirmed_rev, max_refusals, false)
    }

    pub(crate) fn new_latest_value(confirmed_rev: i64, max_refusals: u32) -> Self {
        Self::build(confirmed_rev, max_refusals, true)
    }

    fn build(confirmed_rev: i64, max_refusals: u32, superseding: bool) -> Self {
        let raw = uuid::Uuid::new_v4().simple().to_string();
        Self {
            confirmed_rev,
            in_flight: None,
            queued: VecDeque::new(),
            last_error: None,
            halted: false,
            max_refusals: max_refusals.max(1),
            superseding,
            id_prefix: raw[..12].to_owned(),
            next_seq: 0,
        }
    }

    pub(crate) fn confirmed_rev(&self) -> i64 {
        self.confirmed_rev
    }

    pub(crate) fn set_confirmed_rev(&mut self, rev: i64) {
        self.confirmed_rev = rev;
    }

    pub(crate) fn advance_rev(&mut self, rev: i64) {
        self.confirmed_rev = self.confirmed_rev.max(rev);
    }

    pub(crate) fn in_flight(&self) -> Option<&InFlight<Op>> {
        self.in_flight.as_ref()
    }

    pub(crate) fn in_flight_id(&self) -> Option<&str> {
        self.in_flight.as_ref().map(|f| f.id.as_str())
    }

    pub(crate) fn queued(&self) -> impl Iterator<Item = &Op> + Clone {
        self.queued.iter().map(|item| &item.op)
    }

    pub(crate) fn take_queued(&mut self) -> VecDeque<Op> {
        std::mem::take(&mut self.queued)
            .into_iter()
            .map(|item| item.op)
            .collect()
    }

    pub(crate) fn take_over(&mut self, mut newer: Self) {
        if !self.has_pending() {
            *self = newer;
            return;
        }
        if newer.in_flight.as_ref().is_some_and(|f| f.dispatched) {
            let mut older = VecDeque::new();
            if let Some(flight) = self.in_flight.take() {
                older.push_back(Queued {
                    id: Some(flight.id),
                    op: flight.op,
                });
            }
            older.append(&mut self.queued);
            older.append(&mut newer.queued);
            newer.queued = older;
            *self = newer;
            return;
        }
        if let Some(flight) = newer.in_flight.take() {
            self.queued.push_back(Queued {
                id: Some(flight.id),
                op: flight.op,
            });
        }
        self.queued.append(&mut newer.queued);
    }

    pub(crate) fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub(crate) fn has_pending(&self) -> bool {
        self.in_flight.is_some() || !self.queued.is_empty()
    }

    pub(crate) fn is_synced(&self) -> bool {
        !self.has_pending() && !self.halted && self.last_error.is_none()
    }

    pub(crate) fn has_ready_to_send(&self) -> bool {
        !self.halted
            && (self.in_flight.as_ref().is_some_and(|f| !f.dispatched)
                || (self.in_flight.is_none() && !self.queued.is_empty()))
    }

    pub(crate) fn enqueue(&mut self, op: Op) {
        self.queued.push_back(Queued { id: None, op });
        if self.halted {
            self.halted = false;
            if let Some(flight) = &mut self.in_flight {
                flight.refusals = 0;
                flight.dispatched = false;
            }
        }
    }

    pub(crate) fn replace_queued(&mut self, op: Op) {
        if self.in_flight.as_ref().is_some_and(|f| !f.dispatched) {
            self.in_flight = None;
        }
        self.queued.clear();
        self.queued.push_back(Queued { id: None, op });
        self.halted = false;
    }

    pub(crate) fn resume(&mut self) {
        self.halted = false;
        if let Some(flight) = &mut self.in_flight {
            flight.refusals = 0;
        }
    }

    /// Forgets what waits and what is on its way, and keeps the last refusal to show.
    pub(crate) fn restart(&mut self, confirmed_rev: i64) {
        self.confirmed_rev = confirmed_rev;
        self.in_flight = None;
        self.queued.clear();
        self.halted = false;
    }

    pub(crate) fn clear_error(&mut self) {
        self.last_error = None;
    }

    fn mint_id(&mut self) -> String {
        self.next_seq += 1;
        format!("{}-{}", self.id_prefix, self.next_seq)
    }

    pub(crate) fn begin_send(&mut self) -> Option<&InFlight<Op>> {
        if self.halted {
            return None;
        }
        if let Some(flight) = &mut self.in_flight {
            if flight.dispatched {
                return None;
            }
            flight.dispatched = true;
            flight.base_rev = self.confirmed_rev;
            return self.in_flight.as_ref();
        }
        let item = self.queued.pop_front()?;
        let id = item.id.unwrap_or_else(|| self.mint_id());
        self.in_flight = Some(InFlight {
            id,
            op: item.op,
            base_rev: self.confirmed_rev,
            refusals: 0,
            dispatched: true,
        });
        self.in_flight.as_ref()
    }

    pub(crate) fn begin_send_with_id(&mut self, id: String) -> Option<&InFlight<Op>> {
        if self.halted {
            return None;
        }
        if let Some(flight) = &mut self.in_flight {
            if flight.dispatched {
                return None;
            }
            flight.dispatched = true;
            flight.base_rev = self.confirmed_rev;
            return self.in_flight.as_ref();
        }
        let item = self.queued.pop_front()?;
        let id = item.id.unwrap_or(id);
        self.in_flight = Some(InFlight {
            id,
            op: item.op,
            base_rev: self.confirmed_rev,
            refusals: 0,
            dispatched: true,
        });
        self.in_flight.as_ref()
    }

    pub(crate) fn begin_send_batch<F>(&mut self, merge: F) -> Option<&InFlight<Op>>
    where
        F: FnOnce(Vec<Op>) -> Op,
    {
        if self.halted {
            return None;
        }
        if let Some(flight) = &mut self.in_flight {
            if flight.dispatched {
                return None;
            }
            flight.dispatched = true;
            flight.base_rev = self.confirmed_rev;
            return self.in_flight.as_ref();
        }
        if self.queued.is_empty() {
            return None;
        }
        let batch: Vec<Op> = self.queued.drain(..).map(|item| item.op).collect();
        let op = merge(batch);
        let id = self.mint_id();
        self.in_flight = Some(InFlight {
            id,
            op,
            base_rev: self.confirmed_rev,
            refusals: 0,
            dispatched: true,
        });
        self.in_flight.as_ref()
    }

    pub(crate) fn ack(&mut self, id: &str, rev: i64) -> Option<Op> {
        if !self.in_flight.as_ref().is_some_and(|f| f.id == id) {
            return None;
        }
        self.confirmed_rev = self.confirmed_rev.max(rev);
        self.last_error = None;
        self.halted = false;
        self.in_flight.take().map(|f| f.op)
    }

    pub(crate) fn take_in_flight(&mut self, id: &str) -> Option<Op> {
        if !self.in_flight.as_ref().is_some_and(|f| f.id == id) {
            return None;
        }
        self.in_flight.take().map(|f| f.op)
    }

    pub(crate) fn on_disconnected(&mut self) {
        if self.superseding && !self.queued.is_empty() {
            self.in_flight = None;
            self.halted = false;
            return;
        }
        if let Some(flight) = &mut self.in_flight {
            flight.dispatched = false;
        }
    }

    pub(crate) fn on_transport_lost(&mut self, id: &str) -> bool {
        let Some(flight) = &mut self.in_flight else {
            return false;
        };
        if flight.id != id {
            return false;
        }
        if self.superseding && !self.queued.is_empty() {
            self.in_flight = None;
            self.halted = false;
            return true;
        }
        flight.dispatched = false;
        true
    }

    pub(crate) fn on_refused(&mut self, id: Option<&str>, error: String) -> Option<RefusalOutcome> {
        match id {
            Some(op_id) => {
                if !self.in_flight.as_ref().is_some_and(|f| f.id == op_id) {
                    return None;
                }
                self.last_error = Some(error);
                if self.superseding && !self.queued.is_empty() {
                    self.in_flight = None;
                    self.halted = false;
                    return Some(RefusalOutcome::Retry);
                }
                let flight = self.in_flight.as_mut().expect("checked above");
                flight.dispatched = false;
                flight.refusals += 1;
                if flight.refusals >= self.max_refusals {
                    self.halted = true;
                    Some(RefusalOutcome::Halted)
                } else {
                    Some(RefusalOutcome::Retry)
                }
            }
            None => {
                if let Some(flight) = &mut self.in_flight {
                    flight.dispatched = false;
                }
                Some(RefusalOutcome::Retry)
            }
        }
    }

    pub(crate) fn reconcile_snapshot(
        &mut self,
        snapshot_rev: i64,
        pending_op_applied: Option<bool>,
    ) -> Option<Op> {
        self.confirmed_rev = snapshot_rev;
        if pending_op_applied == Some(true) {
            self.last_error = None;
            self.halted = false;
            return self.in_flight.take().map(|f| f.op);
        }
        if let Some(flight) = &mut self.in_flight {
            flight.dispatched = false;
        }
        None
    }

    pub(crate) fn transform_pending<F>(&mut self, mut transform: F)
    where
        F: FnMut(&mut Op),
    {
        if let Some(flight) = &mut self.in_flight {
            transform(&mut flight.op);
        }
        for item in &mut self.queued {
            transform(&mut item.op);
        }
    }

    pub(crate) fn prune_empty<F>(&mut self, mut is_empty: F)
    where
        F: FnMut(&Op) -> bool,
    {
        if self
            .in_flight
            .as_ref()
            .is_some_and(|f| !f.dispatched && is_empty(&f.op))
        {
            self.in_flight = None;
        }
        self.queued.retain(|item| !is_empty(&item.op));
    }
}
