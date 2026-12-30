use attn_foundation::launchmodel::LaunchModel;
use attn_rt::golang::quote;

use super::super::entry::SENT_ALONE;
use super::super::go_back::{GoBack, Side};
use super::super::{
    Add, Answer, Applied, ApprovalChoice, Assistant, Batch, Card, Change, Committed,
    CompactTrigger, Compaction, Data, Desired, DroppedCompaction, End, Ending, Failure,
    FailureKind, HANDED_ENTRY, Head, Hold, Input, InputChange, InputState, Kind,
    Mark as JournalMark, Model, NEWEST, NoMessage, NotRunning, Notice, NoticeEvent, Outcome,
    PersonWrote, PickChange, RequestCommand, RequestOutcome, RequestStatus, Result,
    SETTLED_REQUEST_WINDOW, Still, StoredRequest, Wait, applied_in_session, conflict,
    optional_text, replace, sent_alone_end,
};
use super::{
    Held, InputPlace, InputRow, Kept, Mark, Parked, Placed, Said, SessionRef, Stored, lines_of,
};
use crate::harness::{Choice, TurnUse};

impl Kept {
    /// The position of the change that runs.
    pub(super) fn next(&self) -> i64 {
        self.small.head.position + 1
    }

    /// Gives the chat's head after the batch.
    pub(in super::super) async fn commit(&mut self, batch: Batch) -> Result<(Head, bool)> {
        if batch.request.is_some() {
            let (head, _, changed) = self.commit_request(batch).await?;
            return Ok((head, changed));
        }
        let (committed, changed) = self.commit_batch(batch).await?;
        Ok((committed.head, changed))
    }

    /// Gives the chat's head, any queued compactions it dropped, and whether words returned.
    pub(in super::super) async fn commit_batch(
        &mut self,
        batch: Batch,
    ) -> Result<(Committed, bool)> {
        let (changed, dropped_compactions, returned_words) = self.apply(batch).await?;
        if changed {
            self.small.head.position += 1;
        }
        Ok((
            Committed {
                head: self.small.head.clone(),
                dropped_compactions,
                returned_words,
            },
            changed,
        ))
    }

    pub(in super::super) async fn commit_request(
        &mut self,
        mut batch: Batch,
    ) -> Result<(Head, RequestOutcome, bool)> {
        let admit = batch.request.take().filter(|req| !req.id.is_empty());
        if let Some(req) = &admit
            && let Some(existing) = self.find_request(&req.id).await?
        {
            return Ok((
                self.small.head.clone(),
                RequestOutcome::Existing(existing),
                false,
            ));
        }
        let (mut changed, _, _) = self.apply(batch).await?;
        let outcome = if let Some(mut req) = admit {
            let agent_can_end = self.small.head.open_journal().is_some()
                || self.small.head.ending.is_some_and(|ending| ending.again);
            if req.status == RequestStatus::Pending {
                let stays_pending = match req.command {
                    RequestCommand::Stop => self.has_open_run().await? && agent_can_end,
                    RequestCommand::Model => self.small.head.leaving_for.is_some(),
                    RequestCommand::Send => self.is_going_back(),
                    _ => true,
                };
                if !stays_pending {
                    req.status = RequestStatus::Done;
                }
            }
            self.next_request_seq += 1;
            let stored = StoredRequest {
                id: req.id,
                command: req.command.as_str().into(),
                status: req.status,
                failure: req.failure,
                seq: self.next_request_seq,
                submission_id: 0,
            };
            self.requests.set(&stored.id, Some(stored.clone()));
            self.admit_request = Some(stored.clone());
            self.prune_settled_requests();
            changed = true;
            RequestOutcome::Committed(stored)
        } else {
            RequestOutcome::Committed(StoredRequest::default())
        };
        if changed {
            self.small.head.position += 1;
        }
        Ok((self.small.head.clone(), outcome, changed))
    }

    fn prune_settled_requests(&mut self) {
        let mut settled: Vec<(i64, String)> = self
            .requests
            .now
            .values()
            .filter(|req| req.status.is_settled())
            .map(|req| (req.seq, req.id.clone()))
            .collect();
        if settled.len() <= SETTLED_REQUEST_WINDOW {
            return;
        }
        settled.sort_by_key(|(seq, _)| *seq);
        let drop_count = settled.len() - SETTLED_REQUEST_WINDOW;
        for (_, id) in settled.into_iter().take(drop_count) {
            self.requests.set(&id, None);
            if !self.retire_requests.contains(&id) {
                self.retire_requests.push(id);
            }
        }
    }

    fn finish_request(&mut self, id: &str, status: RequestStatus, failure: Option<Failure>) {
        if let Some(mut req) = self.requests.now.get(id).cloned() {
            self.next_request_seq += 1;
            req.seq = self.next_request_seq;
            req.status = status;
            req.failure = failure;
            self.requests.set(id, Some(req.clone()));
            self.settle_requests.push(req);
        }
    }

    pub(super) fn settle_pending(
        &mut self,
        command: RequestCommand,
        status: RequestStatus,
        failure: Option<Failure>,
    ) -> bool {
        let mut pending: Vec<(i64, String)> = self
            .requests
            .now
            .values()
            .filter(|req| req.status == RequestStatus::Pending && req.command == command.as_str())
            .map(|req| (req.seq, req.id.clone()))
            .collect();
        if pending.is_empty() {
            return false;
        }
        pending.sort_by_key(|(seq, _)| *seq);
        for (_, id) in pending {
            self.finish_request(&id, status, failure.clone());
        }
        self.prune_settled_requests();
        true
    }

