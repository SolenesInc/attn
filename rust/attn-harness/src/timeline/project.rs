use std::collections::{BTreeMap, HashMap, HashSet};

use attn_protocol::{
    ChatAssistantRow, ChatAttnRow, ChatAuthor, ChatBack, ChatCallApproval, ChatCallRow, ChatEndRow,
    ChatNoticeRow, ChatRateLimit, ChatReasoningRow, ChatRestored, ChatTurnRow, ChatUserRow,
    ChatWentBackRow, ChatWithdrawnInput, ChatWorkRow,
};
use serde::Serialize;
use serde_json::value::{RawValue, to_raw_value};

use super::present::{one_line, optional, present_command, present_diff, present_output, truthy};
use super::{GoesBack, Row, nonzero};
use crate::RawJson;
use crate::chatlog::{
    self, Approval, ApprovalChoice, ApprovalState, Author, Call, CallStatus, Card, CompactTrigger,
    Compaction, Data, End, Entry, Failure, FailureKind, Kind, Notice, NoticeEvent, Outcome, Point,
    Speech, Texts, ToolKind, WentBack,
};
use crate::names::Named;

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Gives only the rows that this row stands for.
    pub work: String,
    pub over: bool,
    pub live: bool,
    /// None for turns that no person can go back to or bring back from here.
    pub goes_back: Option<GoesBack>,
    /// Whether messages tell of the branches of the chat.
    pub branches: bool,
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
                let start = said.branch.as_ref().filter(|_| options.branches);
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
                placed.row = drawn(&ChatUserRow {
                    id,
                    entry: seq,
                    author: author(Some(&said.author)),
                    text: text.clone(),
                    pictures: some_of(&said.pictures),
                    ask: optional(&said.ask),
                    at: nonzero(said.at),
                    back: options
                        .goes_back
                        .as_ref()
                        .and_then(|of| of.offer(&entry.point)),
                    versions: some_of(&entry.versions).filter(|_| options.branches),
                    restored,
                    note: start.and_then(|start| optional(&start.note)),
                    ..ChatUserRow::default()
                });
                placed.message = true;
                placed.began = said.at;
            }
            Data::Attn(said) => {
                placed.row = drawn(&ChatAttnRow {
                    id,
                    entry: seq,
                    from: said.from.clone(),
                    text: said.text.clone(),
                    at: nonzero(said.at),
                    ..ChatAttnRow::default()
                });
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
                placed.row = drawn(&ChatAssistantRow {
                    id,
                    entry: nonzero(seq),
                    text: said.text.clone(),
                    streaming,
                    at: nonzero(said.at),
                    ..ChatAssistantRow::default()
                });
            }
            Data::Reasoning(thought) => {
                placed.row = drawn(&ChatReasoningRow {
                    id,
                    entry: nonzero(seq),
                    text: thought.text.clone(),
                    streaming,
                    at: nonzero(thought.at),
                    ..ChatReasoningRow::default()
                });
                (placed.folds, placed.work) = (true, true);
                placed.began = thought.at;
            }
            Data::Call(call) => {
                let row = call_row(entry, call, run_over);
                placed.folds = row.status != CallStatus::RUNNING.as_str();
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
                placed.row = match &notice.went_back {
                    Some(went) => drawn(&went_back_row(entry, notice, went, options)),
                    None => drawn(&notice_row(entry, notice)),
                };
                placed.work = notice.is_work();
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
    ChatCallRow {
        id: entry.id.clone(),
        entry: entry.seq,
        kind: call.tool.to_string(),
        name: call.name.clone(),
        server: optional(&call.server),
        command: present_command(&call.tool, &call.subject, &subject),
        subject: optional(&subject),
        summary: summary.as_deref().and_then(optional),
        status: status.to_string(),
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
        state: approval.state.to_string(),
        rule: approval.rule.clone(),
        words: optional(&approval.words),
        reason: optional(&approval.reason),
        choice: picks
            .contains(&approval.choice)
            .then(|| approval.choice.to_string()),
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
    ChatNoticeRow {
        id: entry.id.clone(),
        entry: entry.seq,
        event: notice.event.to_string(),
        author: author(notice.author.as_ref()),
        text,
        at: nonzero(notice.at),
        requestId: optional(&notice.request_id),
        withdrawn: withdrawn(notice),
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

impl GoesBack {
    fn offer(&self, point: &Point) -> Option<ChatBack> {
        let reaches = match point {
            Point::First => self.to_first,
            Point::Marked(harness) => *harness == self.harness,
            Point::Unmarked => false,
        };
        reaches.then_some(ChatBack {
            brings_back: self.keeps_turns,
            note: self.writes_notes,
        })
    }
}

fn went_back_row(
    entry: &Entry,
    notice: &Notice,
    went: &WentBack,
    options: &Options,
) -> ChatWentBackRow {
    let keeps = options.goes_back.as_ref().filter(|of| of.keeps_turns);
    ChatWentBackRow {
        id: entry.id.clone(),
        entry: entry.seq,
        turns: went.turns,
        files: went.files.as_ref().map(|files| files.changed),
        note: optional(&went.note),
        said: optional(&entry.replaced),
        brings_back: keeps.is_some_and(|of| of.harness == went.kept_by),
        at: nonzero(notice.at),
        requestId: optional(&notice.request_id),
        withdrawn: withdrawn(notice),
        ..ChatWentBackRow::default()
    }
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
        outcome: end.outcome.to_string(),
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
