use std::collections::{BTreeMap, HashMap, HashSet};

use attn_protocol::{
    ChatAssistantRow, ChatAttnRow, ChatAuthor, ChatCallAct, ChatCallApproval, ChatCallRow,
    ChatEndRow, ChatNoticeRow, ChatRateLimit, ChatReasoningRow, ChatRestored, ChatTurnRow,
    ChatUserRow, ChatWithdrawnInput, ChatWorkRow,
};
use serde::Serialize;
use serde_json::value::{RawValue, to_raw_value};

use super::present::{one_line, optional, present_command, present_diff, present_output, truthy};
use super::{Row, nonzero};
use crate::RawJson;
use crate::chatlog::{
    self, Approval, ApprovalChoice, ApprovalState, Author, Call, CallAct, CallStatus, Card,
    CompactTrigger, Compaction, Data, End, Entry, EntryMeta, Failure, FailureKind, Kind, Notice,
    NoticeEvent, Outcome, Speech, Texts, ToolKind,
};
use crate::names::Named;

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Gives only the rows that this row stands for.
    pub work: String,
    pub over: bool,
    pub live: bool,
    pub(super) run: RunStart,
    /// In a bot's own chat a person sees what they wrote and what the bot shows them, and none of its work.
    pub(super) bots_own: bool,
    /// What a person does not see of the run that the entries end inside.
    pub(super) hides: Hiding,
    /// What the texts of that run are told of beyond the entries.
    pub(super) tail: Texts,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Hiding {
    #[default]
    Nothing,
    Words,
    All,
}

impl Hiding {
    pub(super) fn of(speech: &Speech) -> Hiding {
        match speech {
            speech if speech.waits() => Hiding::All,
            speech if speech.holds_words() => Hiding::Words,
            _ => Hiding::Nothing,
        }
    }

    fn shown(self, run: &[Entry]) -> Vec<Entry> {
        let spoken = |entry: &&Entry| entry.data.kind() != Kind::Assistant;
        match self {
            Hiding::All => chatlog::shown(run),
            Hiding::Words => run.iter().filter(spoken).cloned().collect(),
            Hiding::Nothing => run.to_vec(),
        }
    }
}

/// The entry that began the open run, 0 when none is open, with when that was and what the run has said.
#[derive(Clone, Debug, Default)]
pub(super) struct RunStart {
    pub entry: i64,
    pub at: i64,
    pub speech: Speech,
    pub texts: Texts,
}

impl RunStart {
    pub fn learn(&mut self, entry: &Entry) {
        if entry.data.kind() == Kind::End {
            *self = RunStart::default();
            return;
        }
        if self.entry == 0 && entry.data.in_run() {
            self.entry = entry.seq;
            self.at = started_at(&entry.data);
        }
        self.speech.hear(&entry.data);
        self.texts.hear(entry);
    }

    fn lasted(&self, end: i64) -> Option<i64> {
        match self.at != 0 && end >= self.at {
            true => nonzero(end - self.at),
            false => None,
        }
    }
}

fn started_at(data: &Data) -> i64 {
    match data {
        Data::User(data) => data.at,
        Data::Attn(data) => data.at,
        Data::Assistant(data) => data.at,
        Data::Reasoning(data) => data.at,
        Data::Call(data) => data.started,
        Data::Notice(_) | Data::End(_) | Data::Card(_) => 0,
    }
}

/// Leaves out the entries of the runs that show nothing.
fn shown(entries: &[Entry], hides: Hiding) -> Vec<Entry> {
    let ended = |entry: &Entry| entry.data.kind() == Kind::End;
    let open = entries.iter().rposition(ended).map_or(0, |end| end + 1);
    let (mut kept, _) = chatlog::without_silent_runs(&entries[..open]);
    kept.extend(hides.shown(&entries[open..]));
    kept
}

enum Drawn {
    Call(Box<ChatCallRow>),
    Row(Box<RawValue>),
}

/// None for a row that no JSON can say.
fn drawn(row: &impl Serialize) -> Option<Drawn> {
    to_raw_value(row).ok().map(Drawn::Row)
}

#[derive(Default)]
struct Placed {
    row: Option<Drawn>,
    id: String,
    seq: i64,
    end: bool,
    message: bool,
    /// It is part of how the agent works, and nothing in it waits for the person.
    work: bool,
    folds: bool,
    /// It is a text that is no message.
    text: bool,
    /// What the call used, and on what.
    call: Option<(ToolKind, String)>,
    began: i64,
    ended_at: i64,
}

pub fn rows(entries: &[Entry], options: &Options) -> Vec<Row> {
    let (mut items, held) = place(&shown(entries, options.hides), options);
    if options.bots_own {
        items.retain(|placed| !placed.work);
    }
    let (mut rows, mut made) = fold(items, options.over || !options.work.is_empty());
    made.extend(held);
    if !options.work.is_empty() {
        rows = made.remove(&options.work).unwrap_or_default();
    }
    let row = |placed: Placed| {
        let json = match placed.row? {
            Drawn::Call(row) => to_raw_value(&row).ok()?,
            Drawn::Row(json) => json,
        };
        Some(Row {
            id: placed.id,
            json,
        })
    };
    rows.into_iter().filter_map(row).collect()
}