    pub(super) fn settle_request_id(
        &mut self,
        id: &str,
        status: RequestStatus,
        failure: Option<Failure>,
    ) -> bool {
        if id.is_empty()
            || !self
                .requests
                .now
                .get(id)
                .is_some_and(|req| req.status == RequestStatus::Pending)
        {
            return false;
        }
        self.finish_request(id, status, failure);
        self.prune_settled_requests();
        true
    }

    /// Whether the batch changed anything, any queued compactions it dropped, and whether words returned.
    async fn apply(&mut self, batch: Batch) -> Result<(bool, Vec<DroppedCompaction>, bool)> {
        let mut changed = false;
        let mut dropped_compactions = Vec::new();
        let mut returned_words = false;
        if let Some(entry) = batch.running {
            self.running(entry).await?;
        }
        if let Some(expected_end) = batch.only_when_idle_at
            && !self.is_at_rest(Some(expected_end)).await?
        {
            return Err(conflict("chat is not idle"));
        }
        let head = &mut self.small.head;
        let fails_run = batch.fails_a_run();
        let fails = fails_run && head.leaving_for.is_none();
        let waited = head.waits_after_failure;
        if goes_on_after_failure(&batch) {
            head.waits_after_failure = false;
        }
        if fails {
            head.waits_after_failure = true;
        }
        if head.open_journal().is_none() && batch.entries.iter().any(shows_no_start) {
            head.ending = None;
        }
        if let Some(desired) = batch.desired {
            let expected = batch.desired_expected_gen;
            if expected.is_some_and(|expected| head.desired_gen != expected) {
                return Err(conflict(""));
            }
            if batch.leaving.is_some() && head.picked_before.is_none() {
                head.picked_before = Some(head.desired.clone());
            } else if batch.stays {
                head.picked_before = None;
            }
            if replace(&mut head.desired, desired) {
                head.desired_gen += 1;
                changed = true;
            }
        }
        let mut unswitch_failure = None;
        if let Some(pick) = batch.pick {
            match pick {
                PickChange::OpenModel(notice) => {
                    head.pick_failure = None;
                    head.model_pick.open(notice);
                    changed = true;
                }
                PickChange::OpenMode { notice, before } => {
                    head.pick_failure = None;
                    if !before.is_empty() {
                        head.applied.permission_mode = before;
                    }
                    head.applied.mode_tried.clear();
                    head.mode_pick.open(notice);
                    changed = true;
                }
                PickChange::ConfirmMode(g) => {
                    if head.mode_pick.open && head.mode_pick.generation == g {
                        head.mode_pick.close();
                        changed = true;
                    }
                }
                PickChange::RefuseMode {
                    pick_gen,
                    reason,
                    text,
                    at,
                } => {
                    if head.mode_pick.open && head.mode_pick.generation == pick_gen {
                        if replace(
                            &mut head.desired.permission_mode,
                            head.applied.permission_mode.clone(),
                        ) {
                            head.desired_gen += 1;
                        }
                        let replace_id = head.mode_pick.close();
                        head.pick_failure = Some(Failure::new(FailureKind::ModeFailed, reason));
                        let fallback = format!("mode/failed/{}", head.position);
                        self.replace_or_add(
                            replace_id,
                            Add {
                                id: fallback,
                                data: Data::Notice(Notice {
                                    event: NoticeEvent::INFO,
                                    text,
                                    at,
                                    ..Notice::default()
                                }),
                            },
                        )?;
                        changed = true;
                    }
                }
                PickChange::Unswitch { why, at } => {
                    let failure = Failure::new(FailureKind::SwitchFailed, why.clone());
                    head.pick_failure = Some(failure.clone());
                    unswitch_failure = Some(failure);
                    let replace_id = head.model_pick.close();
                    let restored = Model {
                        harness: head.desired.harness.clone(),
                        id: head.desired.model.id().into(),
                        effort: head.desired.effort.clone(),
                    };
                    let fallback = format!("switch/failed/{}", head.position);
                    self.replace_or_add(
                        replace_id,
                        Add {
                            id: fallback,
                            data: Data::Notice(Notice {
                                event: NoticeEvent::MODEL,
                                text: why,
                                model: Some(restored),
                                at,
                                ..Notice::default()
                            }),
                        },
                    )?;
                    changed = true;
                }
                PickChange::ClearFailure => {
                    changed |= replace(&mut head.pick_failure, None);
                }
            }
        }
        let head = &mut self.small.head;
        let applies = batch.applied.is_some();
        let mut settled = None;
        if let Some(settle) = batch.settle_model
            && head.leaving_for.is_none()
            && (head.desired.harness.is_empty() || head.desired.harness == settle.harness)
        {
            let apply_settle = match &settle.failed {
                Some((pick_gen, _)) => {
                    head.model_pick.open && head.model_pick.generation == *pick_gen
                }
                None => head.desired_gen == settle.expected_gen,
            };
            if apply_settle {
                let next = Desired {
                    harness: settle.harness.clone(),
                    model: settle.model,
                    effort: settle.effort,
                    ..head.desired.clone()
                };
                if replace(&mut head.desired, next) {
                    head.desired_gen += 1;
                    settled = Some((settle.expected_gen, settle.harness));
                    changed = true;
                }
                if let Some((_, why)) = settle.failed {
                    let replace_id = head.model_pick.close();
                    head.pick_failure = Some(Failure::new(FailureKind::SwitchFailed, why));
                    if let Some(add) = settle.notice {
                        self.replace_or_add(replace_id, add)?;
                    }
                    changed = true;
                } else if let Some(notice) = settle.notice {
                    self.add(notice)?;
                    changed = true;
                }
            }
        }
        let run_end = batch.entries.iter().rev().find_map(|change| match change {
            Change::Add(Add {
                data: Data::End(end),
                ..
            }) => Some(end.clone()),
            _ => None,
        });
        let compaction_ended = batch.entries.iter().any(|change| match change {
            Change::Set {
                data: Data::Notice(notice),
                ..
            } => {
                notice.event == NoticeEvent::COMPACTED
                    || notice.event == NoticeEvent::COMPACTION_FAILED
            }
            _ => false,
        });
        let moved_inputs: Vec<String> = batch
            .inputs
            .iter()
            .filter_map(|change| match change {
                InputChange::Move(to) => Some(to.id.clone()),
                _ => None,
            })
            .collect();
        let mut failed_compactions = false;
        changed |= !batch.entries.is_empty();
        for change in batch.entries {
            if fails_run
                && !failed_compactions
                && let Change::Add(Add {
                    data: Data::End(end),
                    ..
                }) = &change
                && end.failure.is_some()
            {
                let dropped = self.fail_queued_compactions(end, &moved_inputs).await?;
                changed |= !dropped.is_empty();
                dropped_compactions.extend(dropped);
                failed_compactions = true;
            }
            self.entry_change(change).await?;
        }
        if let Some(end) = &run_end {
            self.close_open_compacts().await?;
            let (status, failure) = if end.outcome == Outcome::FAILED
                || (end.outcome == Outcome::CUT_SHORT && end.failure.is_some())
            {
                let failure = end
                    .failure
                    .clone()
                    .unwrap_or_else(|| Failure::new(FailureKind::AttnFailed, end.why()));
                (RequestStatus::Failed, Some(failure))
            } else {
                (RequestStatus::Done, None)
            };
            changed |= self.settle_pending(RequestCommand::Stop, status, failure);
        } else if compaction_ended {
            self.close_open_compacts().await?;
            if self.timeline.run_start(&self.live(), NEWEST).is_none() {
                changed |= self.settle_pending(RequestCommand::Stop, RequestStatus::Done, None);
            }
        }
        if batch.drop_idle_compact {
            let stored = self
                .inputs_where(|_, at| at.state == InputState::STORED)
                .await?;
            for mut row in stored {
                if row.input.compact == CompactTrigger::IDLE {
                    row.input.state = InputState::WITHDRAWN;
                    row.ring_settled = true;
                    self.set_input(row);
                    changed = true;
                }
            }
        }
        if let Some(journal) = &batch.journal
            && journal.host != self.small.head.journal.host
        {
            self.close_open_compacts().await?;
        }
        let mut go_back_failed = false;
        for change in batch.inputs {
            changed |= self
                .input_change(change, waited, &mut go_back_failed)
                .await?;
        }
        let held_by_agent = match batch.journal_ended.is_empty() {
            true => batch.holding,
            false => Vec::new(),
        };
        if fails {
            self.small.head.failed_after_input = self.last_input_seq();
        }
        if fails || go_back_failed {
            let gave_back = self.return_waiting_on_failure(&held_by_agent).await?;
            changed |= gave_back;
            returned_words |= gave_back;
        }
        if let Some(journal) = batch.journal {
            if journal.host != self.small.head.journal.host {
                self.small.state.clear();
                self.small.head.journal_ended.clear();
                self.small.head.ending = None;
                self.small.head.still = Still::default();
            }
            changed |= replace(&mut self.small.head.journal, journal);
        }
        if let Some(still) = batch.still {
            changed |= replace(&mut self.small.head.still, still);
        }
        let closed_journal = !batch.journal_ended.is_empty();
        if closed_journal {
            self.small.head.still = Still::default();
            let restarts = batch.ending.is_some_and(|ending| ending.again)
                || self.small.head.ending.is_some_and(|ending| ending.again);
            changed |= replace(&mut self.small.head.journal_ended, batch.journal_ended);
            if self.small.head.open_journal().is_none() && !restarts {
                let (status, failure) = match self.has_open_run().await? {
                    true => (
                        RequestStatus::Failed,
                        Some(Failure::new(
                            FailureKind::AgentExited,
                            "the agent ended before stopping",
                        )),
                    ),
                    false => (RequestStatus::Done, None),
                };
                self.close_open_compacts().await?;
                changed |= self.settle_pending(RequestCommand::Stop, status, failure);
            }
        }
        if let Some(state) = batch.state {
            let state = attn_rt::golang::tolerant_text(&state).into();
            changed |= replace(&mut self.small.state, state);
        }
        changed |= self.calls(batch.out, batch.passed, batch.waits, &batch.answered)?;
        changed |= self.holds(
            batch.hold,
            batch.answers,
            batch.cancel_holds,
            &batch.released,
        )?;
        if batch.forget_agent_session {
            self.forget_marks(&self.small.head.agent_session.clone());
            if let Some(from) = self.small.head.open_from.clone() {
                self.forget_marks(&from.session);
            }
            let head = &mut self.small.head;
            changed |= replace(&mut head.agent_session, String::new());
            changed |= replace(&mut head.open_from, None);
        }
        if !batch.lost_session.is_empty() {
            changed |= self.lose(&batch.lost_session);
        }
        if batch.undone {
            changed |= replace(&mut self.small.head.undoes, String::new());
        }
        if !batch.agent_session.is_empty() {
            let head = &mut self.small.head;
            changed |= replace(&mut head.agent_session, batch.agent_session);
            changed |= replace(&mut head.open_from, None);
        }
        for place in batch.places {
            changed |= self.mark(&place);
        }
        let head = &mut self.small.head;
        if !batch.agent_config.is_empty() {
            changed |= replace(&mut head.agent_config, batch.agent_config);
        }
        let replaced_switch = batch.leaving.is_some()
            && head.leaving_for.is_some()
            && head.leaving_for != batch.leaving;
        if batch.leaving.is_some() {
            changed |= replace(&mut head.leaving_for, batch.leaving);
        }
        let stayed = batch.stays;
        if stayed {
            changed |= replace(&mut head.leaving_for, None);
        }
        if let Some(Ending { again, at }) = batch.ending {
            let again = again || head.ending.is_some_and(|ending| ending.again);
            let at = head.ending.map_or(at, |ending| ending.at);
            changed |= replace(&mut head.ending, Some(Ending { again, at }));
        }
        if batch.caught_up {
            changed |= replace(&mut head.owed, None);
        }
        if let Some(applied) = batch.applied {
            if head.model_pick.open
                && head.leaving_for.is_none()
                && applied.harness == head.desired.harness
                && (head.desired.model.is_unknown() || head.desired.model.id() == applied.model)
                && (head.desired.effort.is_empty() || head.desired.effort == applied.effort)
            {
                head.model_pick.close();
            }
            changed |= replace(&mut head.applied, applied);
        }
        if let Some(background) = batch.background {
            changed |= replace(&mut head.background, background);
        }
        if let Some(stopped_at) = batch.stopped_at {
            changed |= replace(&mut head.stopped_at, stopped_at);
        }
        if let Some((expected, harness)) = settled
            && head.applied.harness == harness
            && (applies || head.applied.desired_gen == expected)
        {
            head.applied.desired_gen = head.desired_gen;
        }
        if replaced_switch {
            changed |= self.settle_pending(RequestCommand::Model, RequestStatus::Done, None);
        }
        if stayed {
            let (status, failure) = match unswitch_failure {
                Some(failure) => (RequestStatus::Failed, Some(failure)),
                None => (RequestStatus::Done, None),
            };
            changed |= self.settle_pending(RequestCommand::Model, status, failure);
        }
        Ok((changed, dropped_compactions, returned_words))
    }

