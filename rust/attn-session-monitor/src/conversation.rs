use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::crashpoint;
use attn_harness::Error;
use attn_harness::harness::{Kind, SessionFacts, TerminalID};
use attn_harness::moment;
use attn_harness::runtime::{ConversationObservation, StandingVerdict, TurnStamps};
use attn_harness::sessionstate::{self, Claim, Observation, Source};
use attn_protocol::go_values::STATE_IDLE;
use attn_rt::{CancelCtx, pausepoint};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::pausepoints;
use crate::registry::{Host, Known, Locked, Monitor, Registry, TerminalWatch};
use crate::view::{Conversation, ConversationProposal, StateView, View};

pub const CRASH_CONVERSATION_PENDING: &str = "monitor-conversation-pending";

/// A conversation that a session moves to, until its session is known.
pub(crate) struct PendingConversation {
    saved: SavedConversation,
    /// None for one that the store kept, until RebuildCandidates.
    candidate: Option<Arc<Monitor>>,
    terminal: TerminalID,
    receipt: Option<Arc<ConversationReceipt>>,
}

impl PendingConversation {
    pub fn stored(saved: SavedConversation) -> PendingConversation {
        PendingConversation {
            saved,
            candidate: None,
            terminal: TerminalID::new(),
            receipt: None,
        }
    }

    fn native_id(&self) -> &str {
        &self.saved.conversation.observation.native_id
    }

    fn is_for(&self, monitor: &Arc<Monitor>) -> bool {
        let candidate = self.candidate.as_ref();
        candidate.is_some_and(|candidate| Arc::ptr_eq(candidate, monitor))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "StoredConversation", into = "StoredConversation")]
pub struct SavedConversation {
    pub conversation: Conversation,
    pub progress: Option<ConversationProgress>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct StoredConversation {
    #[serde(rename = "NativeID")]
    native_id: String,
    transcript_path: String,
    #[serde(skip_serializing_if = "attn_rt::gojson::is_default")]
    forked: bool,
    proposal: u8,
    terminal: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    run: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    progress: Option<ConversationProgress>,
}

impl From<SavedConversation> for StoredConversation {
    fn from(saved: SavedConversation) -> StoredConversation {
        let conversation = saved.conversation;
        StoredConversation {
            native_id: conversation.observation.native_id,
            transcript_path: conversation.observation.transcript_path,
            forked: conversation.observation.forked,
            proposal: conversation.proposal as u8,
            terminal: conversation.terminal,
            run: conversation.run,
            progress: saved.progress,
        }
    }
}

impl From<StoredConversation> for SavedConversation {
    fn from(stored: StoredConversation) -> SavedConversation {
        SavedConversation {
            conversation: Conversation {
                observation: ConversationObservation {
                    native_id: stored.native_id,
                    transcript_path: stored.transcript_path,
                    forked: stored.forked,
                },
                proposal: match stored.proposal {
                    0 => ConversationProposal::Observed,
                    _ => ConversationProposal::Reported,
                },
                terminal: stored.terminal,
                run: stored.run,
            },
            progress: stored.progress,
        }
    }
}

impl From<Conversation> for SavedConversation {
    fn from(conversation: Conversation) -> SavedConversation {
        SavedConversation {
            conversation,
            progress: None,
        }
    }
}

impl From<SavedConversation> for Conversation {
    fn from(saved: SavedConversation) -> Conversation {
        saved.conversation
    }
}

/// What a conversation did before its session was known.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ConversationProgress {
    pub state: String,
    #[serde(with = "moment")]
    pub since: Option<SystemTime>,
    #[serde(with = "moment")]
    pub updated: Option<SystemTime>,
    pub turn: TurnStamps,
    #[serde(with = "moment")]
    pub last_model_request_at: Option<SystemTime>,
    #[serde(with = "moment")]
    pub judged_through: Option<SystemTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standing_verdict: Option<StandingVerdict>,
    #[serde(skip_serializing_if = "Option::is_none", with = "observation")]
    pub harness_event: Option<Observation>,
}

mod observation {
    use std::time::SystemTime;

    use attn_harness::moment;
    use attn_rt::golang::zero_time;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::{Claim, Observation, Source};
    use attn_harness::Named;

    #[derive(Default, Serialize, Deserialize)]
    #[serde(rename_all = "PascalCase", default)]
    struct Stored {
        source: String,
        claim: String,
        detail: String,
        #[serde(with = "moment")]
        observed_at: Option<SystemTime>,
    }