/// Makes each entry's row. A call that another call made, as a subagent's do, is held under that call when that call is
/// among the entries. Otherwise it is a row of its own while it waits on the person's answer, and no row at all once it
/// does not.
fn place(entries: &[Entry], options: &Options) -> (Vec<Placed>, HashMap<String, Vec<Placed>>) {
    let last_end = entries
        .iter()
        .rposition(|entry| entry.data.kind() == Kind::End);
    let newest = entries
        .iter()
        .rposition(|entry| entry.data.kind() != Kind::Card);
    let mut cards = Vec::new();
    let mut parents = HashMap::new();
    let mut held: HashMap<String, Vec<Placed>> = HashMap::new();
    let mut items: Vec<Placed> = Vec::with_capacity(entries.len());
    let mut next = options.run.clone();
    let shows = messages(entries, options);
    for (i, entry) in entries.iter().enumerate() {
        let mut ended = RunStart::default();
        match entry.data.kind() {
            Kind::End => ended = std::mem::take(&mut next),
            _ => next.learn(entry),
        }
        if entry.data.is_taken_back() {
            continue;
        }
        let run_over = options.over || last_end.is_some_and(|end| i < end);
        let streaming = truthy(options.live && Some(i) == newest && !run_over);
        let (id, seq) = (entry.id.clone(), entry.seq);
        let mut placed = Placed {
            id: id.clone(),
            seq,
            ..Placed::default()
        };
        match &*entry.data {
            Data::User(said) => {
                placed.row = drawn(&user_row(entry, said));
                placed.message = true;
                placed.began = said.at;
            }
            Data::Attn(said) => {
                placed.row = drawn(&attn_row(entry, said));
                (placed.message, placed.work) = (true, true);
                placed.began = said.at;
            }
            Data::Assistant(said) => {
                placed.message = shows[i];
                (placed.text, placed.folds, placed.work) = (!shows[i], !shows[i], !shows[i]);
                placed.began = said.at;
                if placed.text && !chatlog::has_words(&said.text) {
                    continue;
                }
                placed.row = drawn(&assistant_row(entry, said, streaming));
            }
            Data::Reasoning(thought) => {
                placed.row = drawn(&reasoning_row(entry, thought, streaming));
                (placed.folds, placed.work) = (true, true);
                placed.began = thought.at;
            }
            Data::Call(call) => {
                let row = call_row(entry, call, run_over);
                placed.folds = row.status != attn_protocol::ChatCallStatus::Running;
                placed.row = Some(Drawn::Call(Box::new(row)));
                placed.call = Some((call.tool.clone(), call.subject.clone()));
                placed.work = !call.waits();
                (placed.began, placed.ended_at) = (call.started, call.ended);
                if let Some(&parent) = parents.get(&call.parent) {
                    let parent: &mut Placed = &mut items[parent];
                    parent.folds = false;
                    parent.work &= !call.waits();
                    if let Some(Drawn::Call(row)) = &mut parent.row {
                        hold_call(row, call, seq);
                    }
                    placed.folds = false;
                    held.entry(call.parent.clone()).or_default().push(placed);
                    continue;
                }
                if !call.parent.is_empty() && !call.waits() {
                    continue;
                }
                parents.insert(id, items.len());
            }
            Data::Notice(notice) => {
                if notice.quiet() {
                    continue;
                }
                placed.row = drawn(&notice_row(entry, notice));
                placed.work = notice.is_work()
                    || tells_of_the_harness(&entry.id, &notice.event, notice.author.is_none());
                placed.began = notice.at;
            }
            Data::Card(card) => {
                placed.row = drawn(&CardRow::new(entry, card));
                placed.began = card.at;
                if !card.run.is_empty() {
                    cards.push(placed);
                    continue;
                }
            }
            Data::End(end) => {
                items.push(Placed {
                    id: id.clone(),
                    seq,
                    end: true,
                    began: end.at,
                    ..Placed::default()
                });
                if end.outcome != Outcome::ANSWERED {
                    placed.row = drawn(&end_row(entry, end, &ended));
                    items.push(placed);
                } else if ended.entry != 0 {
                    placed.row = drawn(&ChatTurnRow {
                        id,
                        entry: seq,
                        at: nonzero(end.at),
                        ms: ended.lasted(end.at),
                        ..ChatTurnRow::default()
                    });
                    items.push(placed);
                }
                items.append(&mut cards);
                continue;
            }
        }
        items.push(placed);
    }
    items.append(&mut cards);
    (items, held)
}

/// Tells for each entry whether it is a text that shows as a message, by its whole run.
fn messages(entries: &[Entry], options: &Options) -> Vec<bool> {
    let mut shows = Vec::with_capacity(entries.len());
    let mut texts = options.run.texts.clone();
    texts.bots_own = options.bots_own;
    let run_to = |shows: &mut Vec<bool>, end: usize, texts: &Texts| {
        let run = &entries[shows.len()..end];
        shows.extend(run.iter().map(|entry| texts.message(entry)));
    };
    for (i, entry) in entries.iter().enumerate() {
        texts.hear(entry);
        if entry.data.kind() == Kind::End {
            run_to(&mut shows, i + 1, &texts);
            texts = Texts::of(options.bots_own);
        }
    }
    texts.join(&options.tail);
    run_to(&mut shows, entries.len(), &texts);
    shows
}

