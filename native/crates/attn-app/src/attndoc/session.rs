use attn_protocol::{
    DocBlockCommittedOp, DocBlockOpMessage, DocBlockOpsMessage, DocBlockRefusedMessage,
};

use super::Doc;
use super::ot::{self, BlockOp};
use crate::sync_queue::{PendingMutations, RefusalOutcome};

const MAX_BLOCK_OP_REFUSALS: u32 = 2;

pub(crate) enum OnOpsOutcome {
    Ignore,
    NeedsReattach,
    Acked {
        settled: bool,
    },
    Remote {
        apply_to_view: Vec<BlockOp>,
        settled: bool,
    },
}

pub(crate) struct BlockOtSession {
    doc_id: String,
    client_id: String,
    attached: bool,
    has_server_rev: bool,
    confirmed: Doc,
    queue: PendingMutations<Vec<BlockOp>>,
}

impl BlockOtSession {
    pub(crate) fn detached(confirmed: Doc) -> Self {
        Self {
            doc_id: String::new(),
            client_id: String::new(),
            attached: false,
            has_server_rev: false,
            confirmed,
            queue: PendingMutations::new(0, MAX_BLOCK_OP_REFUSALS),
        }
    }

    pub(crate) fn attached(&self) -> bool {
        self.attached
    }

    pub(crate) fn matches(&self, doc: &str, client: &str) -> bool {
        self.attached && self.doc_id == doc && self.client_id == client
    }

    pub(crate) fn since_rev(&self) -> Option<i64> {
        self.has_server_rev.then_some(self.queue.confirmed_rev())
    }

    pub(crate) fn pending_op_id(&self) -> Option<&str> {
        self.queue.in_flight_id()
    }

    pub(crate) fn has_pending(&self) -> bool {
        self.queue.has_pending()
    }

    pub(crate) fn awaits_answer(&self) -> bool {
        self.attached
            && self
                .queue
                .in_flight()
                .is_some_and(|flight| flight.dispatched)
    }

    pub(crate) fn is_synced(&self) -> bool {
        self.queue.is_synced()
    }

    pub(crate) fn confirmed(&self) -> &Doc {
        &self.confirmed
    }

    pub(crate) fn set_confirmed(&mut self, doc: Doc) {
        self.confirmed = doc;
    }

    pub(crate) fn mark_detached(&mut self) -> Option<(String, String)> {
        self.queue.on_disconnected();
        if !self.attached {
            return None;
        }
        self.attached = false;
        Some((self.doc_id.clone(), self.client_id.clone()))
    }

    pub(crate) fn push_ops(&mut self, ops: Vec<BlockOp>) {
        if !ops.is_empty() {
            self.queue.enqueue(ops);
        }
    }

    pub(crate) fn next_message(&mut self) -> Option<DocBlockOpMessage> {
        if !self.attached {
            return None;
        }
        let flight = self
            .queue
            .begin_send_batch(|batches| batches.into_iter().flatten().collect())?;
        Some(DocBlockOpMessage {
            doc: self.doc_id.clone(),
            client: self.client_id.clone(),
            op_id: flight.id.clone(),
            base_rev: flight.base_rev,
            ops_json: ot::encode_ops_json(&flight.op),
            ..DocBlockOpMessage::new()
        })
    }

    pub(crate) fn adopt_snapshot(
        &mut self,
        doc_id: String,
        client_id: String,
        rev: i64,
        snapshot: Doc,
        pending_op_applied: Option<bool>,
        since_ops: Option<&[DocBlockCommittedOp]>,
    ) -> Doc {
        self.doc_id = doc_id;
        self.client_id = client_id;
        self.attached = true;

        if self.apply_since_ops_if_contiguous(rev, &snapshot, since_ops) {
            self.has_server_rev = true;
            self.confirmed = snapshot.clone();
            self.queue.reconcile_snapshot(rev, pending_op_applied);
            return self.apply_pending_onto(&snapshot);
        }

        self.has_server_rev = true;
        let old_confirmed = std::mem::replace(&mut self.confirmed, snapshot.clone());
        let landed_flight = self.queue.reconcile_snapshot(rev, pending_op_applied);
        let base_doc = match landed_flight {
            Some(ops) => ot::apply_ops(&old_confirmed, &ops)
                .map(|(doc, _)| doc)
                .unwrap_or(old_confirmed),
            None => old_confirmed,
        };

        let mut remote_diff = ot::diff_doc_for_rebase(&base_doc, &snapshot);
        if !remote_diff.is_empty() {
            self.queue.transform_pending(|ops| {
                let next = ot::transform_ops(ops, &remote_diff, false);
                remote_diff = ot::transform_ops(&remote_diff, ops, true);
                *ops = next;
            });
            self.queue.prune_empty(Vec::is_empty);
        }

        self.apply_pending_onto(&snapshot)
    }