    pub fn serialize<S: Serializer>(seen: &Option<Observation>, to: S) -> Result<S::Ok, S::Error> {
        let stored = seen.as_ref().map(|seen| Stored {
            source: seen.source.to_string(),
            claim: seen.claim.to_string(),
            detail: seen.detail.clone(),
            observed_at: Some(seen.observed_at),
        });
        stored.serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        from: D,
    ) -> Result<Option<Observation>, D::Error> {
        let stored = Option::<Stored>::deserialize(from)?;
        Ok(stored.and_then(|stored| {
            Some(Observation {
                source: Source::read(&stored.source)?,
                claim: Claim::read(&stored.claim)?,
                detail: stored.detail,
                observed_at: stored.observed_at.unwrap_or_else(zero_time),
            })
        }))
    }
}

/// Tells whoever proposed a conversation once it has a session.
#[derive(Debug, Default)]
pub struct ConversationReceipt {
    done: CancellationToken,
    err: Mutex<Option<String>>,
    moves: bool,
    recorded: bool,
}

impl ConversationReceipt {
    fn new(moves: bool, recorded: bool) -> Arc<ConversationReceipt> {
        Arc::new(ConversationReceipt {
            moves,
            recorded,
            ..ConversationReceipt::default()
        })
    }

    pub fn must_wait(&self) -> bool {
        !self.moves && !self.recorded
    }

    pub async fn wait(&self, ctx: &CancelCtx) -> Result<(), Error> {
        ctx.wait(self.done.cancelled()).await?;
        match self.err.lock().clone() {
            Some(err) => Err(err.into()),
            None => Ok(()),
        }
    }

    fn settle(&self, err: &str) {
        if !err.is_empty() {
            *self.err.lock() = Some(err.into());
        }
        self.done.cancel();
    }
}

fn saved_conversations(pending: &[PendingConversation]) -> Vec<SavedConversation> {
    pending
        .iter()
        .map(|pending| pending.saved.clone())
        .collect()
}

impl Monitor {
    fn conversation_progress(self: &Arc<Self>) -> ConversationProgress {
        let locked = self.lock();
        let busy = locked.watch.terminal.lock().last_busy_at;
        let event = locked.evidence.last_harness_event.as_ref();
        ConversationProgress {
            state: locked.state.state.clone(),
            since: locked.state.since,
            updated: locked.state.updated,
            turn: locked.turn,
            last_model_request_at: locked.last_model_request_at,
            judged_through: locked.judged_through,
            standing_verdict: locked.standing_verdict_at(busy).cloned(),
            harness_event: event
                .filter(|e| !sessionstate::superseded_by_busy(busy, e.observed_at))
                .cloned(),
        }
    }

    /// The receipt of the proposal, and whether it was saved and shown.
    pub async fn propose_conversation(
        self: &Arc<Self>,
        observation: ConversationObservation,
        proposal: ConversationProposal,
        terminal: &str,
        run: &str,
    ) -> (Option<Arc<ConversationReceipt>>, bool) {
        let proposed = Conversation {
            observation,
            proposal,
            terminal: terminal.into(),
            run: run.into(),
        };
        let mut monitor = self.clone();
        loop {
            match monitor.propose(&proposed).await {
                Ok(answer) => return answer,
                Err(current) => monitor = current,
            }
        }
    }