fn user_row(entry: &Entry, said: &chatlog::User) -> ChatUserRow {
    let start = said.branch.as_ref();
    let restored = start.and_then(|start| {
        let files = start.files.as_ref()?;
        Some(ChatRestored {
            changes: files.changed,
            after: start.after,
        })
    });
    let text = match said.shown.is_empty() {
        true => &said.text,
        false => &said.shown,
    };
    ChatUserRow {
        id: entry.id.clone(),
        entry: entry.seq,
        author: author(Some(&said.author)),
        text: text.clone(),
        pictures: some_of(&said.pictures),
        ask: optional(&said.ask),
        at: nonzero(said.at),
        versions: some_of(&entry.versions),
        restored,
        note: start.and_then(|start| optional(&start.note)),
        reaction: optional(&said.reaction),
        ..ChatUserRow::default()
    }
}

fn attn_row(entry: &Entry, said: &chatlog::Attn) -> ChatAttnRow {
    ChatAttnRow {
        id: entry.id.clone(),
        entry: entry.seq,
        from: said.from.clone(),
        text: said.text.clone(),
        at: nonzero(said.at),
        ..ChatAttnRow::default()
    }
}

fn assistant_row(
    entry: &Entry,
    said: &chatlog::Assistant,
    streaming: Option<bool>,
) -> ChatAssistantRow {
    ChatAssistantRow {
        id: entry.id.clone(),
        entry: nonzero(entry.seq),
        text: said.text.clone(),
        streaming,
        at: nonzero(said.at),
        ..ChatAssistantRow::default()
    }
}

fn reasoning_row(
    entry: &Entry,
    thought: &chatlog::Reasoning,
    streaming: Option<bool>,
) -> ChatReasoningRow {
    ChatReasoningRow {
        id: entry.id.clone(),
        entry: nonzero(entry.seq),
        text: thought.text.clone(),
        streaming,
        at: nonzero(thought.at),
        ..ChatReasoningRow::default()
    }
}

fn some_of<T: Clone>(list: &[T]) -> Option<Vec<T>> {
    (!list.is_empty()).then(|| list.to_vec())
}

fn hold_call(parent: &mut ChatCallRow, call: &Call, seq: i64) {
    let calls = parent.calls.get_or_insert_default();
    *calls.entry(call.tool.to_string()).or_default() += 1;
    parent.to = nonzero(seq);
    if call.waits() {
        *parent.waiting.get_or_insert_default() += 1;
    }
}

/// What the person can do with a call, and nothing where no act is offered.
pub(super) fn offered(can: &[CallAct]) -> Option<Vec<ChatCallAct>> {
    let acts = can.iter().map(|act| ChatCallAct::from_wire(act.as_str()));
    Some(acts.collect()).filter(|acts: &Vec<_>| !acts.is_empty())
}

pub(super) fn call_row(entry: &Entry, call: &Call, run_over: bool) -> ChatCallRow {
    let status = match call.status == CallStatus::RUNNING && run_over {
        true => &CallStatus::INTERRUPTED,
        false => &call.status,
    };
    let subject = one_line(&call.subject);
    let summary = Some(one_line(&call.title)).filter(|summary| *summary != subject);
    let lasted = match call.ended != 0 && call.ended >= call.started {
        true => nonzero(call.ended - call.started),
        false => None,
    };
    let can = match *status == CallStatus::INTERRUPTED {
        true => &[][..],
        false => &call.can,
    };
    ChatCallRow {
        can: offered(can),
        id: entry.id.clone(),
        entry: entry.seq,
        kind: attn_protocol::ChatToolKind::from_wire(call.tool.as_str()),
        name: call.name.clone(),
        server: optional(&call.server),
        command: present_command(&call.tool, &call.subject, &subject),
        subject: optional(&subject),
        summary: summary.as_deref().and_then(optional),
        status: attn_protocol::ChatCallStatus::from_wire(status.as_str()),
        diff: call.diff.as_ref().map(present_diff),
        output: present_output(&call.tool, &call.output, status),
        ms: lasted,
        approval: call
            .approval
            .as_ref()
            .map(|approval| present_approval(approval, &call.subject)),
        ..ChatCallRow::default()
    }
}

fn present_approval(approval: &Approval, subject: &str) -> ChatCallApproval {
    let picks = [
        ApprovalChoice::NOW,
        ApprovalChoice::SESSION,
        ApprovalChoice::ALWAYS,
        ApprovalChoice::REFUSE,
    ];
    let mut shown = ChatCallApproval {
        state: attn_protocol::ChatCallApprovalState::from_wire(approval.state.as_str()),
        rule: approval.rule.clone(),
        words: optional(&approval.words),
        reason: optional(&approval.reason),
        choice: picks
            .contains(&approval.choice)
            .then(|| attn_protocol::ChatApprovalChoice::from_wire(approval.choice.as_str())),
        ..ChatCallApproval::default()
    };
    if approval.state == ApprovalState::WAITING {
        shown.command = optional(subject);
        if !approval.choices.is_empty() {
            shown.commands = lists(&approval.commands);
            shown.choices = lists(&approval.choices);
            shown.pick = Some(approval.pick);
        }
    }
    shown
}

fn lists<T: Clone>(of: &[Option<Vec<T>>]) -> Option<Vec<Vec<T>>> {
    let list = |list: &Option<Vec<T>>| list.clone().unwrap_or_default();
    (!of.is_empty()).then(|| of.iter().map(list).collect())
}

/// Whether a notice tells of the model, or of a person's switch of the permission mode. A bot's own chat leaves both
/// to the bot page, and shows a mode that the agent refused.
fn tells_of_the_harness(id: &str, event: &NoticeEvent, no_author: bool) -> bool {
    *event == NoticeEvent::MODEL || id.starts_with("mode/") && !no_author
}