    fn apply_since_ops_if_contiguous(
        &mut self,
        snapshot_rev: i64,
        snapshot: &Doc,
        since_ops: Option<&[DocBlockCommittedOp]>,
    ) -> bool {
        if !self.has_server_rev {
            return false;
        }
        let Some(entries) = since_ops else {
            return false;
        };
        let start_rev = self.queue.confirmed_rev();
        let expected_len = snapshot_rev - start_rev;
        if expected_len <= 0 || entries.len() as i64 != expected_len {
            return false;
        }
        let mut decoded = Vec::with_capacity(entries.len());
        for (idx, entry) in entries.iter().enumerate() {
            if entry.rev != start_rev + 1 + idx as i64 {
                return false;
            }
            let Ok(ops) = ot::decode_ops_json(&entry.ops_json) else {
                return false;
            };
            decoded.push((entry.rev, entry.op_id.as_str(), ops));
        }

        let mut staged_confirmed = self.confirmed.clone();
        let mut staged_queue = self.queue.clone();
        for (rev, op_id, server_ops) in decoded {
            let Ok((next_confirmed, committed_server)) =
                ot::apply_ops(&staged_confirmed, &server_ops)
            else {
                return false;
            };
            staged_confirmed = next_confirmed;
            if staged_queue.ack(op_id, rev).is_some() {
                continue;
            }
            staged_queue.advance_rev(rev);
            let mut to_transform = committed_server;
            staged_queue.transform_pending(|ops| {
                let next = ot::transform_ops(ops, &to_transform, false);
                to_transform = ot::transform_ops(&to_transform, ops, true);
                *ops = next;
            });
            staged_queue.prune_empty(Vec::is_empty);
        }
        if staged_confirmed != *snapshot {
            return false;
        }
        self.confirmed = staged_confirmed;
        self.queue = staged_queue;
        true
    }

    fn apply_pending_onto(&mut self, snapshot: &Doc) -> Doc {
        let mut doc = snapshot.clone();
        self.queue.transform_pending(|ops| {
            let mut kept = Vec::with_capacity(ops.len());
            for op in std::mem::take(ops) {
                if let Ok((next, committed)) = ot::apply_ops(&doc, std::slice::from_ref(&op)) {
                    doc = next;
                    kept.extend(committed);
                }
            }
            *ops = kept;
        });
        self.queue.prune_empty(Vec::is_empty);
        doc
    }

    pub(crate) fn on_ops(&mut self, msg: &DocBlockOpsMessage) -> OnOpsOutcome {
        let current_rev = self.queue.confirmed_rev();
        let acks_in_flight = self.queue.in_flight_id() == Some(msg.op_id.as_str());
        if msg.rev <= current_rev && !acks_in_flight {
            return OnOpsOutcome::Ignore;
        }
        if msg.rev > current_rev + 1 {
            return OnOpsOutcome::NeedsReattach;
        }

        let stale_ack = acks_in_flight && msg.rev <= current_rev;
        let server_ops = if stale_ack {
            Vec::new()
        } else {
            let Ok(ops) = ot::decode_ops_json(&msg.ops_json) else {
                return OnOpsOutcome::NeedsReattach;
            };
            ops
        };

        let committed_server = match ot::apply_ops(&self.confirmed, &server_ops) {
            Ok((confirmed, committed)) if super::can_be_drawn(&confirmed) => {
                self.confirmed = confirmed;
                committed
            }
            _ => return OnOpsOutcome::NeedsReattach,
        };

        if acks_in_flight {
            self.queue.ack(&msg.op_id, msg.rev);
            return OnOpsOutcome::Acked {
                settled: self.queue.is_synced(),
            };
        }

        self.queue.advance_rev(msg.rev);
        let mut to_apply = committed_server;
        self.queue.transform_pending(|ops| {
            let next = ot::transform_ops(ops, &to_apply, false);
            to_apply = ot::transform_ops(&to_apply, ops, true);
            *ops = next;
        });
        OnOpsOutcome::Remote {
            apply_to_view: to_apply,
            settled: self.queue.is_synced(),
        }
    }

    pub(crate) fn on_refused(&mut self, msg: &DocBlockRefusedMessage) -> Option<RefusalOutcome> {
        let op_id = msg.op_id.as_deref().filter(|id| !id.is_empty());
        self.queue.on_refused(op_id, msg.error.clone())
    }
}