    /// Err with the monitor that has the terminal now.
    async fn propose(
        self: &Arc<Self>,
        proposed: &Conversation,
    ) -> Result<(Option<Arc<ConversationReceipt>>, bool), Arc<Monitor>> {
        let native = &proposed.observation.native_id;
        let terminal = self.named_or_own(&proposed.terminal).await;
        let (same, in_place, recorded, linked, profile, bound_at_start) = {
            let locked = self.lock();
            let recorded = locked.conversation == *native;
            (
                locked.conversation_input.observation == proposed.observation,
                self.takes_in_place(&locked, native),
                recorded,
                locked.watch.linked,
                locked.profile.clone(),
                !locked.session.is_empty(),
            )
        };
        let registry = &self.registry;
        if same {
            return Ok((registry.known.lock().receipt(&terminal, native), true));
        }
        self.still_has(&registry.known.lock(), &terminal)?;
        if !in_place && bound_at_start && !linked {
            self.finish_and_settle_usage().await;
        }
        let mut candidate = match in_place {
            true => self.clone(),
            false => {
                let now = registry.host.clock().wall();
                self.new_candidate(proposed.clone(), Some(now))
            }
        };
        let mut order = registry.pending_order.lock().await;
        if !in_place && !linked && !bound_at_start && !self.session().is_empty() {
            drop(order);
            self.finish_and_settle_usage().await;
            order = registry.pending_order.lock().await;
        }
        let (owner, view, receipt) = {
            let mut known = registry.known.lock();
            self.still_has(&known, &terminal)?;
            if in_place && !self.takes_in_place(&self.lock(), native) {
                return Err(self.clone());
            }
            if linked && let Some(existing) = known.conversation(&profile, native) {
                candidate = existing;
            }
            let mut saved = SavedConversation {
                conversation: proposed.clone(),
                progress: None,
            };
            if !Arc::ptr_eq(&candidate, self) {
                candidate.take_user_submit(self);
                saved.progress = Some(candidate.conversation_progress());
            }
            let owner = known.owners.get(&terminal).unwrap_or(self).clone();
            let mut locked = owner.lock();
            let mut moves = !proposed.terminal.is_empty() && !in_place;
            for pending in &locked.pending_conversations {
                if pending.terminal == terminal
                    && pending.native_id() == native
                    && let Some(receipt) = &pending.receipt
                {
                    moves = receipt.moves;
                }
            }
            let receipt = ConversationReceipt::new(moves, recorded);
            locked.pending_conversations.push(PendingConversation {
                saved,
                candidate: Some(candidate.clone()),
                terminal: terminal.clone(),
                receipt: Some(receipt.clone()),
            });
            locked.pending_dirty = true;
            let view = locked.view();
            drop(locked);
            known.monitors.insert(candidate.id, candidate.clone());
            known.owners.insert(terminal.clone(), owner.clone());
            known.inputs.insert(terminal, candidate.clone());
            (owner, view, receipt)
        };
        drop(order);
        candidate.arm().await;
        if !owner.save(&view).await {
            return Ok((None, false));
        }
        if !owner.save_pending().await {
            owner.release_save_if_idle(&view).await;
            return Ok((None, false));
        }
        crashpoint::at(CRASH_CONVERSATION_PENDING).await;
        let published = owner.publish(view.clone()).await;
        if !published {
            owner.release_save_if_idle(&view).await;
        }
        Ok((Some(receipt), published))
    }

    /// Whether the monitor's session itself goes on in the conversation. A session in none yet takes one, and any other that
    /// comes before that one is settled gets a monitor of its own.
    fn takes_in_place(self: &Arc<Self>, locked: &Locked<'_>, native: &str) -> bool {
        if !locked.conversation.is_empty() {
            return locked.conversation == native;
        }
        let mut pending = locked.pending_conversations.iter();
        !pending.any(|pending| pending.is_for(self) && pending.native_id() != native)
    }

    /// The terminal that a proposal names, or else the one that the monitor shows.
    async fn named_or_own(self: &Arc<Self>, named: &str) -> TerminalID {
        if !named.is_empty() {
            return named.into();
        }
        match self.primary_terminal().await {
            shown if shown.is_empty() => self.lock().watch.terminal_id.clone(),
            shown => shown,
        }
    }

    fn still_has(self: &Arc<Self>, known: &Known, terminal: &str) -> Result<(), Arc<Monitor>> {
        let host = &*self.registry.host;
        match known.current_in_terminal(host, terminal) {
            Some(current) if !Arc::ptr_eq(&current, self) => Err(current),
            _ => Ok(()),
        }
    }