/// Whether a notice tells of what was refused or went wrong.
fn tells_of_a_failure(id: &str, notice: &Notice) -> bool {
    let of_failures = ["unfenced/", "stay/", "problem/"];
    of_failures.iter().any(|kind| id.starts_with(kind))
        || id.starts_with("mode/") && notice.author.is_none()
}

fn notice_row(entry: &Entry, notice: &Notice) -> ChatNoticeRow {
    let mut text = match &notice.compaction {
        Some(compaction) => compaction_line(&notice.event, compaction),
        None => notice.text.clone(),
    };
    if text.is_empty() {
        let words = match notice.event.as_str() {
            "interrupted" => "interrupted",
            "continued" => "continued",
            "model" => "switched the model",
            "compacted" => "compacted the context",
            _ => "",
        };
        let named = notice.author.as_ref().filter(|by| !by.name.is_empty());
        text = named.map_or(words.into(), |by| format!("{} {words}", by.name));
    }
    let reason = (notice.event == NoticeEvent::COMPACTION_FAILED)
        .then(|| {
            notice
                .compaction
                .as_ref()
                .and_then(|compaction| optional(&compaction.message))
        })
        .flatten();
    ChatNoticeRow {
        id: entry.id.clone(),
        entry: entry.seq,
        event: attn_protocol::ChatNoticeEvent::from_wire(notice.event.as_str()),
        author: author(notice.author.as_ref()),
        text,
        at: nonzero(notice.at),
        requestId: optional(&notice.request_id),
        withdrawn: withdrawn(notice),
        reason,
        failed: tells_of_a_failure(&entry.id, notice).then_some(true),
        ..ChatNoticeRow::default()
    }
}

fn withdrawn(notice: &Notice) -> Option<Vec<ChatWithdrawnInput>> {
    let inputs = notice.withdrawn.iter().map(|input| ChatWithdrawnInput {
        input: optional(&input.input),
        author: ChatAuthor {
            id: input.author.id.clone(),
            name: input.author.name.clone(),
        },
        text: input.text.clone(),
        pictures: some_of(&input.pictures),
    });
    Some(inputs.collect()).filter(|inputs: &Vec<_>| !inputs.is_empty())
}

pub fn compaction_line(event: &NoticeEvent, compaction: &Compaction) -> String {
    let causes = [
        (CompactTrigger::IDLE, "while idle"),
        (CompactTrigger::FULL, "when full"),
        (CompactTrigger::REQUEST, "on request"),
        (CompactTrigger::RETURN, "before your message"),
    ];
    let mut causes = causes.iter();
    let cause = causes.find(|(trigger, _)| *trigger == compaction.trigger);
    let cause = cause.map_or("", |(_, cause)| cause);
    if *event == NoticeEvent::COMPACTING {
        return format!("Compacting {cause}…");
    }
    if *event == NoticeEvent::COMPACTION_FAILED {
        return match compaction.message.is_empty() {
            true => "Compaction failed".into(),
            false => format!("Compaction failed: {}", compaction.message),
        };
    }
    let (before, after) = (compaction.before, compaction.after);
    let freed = match (before > 0, after > 0) {
        (true, true) => format!(" · {} → {} tokens", token_count(before), token_count(after)),
        (true, false) => format!(" · from {} tokens", token_count(before)),
        _ => String::new(),
    };
    format!("Compacted {cause}{freed}")
}

fn token_count(n: i64) -> String {
    let (divisor, unit) = match n {
        1_000_000_000.. => (1e9, "b"),
        1_000_000.. => (1e6, "m"),
        1_000.. => (1e3, "k"),
        _ => return n.to_string(),
    };
    let scaled = n as f64 / divisor;
    let digits = usize::from(scaled < 100.0 && scaled.fract() != 0.0);
    let scaled = format!("{scaled:.digits$}");
    format!("{}{unit}", scaled.strip_suffix(".0").unwrap_or(&scaled))
}

/// ChatCardRow with its subject as the module wrote it.
#[derive(Serialize)]
struct CardRow<'a> {
    _tag: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<i64>,
    entry: i64,
    id: &'a str,
    module: &'a str,
    screen: &'a str,
    #[serde(skip_serializing_if = "RawJson::is_empty")]
    subject: &'a RawJson,
    text: &'a str,
}

impl<'a> CardRow<'a> {
    fn new(entry: &'a Entry, card: &'a Card) -> CardRow<'a> {
        CardRow {
            _tag: "card",
            at: nonzero(card.at),
            entry: entry.seq,
            id: &entry.id,
            module: &card.module,
            screen: &card.screen,
            subject: &card.subject,
            text: &card.text,
        }
    }
}

fn end_row(entry: &Entry, end: &End, run: &RunStart) -> ChatEndRow {
    let failure = end.failure.as_ref();
    let limit = failure.filter(|failure| failure.kind == FailureKind::RateLimited);
    ChatEndRow {
        id: entry.id.clone(),
        entry: entry.seq,
        outcome: attn_protocol::ChatRunOutcome::from_wire(end.outcome.as_str()),
        failure: failure.map(Failure::wire),
        message: failure.map(|failure| failure.said().into()),
        reason: failure.map(|failure| failure.kind.as_str().into()),
        notStarted: truthy(end.not_started),
        harness: optional(&end.harness),
        rateLimit: limit.map(|failure| ChatRateLimit {
            name: optional(&failure.limit),
            resetsAt: nonzero(failure.resets_at),
        }),
        at: nonzero(end.at),
        ms: run.lasted(end.at),
        ..ChatEndRow::default()
    }
}