    pub(in super::super) async fn is_at_rest(&self, expected_end: Option<i64>) -> Result<bool> {
        let head = &self.small.head;
        if head.waits_after_failure
            || head.leaving_for.is_some()
            || !head.undoes.is_empty()
            || !self.small.holds.is_empty()
        {
            return Ok(false);
        }
        if self
            .inputs
            .now
            .values()
            .any(|place| place.state == InputState::STORED)
        {
            return Ok(false);
        }
        if self.has_open_run().await? {
            return Ok(false);
        }
        if let Some(expected) = expected_end
            && self.last_end(Side::Live, NEWEST) != expected
        {
            return Ok(false);
        }
        Ok(true)
    }

    async fn close_open_compacts(&mut self) -> Result<()> {
        if !self.inputs.now.values().any(|place| place.compact_open) {
            return Ok(());
        }
        let open = self.inputs_where(|_, at| at.compact_open).await?;
        for mut row in open {
            row.compact_open = false;
            self.set_input(row);
        }
        Ok(())
    }

    async fn has_open_run(&self) -> Result<bool> {
        if self.inputs.now.values().any(|place| place.compact_open) {
            return Ok(true);
        }
        let live = self.live();
        if self.timeline.run_start(&live, NEWEST).is_some() {
            return Ok(true);
        }
        for (&seq, placed) in self.timeline.rows.iter().rev() {
            if !live.shows(seq, placed) {
                continue;
            }
            match placed.kind {
                Kind::End => return Ok(false),
                Kind::Notice => {
                    if matches!(self.data_of(placed).await?, Data::Notice(notice) if notice.compacting())
                    {
                        return Ok(true);
                    }
                }
                _ => {}
            }
        }
        Ok(false)
    }