    fn new_candidate(
        self: &Arc<Self>,
        proposed: Conversation,
        judged_through: Option<SystemTime>,
    ) -> Arc<Monitor> {
        let now = self.registry.host.clock().wall();
        let id = self.registry.next_id();
        let candidate = {
            let from = self.lock();
            let watch = match from.watch.linked {
                true => TerminalWatch::new(from.watch.terminal_id.clone(), true),
                false => from.watch.clone(),
            };
            let mut policy = from.policy.clone();
            let known = &from.conversation_input.observation.native_id;
            if !proposed.terminal.is_empty() && proposed.observation.native_id != *known {
                policy.titles_allowed = true;
            }
            self.registry.new_monitor(id, watch, |candidate| {
                candidate.conversation = proposed.observation.native_id.clone();
                candidate.conversation_input = proposed;
                candidate.agent = from.agent.clone();
                candidate.profile = from.profile.clone();
                candidate.lifetime = from.lifetime;
                candidate.started_at = Some(now);
                candidate.directory = from.directory.clone();
                candidate.branch = from.branch.clone();
                candidate.policy = policy;
                candidate.initialized = true;
                candidate.run_record = from.run_record.clone();
                candidate.state = StateView {
                    state: STATE_IDLE.into(),
                    since: Some(now),
                    updated: Some(now),
                    ..StateView::default()
                };
                candidate.judged_through = judged_through;
                candidate.watched_since = Some(now);
            })
        };
        *candidate.views.lock() = self.terminal_views();
        {
            let mut locked = candidate.lock();
            locked.input = locked.fresh_lane();
        }
        candidate
    }

    /// Called while a view is committed. The other monitors' pending conversations keep what this one did so far.
    pub(crate) async fn save_progress(self: &Arc<Self>) {
        let registry = &self.registry;
        if registry.saver.is_none() {
            return;
        }
        let progress = self.conversation_progress();
        let _order = registry.pending_order.lock().await;
        for owner in registry.each() {
            if Arc::ptr_eq(&owner, self) {
                continue;
            }
            let moved = {
                let mut locked = owner.lock();
                let mut moved = false;
                for pending in &mut locked.pending_conversations {
                    if pending.is_for(self) && pending.saved.progress.as_ref() != Some(&progress) {
                        pending.saved.progress = Some(progress.clone());
                        moved = true;
                    }
                }
                locked.pending_dirty |= moved;
                moved
            };
            if moved {
                owner.save_pending_in_order().await;
            }
        }
    }

    /// A monitor that has stopped proposes nothing more: the session may have another one by then.
    pub fn still_proposes(self: &Arc<Self>, proposed: &Conversation) -> bool {
        let locked = self.lock();
        !locked.stopped && locked.pending_head() == *proposed
    }

    pub fn pending_conversation(self: &Arc<Self>) -> Option<Conversation> {
        let pending = self.lock().pending_head();
        (!pending.observation.native_id.is_empty()).then_some(pending)
    }

    /// The monitor of the conversation that is next to get a session.
    pub fn candidate(self: &Arc<Self>, conversation: &str) -> Option<Arc<Monitor>> {
        let locked = self.lock();
        let head = locked.pending_conversations.first();
        head.filter(|head| head.native_id() == conversation)?
            .candidate
            .clone()
    }

    fn rebuilt_candidate(self: &Arc<Self>, saved: SavedConversation) -> (Arc<Monitor>, bool) {
        let Some(progress) = saved.progress else {
            return (self.new_candidate(saved.conversation, None), false);
        };
        let candidate = self.new_candidate(saved.conversation, progress.judged_through);
        {
            let mut locked = candidate.lock();
            locked.state = StateView {
                state: progress.state,
                since: progress.since,
                updated: progress.updated,
                ..StateView::default()
            };
            locked.turn = progress.turn;
            locked.last_model_request_at = progress.last_model_request_at;
            locked.evidence.standing_verdict = progress.standing_verdict;
            locked.evidence.last_harness_event = progress.harness_event;
        }
        (candidate, true)
    }

    /// Gives each pending conversation that the store kept a monitor again.
    pub async fn rebuild_candidates(self: &Arc<Self>) {
        let to_recompute = self.rebuild_candidates_locked().await;
        for candidate in to_recompute {
            candidate.recompute().await;
        }
    }

