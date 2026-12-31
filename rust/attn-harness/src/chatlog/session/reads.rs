use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use attn_rt::golang::quote;
use attnx_kernel::ROOT_CONVERSATION;

use super::super::go_back::Side;
use super::super::{
    CompactTrigger, Data, Entry, HANDED_ENTRY, Head, Hold, Input, InputState, Kind, Line,
    NoticeEvent, Outcome, RUN_KINDS, Read, Result, Speech, StepState, StoredRequest, TreeAt,
    from_text,
};
use super::{EntryMeta, Kept, Placed, Stored, index, tree};
use crate::RawJson;
use crate::harness::BotTold;

/// Read-only in-memory metadata view of one chat on a branch, for planning batched reads in one kernel turn.
pub(crate) struct PageView<'a> {
    kept: &'a Kept,
    side: Side,
    line: tree::Line,
}

impl<'a> PageView<'a> {
    pub(crate) fn head(&self) -> &'a Head {
        &self.kept.small.head
    }

    pub(crate) fn applied_agent_runs(&self) -> bool {
        self.kept.small.head.applied_agent_runs()
    }

    pub(crate) fn is_branch(&self) -> bool {
        self.side != Side::Live
    }

    pub(crate) fn tree_at(&self) -> TreeAt {
        self.kept.tree_at()
    }

    pub(crate) fn all_ends(&self) -> impl Iterator<Item = (i64, &'a EntryMeta)> + 'a {
        self.kept
            .timeline
            .rows
            .iter()
            .filter(|(_, placed)| placed.kind == Kind::End)
            .map(|(seq, placed)| (*seq, &*placed.meta))
    }

    pub(crate) fn before(
        &self,
        before: i64,
    ) -> impl Iterator<Item = (i64, &'a str, Kind, &'a EntryMeta)> + '_ {
        let before = if before <= 0 {
            super::super::NEWEST
        } else {
            before
        };
        self.kept
            .timeline
            .before(&self.line, before)
            .map(|(seq, placed)| (seq, &*placed.id, placed.kind, &*placed.meta))
    }

    pub(crate) fn after(
        &self,
        after: i64,
    ) -> impl Iterator<Item = (i64, &'a str, Kind, &'a EntryMeta)> + '_ {
        self.kept
            .timeline
            .after(&self.line, after)
            .map(|(seq, placed)| (seq, &*placed.id, placed.kind, &*placed.meta))
    }

    pub(crate) fn run(&self, before: i64) -> Vec<(i64, &'a str, Kind, &'a EntryMeta)> {
        self.kept
            .timeline
            .run(&self.line, before)
            .into_iter()
            .map(|(seq, placed)| (seq, &*placed.id, placed.kind, &*placed.meta))
            .collect()
    }

    pub(crate) fn run_start(&self, before: i64) -> Option<(i64, &'a str, Kind, &'a EntryMeta)> {
        self.kept
            .timeline
            .run_start(&self.line, before)
            .map(|(seq, placed)| (seq, &*placed.id, placed.kind, &*placed.meta))
    }

    pub(crate) fn speech_before(&self, before: i64) -> Speech {
        self.kept.speech_before_on(&self.line, before)
    }
}

impl Kept {
    async fn entry_of(&self, seq: i64, placed: &Placed) -> Result<Entry> {
        Ok(Entry {
            seq,
            id: placed.id.to_string(),
            changed: placed.changed,
            data: Arc::new(self.data_of(placed).await?),
            versions: self.timeline.versions(seq),
        })
    }

    pub(super) async fn entries_of<'a>(
        &'a self,
        rows: impl IntoIterator<Item = (i64, &'a Placed)>,
    ) -> Result<Vec<Entry>> {
        let list: Vec<(i64, &Placed)> = rows.into_iter().collect();
        if list.is_empty() {
            return Ok(Vec::new());
        }
        if self.in_a_commit || list.len() == 1 {
            let mut entries = Vec::with_capacity(list.len());
            for (seq, placed) in list {
                entries.push(self.entry_of(seq, placed).await?);
            }
            return Ok(entries);
        }
        let mut entry_ids = Vec::new();
        for &(_, placed) in &list {
            if self.new_data.contains_key(&*placed.id) {
                continue;
            }
            if let Stored::Entry(id) = placed.stored {
                entry_ids.push(id);
            }
        }
        let fetched_entries = index::batch_entries(&self.db, &entry_ids)?;
        let mut entries = Vec::with_capacity(list.len());
        for (seq, placed) in list {
            let data = if let Some(data) = self.new_data.get(&*placed.id) {
                data.clone()
            } else {
                match placed.stored {
                    Stored::Entry(id) => fetched_entries
                        .get(&id)
                        .ok_or_else(|| {
                            format!("chatlog: entry {} is not stored", quote(&placed.id))
                        })?
                        .data()?,
                    Stored::Document => self
                        .stored_row(&placed.id, Stored::Document)
                        .await?
                        .data()?,
                    Stored::Nowhere => {
                        return Err(
                            format!("chatlog: entry {} is not stored", quote(&placed.id)).into(),
                        );
                    }
                }
            };
            entries.push(Entry {
                seq,
                id: placed.id.to_string(),
                changed: placed.changed,
                data: Arc::new(data),
                versions: self.timeline.versions(seq),
            });
        }
        Ok(entries)
    }