    async fn running(&self, entry: i64) -> Result<()> {
        match self.timeline.run_start(&self.live(), NEWEST) {
            Some((open, _)) if open == entry => return Ok(()),
            Some(_) => return Err(NotRunning.into()),
            None => {}
        }
        let Some(placed) = self.timeline.rows.get(&entry) else {
            return Err(NotRunning.into());
        };
        match self.data_of(placed).await? {
            Data::Notice(notice) if notice.compacting() => Ok(()),
            _ => Err(NotRunning.into()),
        }
    }

    fn add(&mut self, add: Add) -> Result<()> {
        if self.timeline.at(&add.id).is_some() {
            return Err(conflict(format!("entry {} exists", quote(&add.id))));
        }
        let seq = self.timeline.last_seq() + 1;
        let live = self.live();
        if add.data.kind() == Kind::User && self.timeline.run_start(&live, NEWEST).is_none() {
            self.timeline.begin_place(seq, self.live_place());
        }
        let placed = Placed {
            id: add.id.as_str().into(),
            kind: add.data.kind(),
            changed: self.next(),
            conversation: self.small.tree.live,
            stored: Stored::Nowhere,
            shown_from: None,
            lines: lines_of(&add.data),
            said: Said::of(&add.data),
        };
        self.timeline.put(seq, placed);
        self.new_data.insert(add.id, add.data);
        Ok(())
    }