pub(super) fn author(author: Option<&Author>) -> Option<ChatAuthor> {
    let named = author.filter(|author| **author != Author::default())?;
    Some(ChatAuthor {
        id: named.id.clone(),
        name: named.name.clone(),
    })
}

/// Puts one row in the place of each stretch of settled steps that has two calls or more, or a text, and gives beside the
/// rows what each such row stands for.
fn fold(items: Vec<Placed>, over: bool) -> (Vec<Placed>, HashMap<String, Vec<Placed>>) {
    let settles = |placed: &Placed| placed.end || placed.message || placed.text;
    let settled = match over {
        true => items.len(),
        false => items
            .iter()
            .rposition(settles)
            .map_or(0, |last| last + usize::from(items[last].text)),
    };
    let (mut rows, mut made) = (Vec::new(), HashMap::new());
    let mut stretch = Vec::new();
    for (i, placed) in items.into_iter().enumerate() {
        if i < settled && placed.folds {
            stretch.push(placed);
            continue;
        }
        close(&mut stretch, placed.began, &mut rows, &mut made);
        if placed.row.is_some() {
            rows.push(placed);
        }
    }
    close(&mut stretch, 0, &mut rows, &mut made);
    (rows, made)
}

fn close(
    stretch: &mut Vec<Placed>,
    next: i64,
    rows: &mut Vec<Placed>,
    made: &mut HashMap<String, Vec<Placed>>,
) {
    let text = stretch.iter().any(|placed| placed.text);
    let calls = stretch.iter().filter(|placed| placed.call.is_some());
    if calls.count() < 2 && !text {
        rows.append(stretch);
        return;
    }
    let work = work_row(stretch, text.then_some(next));
    rows.push(Placed {
        row: drawn(&work),
        id: work.id.clone(),
        seq: work.from,
        ..Placed::default()
    });
    made.insert(work.id, std::mem::take(stretch));
}

/// Lasts from its first call to its last. One that holds a text lasts from its first step until next, when the item after
/// it began.
fn work_row(stretch: &[Placed], next: Option<i64>) -> ChatWorkRow {
    let mut calls: BTreeMap<String, i64> = BTreeMap::new();
    let mut files = HashSet::new();
    let (mut began, mut ended) = (0, 0);
    for placed in stretch {
        if let Some((tool, subject)) = &placed.call {
            *calls.entry(tool.to_string()).or_default() += 1;
            if *tool == ToolKind::EDIT && !subject.is_empty() {
                files.insert(subject);
            }
        } else if next.is_none() {
            continue;
        }
        if began == 0 {
            began = placed.began;
        }
        ended = ended.max(placed.began).max(placed.ended_at);
    }
    ended = ended.max(next.unwrap_or(0));
    let seq = |placed: Option<&Placed>| placed.map_or(0, |placed| placed.seq);
    let from = seq(stretch.first());
    ChatWorkRow {
        id: format!("w{from}"),
        from,
        to: seq(stretch.last()),
        calls,
        files: files.len() as i64,
        ms: match began != 0 && ended >= began {
            true => nonzero(ended - began),
            false => None,
        },
        ..ChatWorkRow::default()
    }
}

/// Metadata-only entry view for planning window selection and fold-aware pagination without reading SQLite payloads.
#[derive(Clone, Copy)]
pub(super) struct MetaEntry<'a> {
    pub seq: i64,
    pub id: &'a str,
    pub kind: Kind,
    pub meta: &'a EntryMeta,
    pub strip_card_run: bool,
}

#[derive(Clone, Default)]
pub(super) struct TextsMeta {
    pub bots_own: bool,
    pub outcome: Outcome,
    pub card: bool,
    pub reacted: bool,
    pub newest_seq: i64,
    pub sent_seq: i64,
}

impl TextsMeta {
    pub(super) fn of(bots_own: bool) -> TextsMeta {
        TextsMeta {
            bots_own,
            ..TextsMeta::default()
        }
    }

    pub(super) fn hear(&mut self, seq: i64, meta: &EntryMeta, strip_card_run: bool) {
        match meta {
            EntryMeta::End { outcome, .. } => self.outcome.clone_from(outcome),
            EntryMeta::User(user) => self.reacted |= user.reacted,
            EntryMeta::Card {
                by_agent, has_run, ..
            } => self.card |= *by_agent && (*has_run && !strip_card_run),
            EntryMeta::Assistant {
                has_words: true,
                sent,
                ..
            } => {
                if seq > self.newest_seq {
                    self.newest_seq = seq;
                }
                if *sent && seq > self.sent_seq {
                    self.sent_seq = seq;
                }
            }
            _ => {}
        }
    }

    pub(super) fn join(&mut self, part: &TextsMeta) {
        self.bots_own |= part.bots_own;
        if !part.outcome.is_empty() {
            self.outcome.clone_from(&part.outcome);
        }
        self.card |= part.card;
        self.reacted |= part.reacted;
        self.newest_seq = self.newest_seq.max(part.newest_seq);
        self.sent_seq = self.sent_seq.max(part.sent_seq);
    }