    async fn rebuild_candidates_locked(self: &Arc<Self>) -> Vec<Arc<Monitor>> {
        let registry = &self.registry;
        let _order = registry.pending_order.lock().await;
        let pending = self.lock().pending_conversations.len();
        let mut to_recompute = Vec::new();
        for at in 0..pending {
            let named = {
                let locked = self.lock();
                let pending = &locked.pending_conversations[at];
                if pending.candidate.is_some() {
                    continue;
                }
                pending.saved.conversation.terminal.clone()
            };
            let terminal = self.named_or_own(&named).await;
            let (saved, linked, profile, same) = {
                let locked = self.lock();
                let pending = &locked.pending_conversations[at];
                (
                    pending.saved.clone(),
                    locked.watch.linked,
                    locked.profile.clone(),
                    self.takes_in_place(&locked, pending.native_id()),
                )
            };
            let proposed = saved.conversation.clone();
            let (mut candidate, recomputes) = match same {
                true => (self.clone(), false),
                false => self.rebuilt_candidate(saved),
            };
            let mut known = registry.known.lock();
            if linked
                && let Some(existing) =
                    known.conversation(&profile, &proposed.observation.native_id)
            {
                candidate = existing;
            }
            {
                let mut locked = self.lock();
                let pending = &mut locked.pending_conversations[at];
                pending.candidate = Some(candidate.clone());
                pending.terminal = terminal.clone();
                let moves = !proposed.terminal.is_empty() && !same;
                pending
                    .receipt
                    .get_or_insert_with(|| ConversationReceipt::new(moves, false));
            }
            known.monitors.insert(candidate.id, candidate.clone());
            known.owners.insert(terminal.clone(), self.clone());
            known.inputs.insert(terminal, candidate.clone());
            if recomputes {
                to_recompute.push(candidate);
            }
        }
        to_recompute
    }

    /// Hands the pending conversation over to the monitor of the session it got. The reason says why it got none.
    pub async fn settle_conversation(
        self: &Arc<Self>,
        native_id: &str,
        bound: &Arc<Monitor>,
        reason: &str,
    ) -> bool {
        let further = {
            let locked = self.lock();
            let mut pending = locked.pending_conversations.iter();
            let head = pending.next();
            head.is_some_and(|head| pending.any(|pending| pending.terminal == head.terminal))
        };
        if further && !bound.lock().watch.linked {
            bound.finish_and_settle_usage().await;
        }
        let last = bound.lock().view();
        if !bound.save(&last).await {
            return false;
        }
        let handed_over = match bound.save_pending().await {
            true => self.hand_over(native_id, bound, reason).await,
            false => None,
        };
        let (settled, published) = match handed_over {
            Some(further) => (true, bound.publish(further).await),
            None => (false, false),
        };
        if !published {
            bound.release_save_if_idle(&last).await;
        }
        settled
    }

    /// The view of the session's monitor after it, or None when the conversation keeps waiting.
    async fn hand_over(
        self: &Arc<Self>,
        native_id: &str,
        bound: &Arc<Monitor>,
        reason: &str,
    ) -> Option<View> {
        let registry = &self.registry;
        let order = registry.pending_order.lock().await;
        let own = Arc::ptr_eq(self, bound);
        let (from, terminal, remaining, tail) = {
            let locked = self.lock();
            let pending = &locked.pending_conversations;
            let head = pending.first().filter(|head| head.native_id() == native_id);
            let head = head?;
            let (tail, remaining): (Vec<_>, Vec<_>) = pending[1..]
                .iter()
                .partition(|pending| pending.terminal == head.terminal);
            let saved = |pending: Vec<&PendingConversation>| -> Vec<SavedConversation> {
                pending
                    .iter()
                    .map(|pending| pending.saved.clone())
                    .collect()
            };
            (
                locked.pending_session.clone(),
                head.terminal.clone(),
                saved(remaining),
                saved(tail),
            )
        };
        let (to, mut target) = {
            let locked = bound.lock();
            let target = match own {
                true => remaining.clone(),
                false => saved_conversations(&locked.pending_conversations),
            };
            (locked.session.clone(), target)
        };
        target.extend(tail);
        if let Some(saver) = &registry.saver
            && let Err(err) = saver.move_pending(&from, &to, remaining, target).await
        {
            self.log(format!("monitor pending handoff: {err}"));
            self.lock().retry_save();
            return None;
        }
        let head = {
            let mut known = registry.known.lock();
            let (head, tail) = {
                let mut locked = self.lock();
                let mut pending = std::mem::take(&mut locked.pending_conversations).into_iter();
                let head = pending.next();
                let (tail, remaining) = pending.partition(|pending| pending.terminal == terminal);
                locked.pending_conversations = remaining;
                locked.pending_dirty = false;
                locked.pending_session = locked.session.clone();
                (head, tail)
            };
            let head = head?;
            let tail: Vec<PendingConversation> = tail;
            known.owners.remove(&terminal);
            if tail.is_empty() {
                known.inputs.remove(&terminal);
            } else {
                known.owners.insert(terminal, bound.clone());
            }
            let mut locked = bound.lock();
            locked.pending_conversations.extend(tail);
            locked.pending_dirty = false;
            locked.pending_session = locked.session.clone();
            if head.is_for(bound) {
                locked.conversation = head.native_id().into();
                locked.conversation_input = head.saved.conversation.clone();
            }
            head
        };
        if let Some(receipt) = &head.receipt {
            receipt.settle(reason);
        }
        let further_view = bound.lock().view();
        drop(order);
        if let Some(candidate) = head
            .candidate
            .filter(|candidate| !Arc::ptr_eq(candidate, bound))
        {
            registry.discard_unbound(&candidate).await;
        }
        Some(further_view)
    }