    fn set(&mut self, id: String, data: Data) {
        if let Some((seq, placed)) = self.timeline.at(&id) {
            let changed = self.next();
            let placed = Placed {
                changed,
                lines: lines_of(&data),
                said: Said::of(&data),
                ..placed.clone()
            };
            if placed.went_back() {
                self.timeline.leave_place(seq);
            }
            self.timeline.put(seq, placed);
            self.new_data.insert(id, data);
        }
    }

    /// Takes the words of an input that no agent read out of the chat, for the person to have them back.
    async fn give_words_back(&mut self, row: &mut InputRow) -> Result<()> {
        if !row.input.comes_back || !row.input.compact.is_empty() {
            return Ok(());
        }
        row.owes_words = true;
        let id = [HANDED_ENTRY, &row.input.id].concat();
        if self.timeline.at(&id).is_none() {
            return Ok(());
        }
        let mut data = self.load_data(&id).await?;
        if let Data::User(said) = &mut data {
            said.text.clear();
            said.shown.clear();
            said.pictures.clear();
        }
        self.set(id, data);
        Ok(())
    }

    fn replace_or_add(&mut self, replace: String, add: Add) -> Result<()> {
        if !replace.is_empty() && self.timeline.at(&replace).is_some() {
            self.set(replace, add.data);
            return Ok(());
        }
        self.add(add)
    }

    async fn entry_change(&mut self, change: Change) -> Result<()> {
        match change {
            Change::Send { key, said } => self.send(&key, said),
            Change::Place { id, card } => {
                let run = self.timeline.run_start(&self.live(), NEWEST);
                let run = run.map(|(_, placed)| placed.id.to_string());
                let run = run.unwrap_or_default();
                self.add(Add {
                    id,
                    data: Data::Card(Card { run, ..card }),
                })
            }
            Change::Add(mut add) => {
                if let Data::End(end) = &mut add.data
                    && end.outcome == Outcome::ANSWERED
                    && self.speech_before(Side::Live, NEWEST).await?.silent()
                {
                    end.outcome = Outcome::NO_REPLY;
                }
                self.add(add)
            }
            Change::Append { id, text } => {
                let mut data = self.load_data(&id).await?;
                if !data.append(&text) {
                    let (id, kind) = (quote(&id), data.kind());
                    return Err(conflict(format!(
                        "entry {id} is a {kind}, which has no text to append to"
                    )));
                }
                self.set(id, data);
                Ok(())
            }
            Change::Set { id, data } => {
                let (held, next) = (self.load_data(&id).await?.kind(), data.kind());
                if held != next {
                    let id = quote(&id);
                    return Err(conflict(format!("entry {id} is a {held}, not a {next}")));
                }
                self.set(id, data);
                Ok(())
            }
            Change::React(emoji) => self.react(emoji).await,
            Change::Note(notice) => self.note(notice).await,
        }
    }

    fn send(&mut self, key: &str, said: Assistant) -> Result<()> {
        if self.timeline.run_start(&self.live(), NEWEST).is_some() {
            return self.add(Add {
                id: format!("say/{key}"),
                data: Data::Assistant(said),
            });
        }
        let end = End {
            outcome: Outcome::ANSWERED,
            harness: self.small.head.applied.harness.clone(),
            at: said.at,
            ..End::default()
        };
        self.add(Add {
            id: format!("{SENT_ALONE}{key}"),
            data: Data::Assistant(said),
        })?;
        self.add(Add {
            id: sent_alone_end(key),
            data: Data::End(end),
        })
    }

    async fn react(&mut self, emoji: String) -> Result<()> {
        let run = self.timeline.run(&self.live(), NEWEST);
        let mut newest_first = run.iter().rev();
        let newest = newest_first.find(|(_, placed)| placed.kind == Kind::User);
        let id = newest.map(|(_, placed)| placed.id.to_string());
        let id = id.ok_or(NoMessage)?;
        let mut data = self.load_data(&id).await?;
        if let Data::User(said) = &mut data {
            said.reaction = emoji;
        }
        self.set(id, data);
        Ok(())
    }

    async fn note(&mut self, notice: Notice) -> Result<()> {
        let Some((_, run)) = self.timeline.run_start(&self.live(), NEWEST) else {
            return Err(NotRunning.into());
        };
        let id = format!("{}/{}", notice.event, run.id);
        if notice.event == NoticeEvent::HIDDEN {
            let speech = self.speech_before(Side::Live, NEWEST).await?;
            if speech.wrote {
                return Err(PersonWrote.into());
            }
            if !speech.by_attn() {
                return Err(NotRunning.into());
            }
        }
        let data = Data::Notice(notice);
        match self.timeline.at(&id) {
            Some((_, placed)) if placed.kind != Kind::Notice => {
                let (id, held) = (quote(&id), placed.kind);
                Err(conflict(format!("entry {id} is a {held}, not a notice")))
            }
            Some(_) => {
                self.set(id, data);
                Ok(())
            }
            None => self.add(Add { id, data }),
        }
    }