    async fn read<'a>(&'a self, rows: impl Iterator<Item = (i64, &'a Placed)>) -> Result<Read> {
        let entries = self.entries_of(rows).await?;
        let head = &self.small.head;
        Ok(Read {
            position: head.position,
            entries,
            desired: head.desired.clone(),
            applied: head.applied.clone(),
            applied_agent_runs: head.applied_agent_runs(),
            agent_config: head.agent_config.clone(),
            background: head.background.clone(),
            turned_at: head.turned_at,
            tree: self.tree_at(),
            pick_failure: head.pick_failure.clone(),
        })
    }

    async fn first_of<'a>(&'a self, row: Option<(i64, &'a Placed)>) -> Result<Option<Entry>> {
        match row {
            Some((seq, placed)) => Ok(Some(self.entry_of(seq, placed).await?)),
            None => Ok(None),
        }
    }

    pub(in super::super) fn head(&self) -> super::Head {
        self.small.head.clone()
    }

    pub(in super::super) async fn find_request(&self, id: &str) -> Result<Option<StoredRequest>> {
        if let Some(req) = self.requests.now.get(id) {
            return Ok(Some(req.clone()));
        }
        let id = id.to_string();
        let record = self
            .session
            .read(move |records| records.submission_by_request(ROOT_CONVERSATION, &id))
            .await?;
        Ok(record.as_ref().and_then(StoredRequest::from_submission))
    }

    /// Whether a run is open that the agent with that journal goes on with.
    pub(in super::super) fn run_goes_on(&self, journal: &str) -> bool {
        let mut newest = self.timeline.rows.values().rev().map(|row| row.kind);
        let newest = newest.find(|kind| *kind == Kind::End || RUN_KINDS.contains(kind));
        self.small.head.open_journal() == Some(journal)
            && newest.is_some_and(|kind| kind != Kind::End)
    }

    pub(in super::super) async fn state(&mut self) -> Result<Vec<u8>> {
        Ok(self.load_state().await?.clone().into_bytes())
    }

    pub(in super::super) fn count(
        &self,
        side: Side,
        after: i64,
        before: i64,
        kinds: &[Kind],
    ) -> i64 {
        let line = self.line(side);
        let rows = self.timeline.after(&line, after);
        let rows = rows.take_while(|(seq, _)| *seq < before);
        let says = |row: &Placed| kinds.contains(&row.kind) && !row.went_back();
        rows.filter(|(_, row)| says(row)).count() as i64
    }

    pub(in super::super) async fn first(
        &self,
        side: Side,
        after: i64,
        kind: Kind,
    ) -> Result<Option<Entry>> {
        let line = self.line(side);
        let mut rows = self.timeline.after(&line, after);
        let says = |row: &Placed| row.kind == kind && !row.went_back();
        self.first_of(rows.find(|(_, row)| says(row))).await
    }

    pub(in super::super) async fn changed(&self, side: Side, after: i64) -> Result<Read> {
        let line = self.line(side);
        let changes = self.timeline.changes.range((after.saturating_add(1), 0)..);
        let mut changed: Vec<_> = changes
            .map(|(_, seq)| (*seq, &self.timeline.rows[seq]))
            .filter(|(seq, row)| line.shows(*seq, row))
            .collect();
        changed.sort_by_key(|(seq, _)| *seq);
        self.read(changed.into_iter()).await
    }

    pub(in super::super) async fn page(&self, side: Side, before: i64, limit: i64) -> Result<Read> {
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        let line = self.line(side);
        let mut page: Vec<_> = self.timeline.before(&line, before).take(limit).collect();
        page.reverse();
        self.read(page.into_iter()).await
    }

    pub(in super::super) async fn from(&self, side: Side, from: i64, limit: i64) -> Result<Read> {
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        let line = self.line(side);
        let rows = self.timeline.after(&line, from.saturating_sub(1));
        self.read(rows.take(limit)).await
    }

    pub(in super::super) async fn entry(&self, id: &str) -> Result<Option<Entry>> {
        self.first_of(self.timeline.at(id)).await
    }

    pub(in super::super) async fn every_end(&self) -> Result<Read> {
        let rows = self.timeline.rows.iter().map(|(seq, row)| (*seq, row));
        self.read(rows.filter(|(_, row)| row.kind == Kind::End))
            .await
    }