    pub fn set_conversation(self: &Arc<Self>, observation: ConversationObservation) {
        let mut locked = self.lock();
        if locked.pending_conversations.is_empty() {
            locked.conversation_input = Conversation {
                observation,
                ..Conversation::default()
            };
        }
    }

    /// Asks `absent` under the monitor's lock, so it asks no monitor anything.
    pub fn queue_conversation_while(
        self: &Arc<Self>,
        absent: impl FnOnce() -> bool,
        observation: ConversationObservation,
    ) -> bool {
        let mut locked = self.lock();
        let absent = absent();
        if absent {
            locked.queued_conversation = Some(observation);
        }
        absent
    }

    pub fn take_queued_conversation(self: &Arc<Self>) -> Option<ConversationObservation> {
        self.lock().queued_conversation.take()
    }

    pub async fn observe_resume_id(
        self: &Arc<Self>,
        native_id: &str,
    ) -> (Option<Arc<ConversationReceipt>>, bool) {
        let observation = ConversationObservation {
            native_id: native_id.into(),
            ..ConversationObservation::default()
        };
        self.propose_conversation(observation, ConversationProposal::Reported, "", "")
            .await
    }

    pub async fn session_facts(self: &Arc<Self>) -> SessionFacts {
        let terminal = self.primary_terminal().await;
        let locked = self.lock();
        let observation = &locked.conversation_input.observation;
        let conversation = match locked.conversation.is_empty() {
            true => &observation.native_id,
            false => &locked.conversation,
        };
        SessionFacts {
            terminal,
            profile: locked.profile.clone(),
            lifetime: locked.lifetime,
            conversation: conversation.clone(),
            path: observation.transcript_path.clone(),
            run: locked.run_record.id.clone(),
            run_owner: locked.run_record.owner.clone(),
            route: locked.run_record.route.clone(),
            ..SessionFacts::new(&*locked.session, &*locked.agent, Kind::Terminal)
        }
    }

    /// Goes on as the candidate did, whose conversation got no session of its own.
    pub fn adopt_dropped(self: &Arc<Self>, candidate: &Arc<Monitor>) {
        let (state, evidence, turn, last_model_request_at, judged_through, watched_since) = {
            let locked = candidate.lock();
            (
                locked.state.clone(),
                locked.evidence.clone(),
                locked.turn,
                locked.last_model_request_at,
                locked.judged_through,
                locked.watched_since,
            )
        };
        let path = {
            let mut locked = self.lock();
            let conversation = locked.pending_head();
            if locked.pending_conversations.is_empty() {
                return;
            }
            let path = conversation.observation.transcript_path.clone();
            locked.conversation = conversation.observation.native_id.clone();
            locked.conversation_input = conversation;
            locked.state = state;
            locked.evidence = evidence;
            locked.judged_through = judged_through;
            locked.watched_since = watched_since;
            locked.fast_run_pending = None;
            locked.turn = turn;
            locked.last_model_request_at = last_model_request_at;
            locked.observe_phase();
            locked.arm_wake();
            path
        };
        self.start_transcript_watcher(&path);
    }

    pub(crate) async fn save_pending(self: &Arc<Self>) -> bool {
        if self.registry.saver.is_none() {
            return true;
        }
        let _order = self.registry.pending_order.lock().await;
        self.save_pending_in_order().await
    }

    /// The caller holds the order of the pending conversations.
    async fn save_pending_in_order(self: &Arc<Self>) -> bool {
        let Some(saver) = &self.registry.saver else {
            return true;
        };
        let (from, to, pending) = {
            let locked = self.lock();
            if !locked.pending_dirty && locked.pending_session == locked.session {
                return true;
            }
            let pending = saved_conversations(&locked.pending_conversations);
            (
                locked.pending_session.clone(),
                locked.session.clone(),
                pending,
            )
        };
        let moved = saver.move_pending(&from, &to, Vec::new(), pending).await;
        if let Err(err) = moved {
            self.log(format!("monitor save pending: {err}"));
            self.lock().retry_save();
            return false;
        }
        let mut locked = self.lock();
        locked.pending_session = to;
        locked.pending_dirty = false;
        true
    }
}