    fn last_input_seq(&self) -> i64 {
        self.inputs
            .now
            .values()
            .map(|input| input.seq)
            .max()
            .unwrap_or_default()
    }

    async fn fail_queued_compactions(
        &mut self,
        end: &End,
        already_moved: &[String],
    ) -> Result<Vec<DroppedCompaction>> {
        let waiting = self
            .inputs_where(|id, at| {
                at.state == InputState::STORED
                    && !at.goes_back
                    && !already_moved.iter().any(|moved| moved == id)
            })
            .await?;
        let mut dropped = Vec::new();
        for mut row in waiting {
            if row.input.compact.is_empty() {
                continue;
            }
            let notice_id = format!("n/unsent/c/{}", row.input.id);
            if self.timeline.at(&notice_id).is_none() {
                let failed = Notice {
                    event: NoticeEvent::COMPACTION_FAILED,
                    compaction: Some(Compaction {
                        trigger: row.input.compact.clone(),
                        ..Compaction::default()
                    }),
                    at: end.at,
                    ..Notice::default()
                };
                self.add(Add {
                    id: notice_id,
                    data: Data::Notice(failed),
                })?;
            }
            dropped.push(DroppedCompaction {
                id: row.input.id.clone(),
                why: end.why(),
            });
            row.input.state = InputState::UNSENT;
            row.ring_settled = row.input.ring.is_none();
            row.compact_open = false;
            self.set_input(row);
        }
        Ok(dropped)
    }

    async fn return_waiting_on_failure(&mut self, holding: &[String]) -> Result<bool> {
        let waiting = self
            .inputs_where(|id, at| {
                at.state == InputState::STORED
                    && !at.goes_back
                    && !holding.iter().any(|held| held == id)
            })
            .await?;
        let mut changed = false;
        for mut row in waiting {
            if !row.input.comes_back {
                continue;
            }
            row.input.state = InputState::UNSENT;
            row.ring_settled = row.input.ring.is_none();
            row.compact_open = false;
            self.give_words_back(&mut row).await?;
            self.set_input(row);
            changed = true;
        }
        Ok(changed)
    }

    fn next_input_seq(&self) -> i64 {
        self.last_input_seq() + 1
    }

    fn take(&mut self, mut input: Input) -> Result<bool> {
        if self.inputs.now.contains_key(&input.id) {
            return Ok(false);
        }
        if let Some(to) = &input.go_back {
            self.may_go_back(to)?;
        }
        input.state = InputState::STORED;
        self.set_input(InputRow {
            seq: self.next_input_seq(),
            ring_settled: input.ring.is_none(),
            input,
            ..InputRow::default()
        });
        Ok(true)
    }

    async fn input_change(
        &mut self,
        change: InputChange,
        waited: bool,
        go_back_failed: &mut bool,
    ) -> Result<bool> {
        match change {
            InputChange::Take(input) => self.take(*input),
            InputChange::TakeFirst(inputs) => {
                let waiting = |_: &str, at: &InputPlace| waited && at.state == InputState::STORED;
                let waiting = self.inputs_where(waiting).await?;
                let mut took = false;
                for input in inputs {
                    took |= self.take(input)?;
                }
                let stays_waiting = self.small.head.waits_after_failure;
                for mut row in waiting {
                    if !stays_waiting {
                        row.seq = self.next_input_seq();
                    }
                    if row.input.turn == TurnUse::Interrupt {
                        row.input.turn = TurnUse::Queue;
                    }
                    self.set_input(row);
                }
                Ok(took)
            }
            InputChange::Move(to) => {
                let known = [InputState::SENT, InputState::WITHDRAWN, InputState::UNSENT];
                if !known.contains(&to.to) {
                    let to = quote(to.to.as_str());
                    return Err(format!(
                        "chatlog: an input moves to sent, withdrawn or unsent, not {to}"
                    )
                    .into());
                }
                let place = self.inputs.now.get(&to.id);
                if place.is_none_or(|place| place.state != InputState::STORED) {
                    let id = quote(&to.id);
                    return Err(conflict(format!("input {id} is not stored")));
                }
                let mut row = self.input(&to.id).await?;
                if to.to == InputState::SENT {
                    row.prompt = to.prompt;
                    row.input.bot_instructions = to.bot_told.instructions;
                    row.bot_routines = to.bot_told.routine_changes;
                    row.bot_skills = to.bot_told.skills;
                    row.bot_memory = to.bot_told.memory;
                    row.ring_settled = true;
                    row.compact_open = !row.input.compact.is_empty();
                } else {
                    row.ring_settled = row.input.ring.is_none();
                    row.compact_open = false;
                }
                if to.to == InputState::UNSENT
                    || (to.to == InputState::WITHDRAWN && row.input.go_back.is_none())
                {
                    self.give_words_back(&mut row).await?;
                }
                if to.to != InputState::SENT
                    && let Some(asked) = &row.input.go_back
                    && let Some(Data::Notice(notice)) =
                        self.new_data.get(&format!("stay/{}", row.input.id))
                {
                    let failure = Failure::new(FailureKind::AttnFailed, notice.text.clone());
                    self.settle_request_id(&asked.request_id, RequestStatus::Failed, Some(failure));
                    *go_back_failed = true;
                }
                row.input.state = to.to;
                self.set_input(row);
                Ok(true)
            }
            InputChange::MarkUnsent(id) => {
                let carried = self.inputs_where(|input, at| {
                    (input == id || at.prompt == id) && at.state == InputState::SENT
                });
                let carried = carried.await?;
                let marked = !carried.is_empty();
                for mut row in carried {
                    row.input.state = InputState::UNSENT;
                    row.ring_settled = row.input.ring.is_none();
                    row.compact_open = false;
                    self.give_words_back(&mut row).await?;
                    self.set_input(row);
                }
                Ok(marked)
            }
            InputChange::SettleRing(id) => {
                let place = self.inputs.now.get(&id);
                if !place.is_some_and(|place| place.owes_ring) {
                    return Ok(false);
                }
                let mut row = self.input(&id).await?;
                row.ring_settled = true;
                self.set_input(row);
                Ok(true)
            }
            InputChange::WordsBack(id) => {
                let place = self.inputs.now.get(&id);
                if !place.is_some_and(|place| place.owes_words) {
                    return Ok(false);
                }
                let mut row = self.input(&id).await?;
                row.owes_words = false;
                self.set_input(row);
                Ok(true)
            }
            InputChange::Keep { id, kept } => {
                let keep = |to: &mut GoBack| (to.begun, to.kept) = (true, kept);
                self.note_go_back(&id, keep).await
            }
            InputChange::KeepRestored { id, kept } => {
                let mut row = self.input(&id).await?;
                if let Some(to) = &mut row.input.go_back {
                    to.restored = true;
                    self.keep_restored(to.to, kept)?;
                }
                self.set_input(row);
                Ok(true)
            }
            InputChange::Ready { id, ready } => {
                self.note_go_back(&id, |to| to.ready = Some(ready)).await
            }
            InputChange::CouldNot { id, failed } => {
                self.note_go_back(&id, |to| to.failed = Some(failed)).await
            }
        }
    }