    pub(in super::super) async fn entries_with_prefix(
        &self,
        side: Side,
        prefix: &str,
    ) -> Result<Read> {
        let line = self.line(side);
        let from = self.timeline.places.range(Rc::<str>::from(prefix)..);
        let named = from.take_while(|(id, _)| id.starts_with(prefix));
        let named = named.map(|(_, seq)| (*seq, &self.timeline.rows[seq]));
        let mut named: Vec<_> = named.filter(|(seq, row)| line.shows(*seq, row)).collect();
        named.sort_by_key(|(seq, _)| *seq);
        self.read(named.into_iter()).await
    }

    /// Plans against in-memory metadata and fetches only the selected sequence numbers in one batched SQLite read.
    pub(in super::super) async fn load_selected<T>(
        &self,
        side: Side,
        with_stored: bool,
        plan: impl FnOnce(&PageView<'_>) -> (T, Vec<i64>),
    ) -> Result<(T, HashMap<i64, Entry>, Vec<Input>)> {
        let view = PageView {
            kept: self,
            side,
            line: self.line(side),
        };
        let (planned, seqs) = plan(&view);
        let mut seen = HashSet::with_capacity(seqs.len());
        let selected: Vec<(i64, &Placed)> = seqs
            .into_iter()
            .filter(|seq| seen.insert(*seq))
            .filter_map(|seq| self.timeline.rows.get(&seq).map(|placed| (seq, placed)))
            .collect();
        let fetched = self.entries_of(selected).await?;
        let entries: HashMap<i64, Entry> = fetched
            .into_iter()
            .map(|entry| (entry.seq, entry))
            .collect();
        let stored = if with_stored {
            self.stored().await?
        } else {
            Vec::new()
        };
        Ok((planned, entries, stored))
    }

    fn speech_before_on(&self, line: &tree::Line, before: i64) -> Speech {
        if let Some((_, opener)) = self.timeline.run_start(line, before)
            && opener.kind != Kind::Attn
        {
            return Speech::begun(opener.kind == Kind::User);
        }
        let heard = [Kind::Notice, Kind::Attn, Kind::User, Kind::Assistant];
        let mut speech = Speech::default();
        for (_, row) in self.timeline.run(line, before) {
            if heard.contains(&row.kind) {
                speech.hear_meta(&row.meta);
            }
        }
        speech
    }

    /// What the run open at that place had said by then. It holds nothing said when a person's message or the agent started
    /// the run.
    pub(in super::super) async fn speech_before(&self, side: Side, before: i64) -> Result<Speech> {
        let line = self.line(side);
        Ok(self.speech_before_on(&line, before))
    }

    /// The entries of the kinds between two places.
    pub(in super::super) async fn between(
        &self,
        side: Side,
        after: i64,
        before: i64,
        kinds: &[Kind],
    ) -> Result<Read> {
        let line = self.line(side);
        let rows = self.timeline.after(&line, after);
        let rows = rows.take_while(|(seq, _)| *seq < before);
        self.read(rows.filter(|(_, row)| kinds.contains(&row.kind)))
            .await
    }

    pub(in super::super) async fn entry_before(
        &self,
        side: Side,
        before: i64,
        prefix: &str,
    ) -> Result<Option<Entry>> {
        let line = self.line(side);
        let mut rows = self.timeline.before(&line, before);
        self.first_of(rows.find(|(_, row)| row.id.starts_with(prefix)))
            .await
    }

    pub(in super::super) fn last_end(&self, side: Side, before: i64) -> i64 {
        let line = self.line(side);
        self.timeline.last_end(&line, before)
    }

    pub(in super::super) async fn shown_end_after(&self, side: Side, seq: i64) -> Result<bool> {
        let line = self.line(side);
        for (_, row) in self.timeline.after(&line, seq) {
            if row.kind == Kind::End
                && let Data::End(end) = self.data_of(row).await?
                && end.outcome != Outcome::NO_REPLY
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(in super::super) async fn run_before(
        &self,
        side: Side,
        before: i64,
    ) -> Result<Option<Entry>> {
        let line = self.line(side);
        self.first_of(self.timeline.run_start(&line, before)).await
    }

    async fn inputs_of(
        &self,
        holds: impl Fn(&str, &super::InputPlace) -> bool,
    ) -> Result<Vec<Input>> {
        let rows = self.inputs_where(holds).await?.into_iter();
        Ok(rows.map(|row| row.input).collect())
    }

    pub(in super::super) async fn stored(&self) -> Result<Vec<Input>> {
        self.inputs_of(|_, at| at.state == InputState::STORED && !at.goes_back)
            .await
    }

    pub(in super::super) async fn inputs_with_prefix(&self, prefix: &str) -> Result<Vec<Input>> {
        self.inputs_of(|id, _| id.starts_with(prefix)).await
    }

    pub(in super::super) async fn unsettled_rings(&self) -> Result<Vec<Input>> {
        let ended = [InputState::WITHDRAWN, InputState::UNSENT];
        self.inputs_of(|_, at| at.owes_ring && ended.contains(&at.state))
            .await
    }

    pub(in super::super) async fn owed_words(&self) -> Result<Vec<Input>> {
        self.inputs_of(|_, at| at.owes_words).await
    }

    pub(in super::super) fn carried_by(&self, id: &str) -> Vec<String> {
        let inputs = self.inputs.now.iter();
        let carried = inputs.filter(|(input, at)| *input == id || at.prompt == id);
        let mut carried: Vec<_> = carried.map(|(input, at)| (at.seq, input)).collect();
        carried.sort();
        carried.into_iter().map(|(_, id)| id.clone()).collect()
    }

    pub(in super::super) async fn bot_told(&self, until: Option<i64>) -> Result<BotTold> {
        let sent = self.inputs.now.iter();
        let sent = sent.filter(|(_, at)| at.state == InputState::SENT);
        let live = self.live();
        let handed = sent.filter_map(|(id, at)| {
            let (seq, row) = self.timeline.at(&[HANDED_ENTRY, id].concat())?;
            live.shows(seq, row).then_some((seq, at.bot_told))
        });
        let mut handed: Vec<_> = handed.collect();
        handed.sort_by_key(|(seq, _)| *seq);
        let last = |of: fn(&BotTold) -> Option<i64>| {
            let mut read = handed.iter().rev();
            let read = read.find_map(|(seq, told)| {
                let in_time = until.is_none_or(|until| *seq <= until);
                of(told).filter(|_| in_time)
            });
            read.or_else(|| handed.iter().find_map(|(_, told)| of(told)))
        };
        let read_until = handed
            .iter()
            .rev()
            .find(|(seq, told)| told.memory.is_some() && until.is_none_or(|until| *seq <= until));
        let memory = match read_until {
            Some((seq, told)) if !self.forgot_since(*seq, until).await? => told.memory,
            _ => None,
        };
        Ok(BotTold {
            instructions: last(|told| told.instructions),
            routine_changes: last(|told| told.routine_changes),
            skills: last(|told| told.skills),
            memory,
        })
    }

    /// Whether the agent's conversation was compacted or began anew after that place.
    async fn forgot_since(&self, seq: i64, until: Option<i64>) -> Result<bool> {
        let live = self.live();
        let in_time = |seq: i64| until.is_none_or(|until| seq <= until);
        let later = self.timeline.after(&live, seq);
        for (_, row) in later.filter(|(seq, row)| row.kind == Kind::Notice && in_time(*seq)) {
            if let Data::Notice(notice) = self.data_of(row).await?
                && [NoticeEvent::COMPACTED, NoticeEvent::RESET].contains(&notice.event)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(in super::super) fn outbox(&self) -> Vec<Line> {
        let lines = self.small.outbox.iter();
        let line = |(seq, text): (&i64, &String)| Line {
            seq: *seq,
            text: text.clone(),
        };
        lines.map(line).collect()
    }

    pub(in super::super) fn waiting(&self) -> Vec<super::Wait> {
        self.small.waits.values().cloned().collect()
    }

    pub(in super::super) fn held(&self) -> Result<Vec<Hold>> {
        let hold = |held: &super::Held| {
            Ok(Hold {
                call: held.call.clone(),
                request: RawJson::new(held.request.clone()),
                answer: super::super::Answer {
                    call: held.call.clone(),
                    choice: held.choice.clone(),
                    words: held.words.clone(),
                    rule: from_text(&held.rule, "a held call's rule")?,
                },
            })
        };
        self.small.holds.iter().map(hold).collect()
    }

    /// The stored inputs that an agent gets now.
    pub(in super::super) async fn due(&self) -> Result<Vec<Input>> {
        let head = &self.small.head;
        let after = head.failed_after_input;
        if !head.waits_after_failure {
            return self
                .inputs_of(|_, at| {
                    at.state == InputState::STORED
                        && !at.goes_back
                        && !(at.comes_back && after > 0 && at.seq <= after)
                })
                .await;
        }
        let rows = self
            .inputs_where(|_, at| at.state == InputState::STORED && !at.goes_back && at.seq > after)
            .await?;
        Ok(rows
            .into_iter()
            .map(|row| row.input)
            .filter(|input| input.compact == CompactTrigger::REQUEST)
            .collect())
    }

    pub(in super::super) async fn read_step(&self) -> Result<StepState> {
        Ok(StepState {
            head: self.head(),
            stored: self.due().await?,
            waiting: self.waiting(),
            held: self.held()?,
            going_back: self.is_going_back(),
        })
    }
}