impl Locked<'_> {
    pub(crate) fn pending_head(&self) -> Conversation {
        let head = self.pending_conversations.first();
        head.map(|head| head.saved.conversation.clone())
            .unwrap_or_default()
    }
}

impl Known {
    fn receipt(&self, terminal: &str, native: &str) -> Option<Arc<ConversationReceipt>> {
        let owner = self.owners.get(terminal)?.lock();
        let mut pending = owner.pending_conversations.iter().rev();
        let pending =
            pending.find(|pending| pending.terminal == terminal && pending.native_id() == native);
        pending?.receipt.clone()
    }

    fn current_in_terminal(&self, host: &dyn Host, terminal: &str) -> Option<Arc<Monitor>> {
        if let Some(current) = self.inputs.get(terminal) {
            return Some(current.clone());
        }
        let shown = host.view_owner(terminal);
        if shown.is_empty() {
            return None;
        }
        let shows = |monitor: &&Arc<Monitor>| {
            let locked = monitor.lock();
            locked.session == shown && !locked.stopped
        };
        self.monitors.values().find(shows).cloned()
    }

    /// One with a session before one without.
    fn conversation(&self, profile: &str, native: &str) -> Option<Arc<Monitor>> {
        let mut unbound = None;
        for monitor in self.monitors.values() {
            let locked = monitor.lock();
            let matches = locked.watch.linked
                && locked.profile == profile
                && locked.conversation == native
                && !locked.stopped;
            if matches && !locked.session.is_empty() {
                return Some(monitor.clone());
            }
            if matches {
                unbound = Some(monitor.clone());
            }
        }
        unbound
    }
}

impl Registry {
    pub fn monitors(&self) -> Vec<Arc<Monitor>> {
        self.each()
    }

    /// The monitor that takes the terminal's input, or else the fallback.
    pub async fn input(
        &self,
        terminal: &str,
        fallback: Option<Arc<Monitor>>,
    ) -> Option<Arc<Monitor>> {
        if fallback.is_none() {
            pausepoint::at(pausepoints::CONVERSATION_INPUT_LOOKUP).await;
        }
        let known = self.known.lock();
        known
            .current_in_terminal(&*self.host, terminal)
            .or(fallback)
    }

    pub fn conversation(&self, profile: &str, native: &str) -> Option<Arc<Monitor>> {
        self.known.lock().conversation(profile, native)
    }

    pub async fn drop_pending_conversations(&self, terminal: &str) {
        let order = self.pending_order.lock().await;
        let owner = {
            let mut known = self.known.lock();
            known.inputs.remove(terminal);
            known.owners.remove(terminal)
        };
        let Some(owner) = owner else {
            return;
        };
        let dropped: Vec<PendingConversation> = {
            let mut locked = owner.lock();
            let pending = std::mem::take(&mut locked.pending_conversations).into_iter();
            let (dropped, remaining) = pending.partition(|pending| pending.terminal == terminal);
            locked.pending_conversations = remaining;
            locked.pending_dirty = true;
            dropped
        };
        for receipt in dropped
            .iter()
            .filter_map(|pending| pending.receipt.as_ref())
        {
            receipt.settle("terminal runtime ended before its conversation was bound");
        }
        owner.save_pending_in_order().await;
        drop(order);
        for candidate in dropped.into_iter().filter_map(|pending| pending.candidate) {
            if !Arc::ptr_eq(&candidate, &owner) {
                self.discard_unbound(&candidate).await;
            }
        }
        owner.refresh().await;
    }

    async fn discard_unbound(&self, candidate: &Arc<Monitor>) {
        {
            let _order = self.pending_order.lock().await;
            if !candidate.session().is_empty() {
                return;
            }
            let referenced = self.each().iter().any(|owner| {
                let locked = owner.lock();
                locked
                    .pending_conversations
                    .iter()
                    .any(|pending| pending.is_for(candidate))
            });
            if referenced {
                return;
            }
            self.known.lock().forget(candidate);
        }
        candidate.stop().await;
    }
}