    async fn note_go_back(&mut self, id: &str, note: impl FnOnce(&mut GoBack)) -> Result<bool> {
        let place = self.inputs.now.get(id);
        if !place.is_some_and(|at| at.goes_back && at.state == InputState::STORED) {
            return Ok(false);
        }
        let mut row = self.input(id).await?;
        if let Some(to) = &mut row.input.go_back {
            note(to);
        }
        self.set_input(row);
        Ok(true)
    }

    /// The lines attn owes the agent, and the calls it waits for the agent to answer.
    fn calls(
        &mut self,
        out: Vec<String>,
        passed: i64,
        waits: Vec<Wait>,
        answered: &[i64],
    ) -> Result<bool> {
        let small = &mut self.small;
        let mut changed = !(out.is_empty() && waits.is_empty() && answered.is_empty());
        for line in out {
            small.head.out_seq += 1;
            small.outbox.insert(small.head.out_seq, line);
        }
        if passed > 0 {
            let owed = small.outbox.len();
            small.outbox.retain(|seq, _| *seq > passed);
            changed |= small.outbox.len() < owed;
        }
        for wait in waits {
            let rpc = wait.rpc;
            if small.waits.insert(rpc, wait).is_some() {
                return Err(conflict(format!("call {rpc} is already waited on")));
            }
        }
        for rpc in answered {
            if small.waits.remove(rpc).is_none() {
                return Err(conflict(format!("call {rpc} is not waited on")));
            }
        }
        Ok(changed)
    }

    /// The agent's calls that wait for the person's approval.
    fn holds(
        &mut self,
        hold: Vec<Hold>,
        answers: Vec<Answer>,
        cancel: bool,
        released: &[String],
    ) -> Result<bool> {
        let holds = &mut self.small.holds;
        let mut changed = !(hold.is_empty() && answers.is_empty() && released.is_empty());
        for hold in hold {
            if holds.iter().any(|held| held.call == hold.call) {
                return Err(conflict(format!("call {} is already held", hold.call)));
            }
            holds.push(Held {
                call: hold.call,
                request: hold.request.text().into(),
                ..Held::default()
            });
        }
        for answer in answers {
            let mut open = holds.iter_mut().filter(|held| held.choice.is_empty());
            let Some(held) = open.find(|held| held.call == answer.call) else {
                return Err(conflict(format!("call {} waits on no answer", answer.call)));
            };
            held.rule = optional_text(answer.rule.as_ref())?;
            (held.choice, held.words) = (answer.choice, answer.words);
        }
        if cancel {
            for held in holds.iter_mut().filter(|held| held.choice.is_empty()) {
                held.choice = ApprovalChoice::CANCELLED;
                changed = true;
            }
        }
        for call in released {
            let Some(at) = holds.iter().position(|held| held.call == *call) else {
                return Err(conflict(format!("call {call} is not held")));
            };
            holds.remove(at);
        }
        Ok(changed)
    }

    /// The harness no longer has the session, so no mark in it can be opened.
    pub(super) fn forget_marks(&mut self, session: &str) {
        let marks = self.marks.now.iter();
        let gone = marks.filter(|(_, mark)| mark.place.session == session);
        let gone: Vec<_> = gone.map(|(id, _)| id.clone()).collect();
        for id in gone {
            self.marks.set(&id, None);
        }
    }