    fn newest(&self) -> Option<i64> {
        let answered_without_words = self.card || self.reacted;
        let sent_nothing =
            self.outcome == Outcome::ANSWERED && self.sent_seq == 0 && !answered_without_words;
        if self.outcome == Outcome::NO_REPLY {
            None
        } else if self.bots_own && !sent_nothing {
            (self.sent_seq != 0).then_some(self.sent_seq)
        } else {
            (self.newest_seq != 0).then_some(self.newest_seq)
        }
    }

    fn message(&self, seq: i64, meta: &EntryMeta) -> bool {
        let EntryMeta::Assistant {
            has_words, sent, ..
        } = meta
        else {
            return false;
        };
        if self.outcome == Outcome::NO_REPLY {
            false
        } else if !self.bots_own {
            true
        } else if *sent {
            *has_words
        } else {
            self.newest() == Some(seq)
        }
    }

    pub(super) fn needed_seqs(&self, out: &mut Vec<i64>) {
        if !self.bots_own {
            return;
        }
        if self.newest_seq != 0 {
            out.push(self.newest_seq);
        }
        if self.sent_seq != 0 {
            out.push(self.sent_seq);
        }
    }

    pub(super) fn into_texts(self, entries: &HashMap<i64, Entry>) -> Texts {
        let newest = (self.newest_seq != 0)
            .then(|| entries.get(&self.newest_seq).cloned())
            .flatten();
        let sent = (self.sent_seq != 0)
            .then(|| entries.get(&self.sent_seq).cloned())
            .flatten();
        Texts::from_parts(
            self.bots_own,
            self.outcome,
            self.card,
            self.reacted,
            newest,
            sent,
        )
    }
}

/// Metadata equivalent of `chatlog::shown(run)`.
pub(super) fn shown_silent_meta<'a>(run: &[MetaEntry<'a>]) -> Vec<MetaEntry<'a>> {
    let mut asked = HashSet::<&str>::new();
    let mut shown = Vec::new();
    for &entry in run.iter().rev() {
        let mut entry = entry;
        match entry.meta {
            EntryMeta::Card { .. } => {
                entry.strip_card_run = true;
            }
            EntryMeta::Notice(_) => {}
            EntryMeta::Call { waits, .. } => {
                if !*waits && !asked.contains(entry.id) {
                    continue;
                }
                let parent = entry.meta.call_parent();
                if !parent.is_empty() {
                    asked.insert(parent);
                }
            }
            _ => continue,
        }
        shown.push(entry);
    }
    shown.reverse();
    shown
}

fn shown_meta<'a>(entries: &[MetaEntry<'a>], hides: Hiding) -> Vec<MetaEntry<'a>> {
    let open = entries
        .iter()
        .rposition(|entry| entry.kind == Kind::End)
        .map_or(0, |end| end + 1);
    let mut kept = Vec::with_capacity(entries.len());
    let mut run = 0;
    for (i, entry) in entries[..open].iter().enumerate() {
        if let EntryMeta::End { outcome, .. } = entry.meta {
            let ended = &entries[run..=i];
            if *outcome == Outcome::NO_REPLY {
                kept.extend(shown_silent_meta(ended));
            } else {
                kept.extend_from_slice(ended);
            }
            run = i + 1;
        }
    }
    kept.extend_from_slice(&entries[run..open]);
    match hides {
        Hiding::All => kept.extend(shown_silent_meta(&entries[open..])),
        Hiding::Words => kept.extend(
            entries[open..]
                .iter()
                .copied()
                .filter(|entry| entry.kind != Kind::Assistant),
        ),
        Hiding::Nothing => kept.extend_from_slice(&entries[open..]),
    }
    kept
}

#[derive(Default)]
pub(super) struct PlanOptions {
    pub over: bool,
    pub bots_own: bool,
    pub hides: Hiding,
    pub tail: TextsMeta,
}

pub(super) enum PlannedRow {
    Ready(Row),
    Fetch(FetchRow),
}

pub(super) struct FetchRow {
    seq: i64,
    run_over: bool,
    ended_at: i64,
    held_children: Vec<(ToolKind, i64, bool)>,
}

enum PlannedKind {
    Marker,
    Ready(Row),
    Fetch(FetchRow),
}

struct PlannedItem {
    kind: PlannedKind,
    seq: i64,
    end: bool,
    message: bool,
    work: bool,
    folds: bool,
    text: bool,
    call: Option<(ToolKind, String)>,
    began: i64,
    ended_at: i64,
}