    fn mark(&mut self, place: &super::super::Place) -> bool {
        let head = &self.small.head;
        if head.agent_session.is_empty() {
            return false;
        }
        let live = self.live();
        let row = match place.entry.is_empty() {
            true => self.timeline.before(&live, NEWEST).next(),
            false => self.timeline.at(&place.entry),
        };
        let Some((_, row)) = row.filter(|(seq, row)| live.shows(*seq, row)) else {
            return false;
        };
        let mut applied = applied_in_session(head);
        applied.instructed &= !place.before_instructions;
        let mark = Mark {
            harness: head.harness.clone(),
            place: SessionRef {
                session: head.agent_session.clone(),
                at: place.at.clone(),
            },
            applied,
        };
        self.marks.set(&row.id, Some(mark));
        true
    }

    pub(in super::super) fn hold(&mut self, harness: &str) -> (Option<JournalMark>, bool) {
        let head = &self.small.head;
        if head.harness == harness {
            return (Some(JournalMark::default()), false);
        }
        if head.taken_from(harness) {
            return (None, false);
        }
        let mut left = JournalMark::default();
        let was = (head.agent_session.clone(), head.agent_config.clone());
        let applied = head.applied.clone();
        if !head.harness.is_empty() {
            left = head.journal.clone();
            self.park_harness();
        }
        let (session, config, owed, applied) = match self.small.parked.is_empty() {
            true => (was.0, was.1, None, applied),
            false => {
                let parked = self.small.parked.remove(harness).unwrap_or_default();
                let Parked {
                    session,
                    config,
                    seen,
                    applied,
                } = parked;
                (session, config, Some(seen), applied)
            }
        };
        let head = &mut self.small.head;
        let before = head.picked_before.take();
        let picked = &head.desired.harness;
        if !picked.is_empty() && picked != harness {
            let before = before.filter(|before| before.harness == harness);
            let before = before.map(|before| (before.model, before.effort));
            let ran = (applied.harness == harness).then(|| {
                let model = LaunchModel::recorded(&applied.model);
                (model, applied.effort.clone())
            });
            if let Some((model, effort)) = before.or(ran) {
                head.desired.harness = harness.into();
                (head.desired.model, head.desired.effort) = (model, effort);
                head.desired_gen += 1;
            }
        }
        let was_leaving = head.leaving_for.is_some();
        head.harness = harness.into();
        head.agent_session = session;
        head.agent_config = config;
        head.leaving_for = None;
        head.owed = owed;
        head.applied = applied;
        head.position += 1;
        if was_leaving {
            head.model_pick.notice.clear();
            head.model_pick.open =
                !head.desired.model.is_unknown() || !head.desired.effort.is_empty();
            head.mode_pick.close();
            self.settle_pending(RequestCommand::Model, RequestStatus::Done, None);
        }
        (Some(left), true)
    }

    pub(in super::super) fn park(
        &mut self,
        harness: &str,
    ) -> ((JournalMark, Option<Choice>), bool) {
        let stays = ((JournalMark::default(), None), false);
        let head = &self.small.head;
        let leaving = head.leaving_for.clone();
        let Some(pick) = leaving.filter(|pick| pick.harness != harness) else {
            return stays;
        };
        if head.harness.is_empty() {
            let parked = &self.small.parked;
            let parked_by_another = !parked.is_empty() && !parked.contains_key(harness);
            let to = (!parked_by_another).then_some(pick);
            return ((JournalMark::default(), to), false);
        }
        if head.harness != harness {
            return stays;
        }
        let left = head.journal.clone();
        self.park_harness();
        self.small.head.position += 1;
        ((left, Some(pick)), true)
    }

    /// Sets the harness that holds the chat aside, with what it needs to come back to it. A session that it has not opened yet
    /// is kept only whole, not when it opens from a place in it.
    fn park_harness(&mut self) {
        let last = self.timeline.last_seq();
        let small = &mut self.small;
        let head = &mut small.head;
        let session = match &head.open_from {
            Some(from) if from.at.is_empty() => from.session.clone(),
            _ => head.agent_session.clone(),
        };
        let seen = match session.is_empty() && head.open_from.is_some() {
            true => 0,
            false => head.owed.unwrap_or(last),
        };
        let parked = Parked {
            session,
            config: std::mem::take(&mut head.agent_config),
            seen,
            applied: applied_in_session(head),
        };
        small
            .parked
            .insert(std::mem::take(&mut head.harness), parked);
        small.outbox.clear();
        small.waits.clear();
        small.state.clear();
        head.agent_session.clear();
        head.open_from = None;
        head.journal = JournalMark::default();
        head.journal_ended.clear();
        head.owed = None;
        head.applied = Applied::default();
        head.background.clear();
    }
}

fn shows_no_start(change: &Change) -> bool {
    matches!(change, Change::Add(Add { data: Data::End(end), .. }) if end.not_started)
}

fn goes_on_after_failure(batch: &Batch) -> bool {
    let continues = |change: &Change| match change {
        Change::Add(Add {
            data: Data::Notice(notice),
            ..
        })
        | Change::Set {
            data: Data::Notice(notice),
            ..
        } => {
            notice.event == NoticeEvent::CONTINUED
                || notice.event == NoticeEvent::COMPACTED && notice.compacts_on_request()
        }
        _ => false,
    };
    let takes_words = |change: &InputChange| match change {
        InputChange::Take(input) => input.compact.is_empty(),
        InputChange::TakeFirst(inputs) => inputs.iter().any(|input| input.compact.is_empty()),
        _ => false,
    };
    batch.inputs.iter().any(takes_words) || batch.entries.iter().any(continues)
}