fn messages_meta(entries: &[MetaEntry<'_>], options: &PlanOptions) -> Vec<bool> {
    let mut shows = Vec::with_capacity(entries.len());
    let mut texts = TextsMeta::of(options.bots_own);
    let run_to = |shows: &mut Vec<bool>, end: usize, texts: &TextsMeta| {
        let run = &entries[shows.len()..end];
        shows.extend(run.iter().map(|entry| texts.message(entry.seq, entry.meta)));
    };
    for (i, entry) in entries.iter().enumerate() {
        texts.hear(entry.seq, entry.meta, entry.strip_card_run);
        if entry.kind == Kind::End {
            run_to(&mut shows, i + 1, &texts);
            texts = TextsMeta::of(options.bots_own);
        }
    }
    texts.join(&options.tail);
    run_to(&mut shows, entries.len(), &texts);
    shows
}

/// Plans one run of `read_rows` (with `query.from == 0`) from metadata alone, emitting ready `ChatWorkRow` /
/// `ChatTurnRow` rows in memory and recording only the surviving entry sequence numbers that must be fetched from SQLite.
pub(super) fn plan_rows(
    entries: &[MetaEntry<'_>],
    options: &PlanOptions,
    needed_seqs: &mut Vec<i64>,
) -> Vec<PlannedRow> {
    let visible = shown_meta(entries, options.hides);
    let last_end = visible.iter().rposition(|entry| entry.kind == Kind::End);
    let shows = messages_meta(&visible, options);
    let mut cards: Vec<PlannedItem> = Vec::new();
    let mut parents: HashMap<&str, usize> = HashMap::new();
    let mut items: Vec<PlannedItem> = Vec::with_capacity(visible.len());
    let (mut next_entry, mut next_at) = (0i64, 0i64);
    for (i, entry) in visible.iter().enumerate() {
        let (ended_entry, ended_at) = if entry.kind == Kind::End {
            let ended = (next_entry, next_at);
            (next_entry, next_at) = (0, 0);
            ended
        } else {
            let in_run = matches!(
                entry.kind,
                Kind::User | Kind::Attn | Kind::Assistant | Kind::Reasoning | Kind::Call
            );
            if next_entry == 0 && in_run {
                next_entry = entry.seq;
                next_at = entry.meta.started_at();
            }
            (0, 0)
        };
        if entry.meta.is_taken_back() {
            continue;
        }
        let run_over = options.over || last_end.is_some_and(|end| i < end);
        let seq = entry.seq;
        let mut item = PlannedItem {
            kind: PlannedKind::Marker,
            seq,
            end: false,
            message: false,
            work: false,
            folds: false,
            text: false,
            call: None,
            began: 0,
            ended_at: 0,
        };
        match entry.meta {
            EntryMeta::User(user) => {
                item.kind = PlannedKind::Fetch(FetchRow {
                    seq,
                    run_over,
                    ended_at: 0,
                    held_children: Vec::new(),
                });
                item.message = true;
                item.began = user.at;
            }
            EntryMeta::Attn { at, .. } => {
                item.kind = PlannedKind::Fetch(FetchRow {
                    seq,
                    run_over,
                    ended_at: 0,
                    held_children: Vec::new(),
                });
                (item.message, item.work) = (true, true);
                item.began = *at;
            }
            EntryMeta::Assistant { at, has_words, .. } => {
                item.message = shows[i];
                (item.text, item.folds, item.work) = (!shows[i], !shows[i], !shows[i]);
                item.began = *at;
                if item.text && !*has_words {
                    continue;
                }
                item.kind = PlannedKind::Fetch(FetchRow {
                    seq,
                    run_over,
                    ended_at: 0,
                    held_children: Vec::new(),
                });
            }
            EntryMeta::Reasoning { at, .. } => {
                item.kind = PlannedKind::Fetch(FetchRow {
                    seq,
                    run_over,
                    ended_at: 0,
                    held_children: Vec::new(),
                });
                (item.folds, item.work) = (true, true);
                item.began = *at;
            }
            EntryMeta::Call {
                tool,
                started,
                ended,
                running,
                waits,
                ..
            } => {
                let effective_running = *running && !run_over;
                item.folds = !effective_running;
                item.kind = PlannedKind::Fetch(FetchRow {
                    seq,
                    run_over,
                    ended_at: 0,
                    held_children: Vec::new(),
                });
                item.call = Some((tool.clone(), entry.meta.call_edit_subject().to_owned()));
                item.work = !*waits;
                (item.began, item.ended_at) = (*started, *ended);
                let parent_id = entry.meta.call_parent();
                if let Some(&parent_idx) = parents.get(parent_id) {
                    let parent = &mut items[parent_idx];
                    parent.folds = false;
                    parent.work &= !*waits;
                    if let PlannedKind::Fetch(fetch) = &mut parent.kind {
                        fetch.held_children.push((tool.clone(), seq, *waits));
                    }
                    continue;
                }
                if !parent_id.is_empty() && !*waits {
                    continue;
                }
                parents.insert(entry.id, items.len());
            }
            EntryMeta::Notice(notice) => {
                if notice.quiet {
                    continue;
                }
                item.kind = PlannedKind::Fetch(FetchRow {
                    seq,
                    run_over,
                    ended_at: 0,
                    held_children: Vec::new(),
                });
                item.work = notice.is_work
                    || tells_of_the_harness(entry.id, &notice.event, notice.no_author);
                item.began = notice.at;
            }
            EntryMeta::Card { at, has_run, .. } => {
                item.kind = PlannedKind::Fetch(FetchRow {
                    seq,
                    run_over,
                    ended_at: 0,
                    held_children: Vec::new(),
                });
                item.began = *at;
                if *has_run && !entry.strip_card_run {
                    cards.push(item);
                    continue;
                }
            }
            EntryMeta::End { outcome, at, .. } => {
                items.push(PlannedItem {
                    kind: PlannedKind::Marker,
                    seq,
                    end: true,
                    message: false,
                    work: false,
                    folds: false,
                    text: false,
                    call: None,
                    began: *at,
                    ended_at: 0,
                });
                if *outcome != Outcome::ANSWERED {
                    item.kind = PlannedKind::Fetch(FetchRow {
                        seq,
                        run_over,
                        ended_at,
                        held_children: Vec::new(),
                    });
                    items.push(item);
                } else if ended_entry != 0 {
                    let lasted = match ended_at != 0 && *at >= ended_at {
                        true => nonzero(*at - ended_at),
                        false => None,
                    };
                    if let Ok(json) = to_raw_value(&ChatTurnRow {
                        id: entry.id.to_owned(),
                        entry: seq,
                        at: nonzero(*at),
                        ms: lasted,
                        ..ChatTurnRow::default()
                    }) {
                        item.kind = PlannedKind::Ready(Row {
                            id: entry.id.to_owned(),
                            json,
                        });
                        items.push(item);
                    }
                }
                items.append(&mut cards);
                continue;
            }
        }
        items.push(item);
    }
    items.append(&mut cards);

    if options.bots_own {
        items.retain(|item| !item.work);
    }

    let settles = |item: &PlannedItem| item.end || item.message || item.text;
    let settled = match options.over {
        true => items.len(),
        false => items
            .iter()
            .rposition(settles)
            .map_or(0, |last| last + usize::from(items[last].text)),
    };
    let mut out = Vec::new();
    let mut stretch: Vec<PlannedItem> = Vec::new();
    for (i, item) in items.into_iter().enumerate() {
        if i < settled && item.folds {
            stretch.push(item);
            continue;
        }
        close_planned(&mut stretch, item.began, &mut out, needed_seqs);
        push_planned(item, &mut out, needed_seqs);
    }
    close_planned(&mut stretch, 0, &mut out, needed_seqs);
    out
}

fn push_planned(item: PlannedItem, out: &mut Vec<PlannedRow>, needed_seqs: &mut Vec<i64>) {
    match item.kind {
        PlannedKind::Marker => {}
        PlannedKind::Ready(row) => out.push(PlannedRow::Ready(row)),
        PlannedKind::Fetch(fetch) => {
            needed_seqs.push(fetch.seq);
            out.push(PlannedRow::Fetch(fetch));
        }
    }
}

fn close_planned(
    stretch: &mut Vec<PlannedItem>,
    next: i64,
    out: &mut Vec<PlannedRow>,
    needed_seqs: &mut Vec<i64>,
) {
    let text = stretch.iter().any(|item| item.text);
    let calls = stretch.iter().filter(|item| item.call.is_some()).count();
    if calls < 2 && !text {
        for item in stretch.drain(..) {
            push_planned(item, out, needed_seqs);
        }
        return;
    }
    let work = work_row_planned(stretch, text.then_some(next));
    stretch.clear();
    if let Ok(json) = to_raw_value(&work) {
        out.push(PlannedRow::Ready(Row { id: work.id, json }));
    }
}

fn work_row_planned(stretch: &[PlannedItem], next: Option<i64>) -> ChatWorkRow {
    let mut calls: BTreeMap<String, i64> = BTreeMap::new();
    let mut files = HashSet::new();
    let (mut began, mut ended) = (0, 0);
    for item in stretch {
        if let Some((tool, subject)) = &item.call {
            *calls.entry(tool.to_string()).or_default() += 1;
            if *tool == ToolKind::EDIT && !subject.is_empty() {
                files.insert(subject);
            }
        } else if next.is_none() {
            continue;
        }
        if began == 0 {
            began = item.began;
        }
        ended = ended.max(item.began).max(item.ended_at);
    }
    ended = ended.max(next.unwrap_or(0));
    let from = stretch.first().map_or(0, |item| item.seq);
    let to = stretch.last().map_or(0, |item| item.seq);
    ChatWorkRow {
        id: format!("w{from}"),
        from,
        to,
        calls,
        files: files.len() as i64,
        ms: match began != 0 && ended >= began {
            true => nonzero(ended - began),
            false => None,
        },
        ..ChatWorkRow::default()
    }
}

pub(super) fn materialize_rows(
    planned: Vec<PlannedRow>,
    entries: &HashMap<i64, Entry>,
) -> Vec<Row> {
    let mut out = Vec::with_capacity(planned.len());
    for item in planned {
        match item {
            PlannedRow::Ready(row) => out.push(row),
            PlannedRow::Fetch(fetch) => {
                let Some(entry) = entries.get(&fetch.seq) else {
                    continue;
                };
                let json = match &*entry.data {
                    Data::User(said) => to_raw_value(&user_row(entry, said)).ok(),
                    Data::Attn(said) => to_raw_value(&attn_row(entry, said)).ok(),
                    Data::Assistant(said) => to_raw_value(&assistant_row(entry, said, None)).ok(),
                    Data::Reasoning(thought) => {
                        to_raw_value(&reasoning_row(entry, thought, None)).ok()
                    }
                    Data::Call(call) => {
                        let mut row = call_row(entry, call, fetch.run_over);
                        for (tool, child_seq, waits) in fetch.held_children {
                            let calls = row.calls.get_or_insert_default();
                            *calls.entry(tool.to_string()).or_default() += 1;
                            row.to = nonzero(child_seq);
                            if waits {
                                *row.waiting.get_or_insert_default() += 1;
                            }
                        }
                        to_raw_value(&row).ok()
                    }
                    Data::Notice(notice) => to_raw_value(&notice_row(entry, notice)).ok(),
                    Data::Card(card) => to_raw_value(&CardRow::new(entry, card)).ok(),
                    Data::End(end) => {
                        let run = RunStart {
                            at: fetch.ended_at,
                            ..RunStart::default()
                        };
                        to_raw_value(&end_row(entry, end, &run)).ok()
                    }
                };
                if let Some(json) = json {
                    out.push(Row {
                        id: entry.id.clone(),
                        json,
                    });
                }
            }
        }
    }
    out
}
