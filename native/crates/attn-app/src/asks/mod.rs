pub(crate) mod attach;
pub(crate) mod commands;
pub(crate) mod inline;
pub(crate) mod motion;
pub(crate) mod panel;
mod place;
pub(crate) mod proposals;
mod saving;
pub(crate) mod tile;
pub(crate) mod turning;
pub(crate) mod view;

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::Hash;
use std::rc::Rc;

use attn_client::Facts;
use attn_protocol::{
    Ask, AskAnswer, AskAnswerMessage, AskDefault, AskDismissMessage, AskFollowUpMessage, AskPart,
    AskQuestion, AskWhen, Seed, Session, WaitTender,
};
use attn_ui::system::LongText;
use pulldown_cmark::Parser;
use rune::Tx;
use rune_kit::markdown::{Block, Style, parse_cached};

use crate::State;
use crate::draft_keeping::Kept as _;
use crate::reads::Reads as _;
use crate::shell::Layer;
use crate::sidebar::queue::{self, Entry, Turn};
use crate::uploads::File;

use place::{answer_with, brief, routine_asking, subject_adds, taken};
pub(crate) use place::{part, reads};
pub(crate) use saving::{follow_drafts, poll as keep_drafts};
pub(crate) use view::{
    ChipLevel, chip, chip_widths, document, follow_href, open_command_key, panel_surface_key,
    preview, run_scoped, sheet, title_button,
};

pub(crate) const SETTING: &str = "asks_enabled";
pub(crate) const SHEET: &str = "asks.sheet";
const CREW_DAEMON_ID: &str = "attn";
const TENDER_RESUME: &str = "garden.tender_resume";

pub(crate) struct Waiting<'a> {
    pub tender: &'a WaitTender,
    pub answer: String,
    pub resumes: bool,
}

#[derive(Default)]
pub struct Asks {
    pub(crate) selected: Option<String>,
    /// The ask that an agent's tile shows.
    in_tile: Option<tile::Shown>,
    /// The ask with no agent left that the queue opened the dialog for.
    from_queue: Option<String>,
    pub(crate) show_replied: bool,
    pub(crate) keys_shown: bool,
    pub(crate) follows_open: Option<String>,
    pub(crate) drafts: HashMap<String, Draft>,
    pub(crate) follow_ups: HashMap<String, FollowUp>,
    pub(crate) sending: Option<Sending>,
    pub(crate) dropping: bool,
    pub(crate) dropping_on: Option<(String, String)>,
    covered: LongText,
    pub(crate) error: Option<(String, String)>,
    focused_on: Option<(String, bool)>,
    pub(crate) quotable: Option<String>,
    pub(crate) motion: motion::Motion,
    pub(crate) panels: panel::Panels,
}

#[derive(Default)]
pub(crate) struct FollowUp {
    edit: LongText,
    submission: Option<AskFollowUpMessage>,
}

pub(crate) struct Sending {
    ask: String,
    request: String,
    gives_up_at: Option<f64>,
}

/// How long a send waits for the daemon's reply before Send comes back. A healthy round trip
/// from a Mac through its relaying daemon takes at most 503 ms (seed s-mbmrx0); the link itself
/// is left once the daemon says nothing for 10 s, and the daemon drops an app whose commands
/// stalled after 40 s (seed s-qg8sdq). A reply that comes later still lands.
const UNANSWERED_SECONDS: f64 = 10.0;

const UNANSWERED: &str = "The daemon has not answered yet and may still take this. Try again.";

pub(crate) fn give_up_unanswered(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let Some(sending) = &mut state.window.asks.sending else {
        return false;
    };
    let at = *sending.gives_up_at.get_or_insert(now + UNANSWERED_SECONDS);
    if now < at {
        tx.wake_at(at);
        return false;
    }
    let ask = std::mem::take(&mut sending.ask);
    state.window.asks.sending = None;
    state.window.asks.error = Some((ask, UNANSWERED.to_owned()));
    true
}

fn start_sending(state: &mut State, ask: &str) -> String {
    let request = state.next_request_id();
    state.window.asks.sending = Some(Sending {
        ask: ask.to_owned(),
        request: request.clone(),
        gives_up_at: None,
    });
    state.window.asks.error = None;
    request
}

fn end_send(state: &mut State, request: &str) {
    let current = state
        .window
        .asks
        .sending
        .as_ref()
        .is_some_and(|s| s.request == request);
    if current {
        state.window.asks.sending = None;
    }
}

fn took(state: &mut State, ask: &str) {
    if state
        .window
        .asks
        .error
        .as_ref()
        .is_some_and(|(id, _)| id == ask)
    {
        state.window.asks.error = None;
    }
}

#[derive(Default)]
pub(crate) struct Draft {
    pub answers: BTreeMap<String, Answer>,
    pub note: LongText,
    pub note_opened: bool,
    pub active: Option<Stop>,
    pub files: Vec<attach::Attached>,
    pub sends_after_upload: Option<ToChief>,
    taken: bool,
    keeping: crate::draft_keeping::Keeping,
    answer_submission: Option<AnswerSubmission>,
}

struct AnswerSubmission {
    id: String,
    fingerprint: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    Question(String),
    Note,
}

#[derive(Clone, Copy)]
pub(crate) enum AnswerSource<'a> {
    Draft(Option<&'a Draft>),
    Reply(&'a [AskAnswer]),
}

pub(crate) fn active_questions<'a>(ask: &'a Ask, source: AnswerSource<'_>) -> HashSet<&'a str> {
    let mut active = HashSet::new();
    for question in questions(ask) {
        if question_active(question, &active, source) {
            active.insert(question.key.as_str());
        }
    }
    active
}

fn question_active(
    question: &AskQuestion,
    active: &HashSet<&str>,
    source: AnswerSource<'_>,
) -> bool {
    let Some(when) = question.when.as_deref() else {
        return true;
    };
    when.iter().all(|cond| when_holds(cond, active, source))
}

fn when_holds(cond: &AskWhen, active: &HashSet<&str>, source: AnswerSource<'_>) -> bool {
    if !active.contains(cond.key.as_str()) {
        return false;
    }
    let found = match source {
        AnswerSource::Draft(Some(draft)) => draft
            .answers
            .get(&cond.key)
            .map(|a| (a.picked.as_slice(), !a.other.text.trim().is_empty())),
        AnswerSource::Draft(None) => None,
        AnswerSource::Reply(answers) => answers.iter().find(|a| a.key == cond.key).map(|a| {
            (
                a.picked.as_slice(),
                a.other.as_deref().is_some_and(|o| !o.trim().is_empty()),
            )
        }),
    };
    let Some((picked, has_other)) = found else {
        return false;
    };
    when_matches_values(cond, picked, has_other)
}

fn when_matches_values(cond: &AskWhen, picked: &[String], has_other: bool) -> bool {
    if picked.is_empty() && !has_other {
        return false;
    }
    let want = cond.value.to_lowercase();
    let hit = picked.iter().any(|p| p.to_lowercase() == want);
    match cond.op {
        attn_protocol::AskWhenOp::Eq => hit,
        attn_protocol::AskWhenOp::Neq => !hit,
        attn_protocol::AskWhenOp::Unrecognized(_) => false,
    }
}

fn is_decimal_literal(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0;
    if matches!(bytes.get(i), Some(b'+' | b'-')) {
        i += 1;
    }
    let int_start = i;
    while matches!(bytes.get(i), Some(b'0'..=b'9')) {
        i += 1;
    }
    let has_int = i > int_start;
    let mut has_frac = false;
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        let frac_start = i;
        while matches!(bytes.get(i), Some(b'0'..=b'9')) {
            i += 1;
        }
        has_frac = i > frac_start;
        if !has_frac {
            return false;
        }
    }
    if !has_int && !has_frac {
        return false;
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let exp_start = i;
        while matches!(bytes.get(i), Some(b'0'..=b'9')) {
            i += 1;
        }
        if i == exp_start {
            return false;
        }
    }
    i == bytes.len()
}

pub(crate) fn parse_number(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if !is_decimal_literal(trimmed) {
        return None;
    }
    let v = trimmed.parse::<f64>().ok()?;
    if !v.is_finite() {
        return None;
    }
    Some(if v == 0.0 { 0.0 } else { v })
}

pub(crate) fn format_number(v: f64) -> String {
    let v = if v == 0.0 { 0.0 } else { v };
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

pub(crate) fn number_error(question: &AskQuestion, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let spec = question.number.as_ref();
    let integer = spec.and_then(|s| s.integer) == Some(true);
    let Some(v) = parse_number(trimmed) else {
        return Some(if integer {
            "Enter a whole number".to_owned()
        } else {
            "Enter a number".to_owned()
        });
    };
    if integer && v.fract() != 0.0 {
        return Some("Enter a whole number".to_owned());
    }
    let min = spec.and_then(|s| s.min);
    let max = spec.and_then(|s| s.max);
    match (min, max) {
        (Some(lo), Some(hi)) if v < lo || v > hi => Some(format!(
            "Must be between {} and {}",
            format_number(lo),
            format_number(hi)
        )),
        (Some(lo), _) if v < lo => Some(format!("Must be at least {}", format_number(lo))),
        (_, Some(hi)) if v > hi => Some(format!("Must be at most {}", format_number(hi))),
        _ => None,
    }
}

pub(crate) fn number_hint(question: &AskQuestion) -> Option<String> {
    let spec = question.number.as_ref();
    let integer = spec.and_then(|s| s.integer) == Some(true);
    let min = spec.and_then(|s| s.min);
    let max = spec.and_then(|s| s.max);
    let range = match (min, max) {
        (Some(lo), Some(hi)) => Some(format!("{}–{}", format_number(lo), format_number(hi))),
        (Some(lo), None) => Some(format!("At least {}", format_number(lo))),
        (None, Some(hi)) => Some(format!("At most {}", format_number(hi))),
        (None, None) => None,
    };
    match (integer, range) {
        (true, Some(range)) => Some(format!("Whole number · {range}")),
        (true, None) => Some("Whole number".to_owned()),
        (false, Some(range)) => Some(range),
        (false, None) => None,
    }
}

pub(crate) fn number_preview(question: &AskQuestion) -> String {
    number_hint(question).unwrap_or_else(|| "Number".to_owned())
}

pub(crate) fn stops(ask: &Ask, draft: Option<&Draft>) -> Vec<Stop> {
    let active = active_questions(ask, AnswerSource::Draft(draft));
    questions(ask)
        .filter(|q| active.contains(q.key.as_str()) && Kind::of(q) != Kind::Unknown)
        .map(|q| Stop::Question(q.key.clone()))
        .chain([Stop::Note])
        .collect()
}

pub(crate) fn active(state: &State, ask: &Ask) -> Stop {
    let draft = state.window.asks.drafts.get(&ask.id);
    let visible_stops = stops(ask, draft);
    if let Some(stop) = draft
        .and_then(|d| d.active.clone())
        .filter(|s| visible_stops.contains(s))
    {
        return stop;
    }
    let active = active_questions(ask, AnswerSource::Draft(draft));
    let choosing: Vec<&AskQuestion> = questions(ask)
        .filter(|q| active.contains(q.key.as_str()) && Kind::of(q).chooses())
        .collect();
    choosing
        .iter()
        .find(|q| !chosen(draft, q))
        .or(choosing.first())
        .copied()
        .map_or_else(
            || visible_stops.into_iter().next().unwrap_or(Stop::Note),
            |q| Stop::Question(q.key.clone()),
        )
}

pub(crate) fn drop_on_sheet(state: &mut State, paths: &[std::path::PathBuf]) {
    if let Some(ask) = shown_open(state) {
        let to = attach_target(state, &ask);
        attach::dropped(state, &ask.id, &to, paths);
    }
}

pub(crate) fn paste_into_field(state: &mut State, content: &rune::ClipboardContent) -> bool {
    paste(state, content, attach::Into::Field)
}

pub(crate) fn paste_on_sheet(state: &mut State, content: &rune::ClipboardContent, tx: &mut Tx) {
    if tx.focused() == Some(panel::TERMINAL) {
        crate::keys::on_paste(state, content, tx);
        return;
    }
    paste(state, content, attach::Into::Sheet);
}

fn paste(state: &mut State, content: &rune::ClipboardContent, into: attach::Into) -> bool {
    let Some(ask) = shown_open(state) else {
        return false;
    };
    paste_to(state, &ask, content, into)
}

fn paste_into_field_of(state: &mut State, ask: &str, content: &rune::ClipboardContent) -> bool {
    let Some(ask) = state.facts.asks.iter().find(|a| a.id == ask).cloned() else {
        return false;
    };
    paste_to(state, &ask, content, attach::Into::Field)
}

fn paste_to(
    state: &mut State,
    ask: &Ask,
    content: &rune::ClipboardContent,
    into: attach::Into,
) -> bool {
    let to = attach_target(state, ask);
    attach::paste(state, &ask.id, &to, content, into)
}

pub(crate) fn attach_target(state: &State, ask: &Ask) -> Stop {
    match active(state, ask) {
        Stop::Question(key)
            if questions(ask).any(|q| q.key == key && Kind::of(q) == Kind::File) =>
        {
            Stop::Question(key)
        }
        _ => Stop::Note,
    }
}

fn chosen(draft: Option<&Draft>, question: &AskQuestion) -> bool {
    draft
        .and_then(|d| d.answers.get(&question.key))
        .is_some_and(|a| !a.picked.is_empty() || !a.other.text.trim().is_empty())
}

fn stop_of(state: &State, ask: &Ask, focused: &str) -> Option<Stop> {
    let draft = state.window.asks.drafts.get(&ask.id);
    stops(ask, draft)
        .into_iter()
        .find(|stop| controls(state, ask, stop).iter().any(|c| c == focused))
}

fn input_of(state: &State, ask: &Ask, stop: &Stop) -> String {
    let Stop::Question(key) = stop else {
        return note_input(state, ask);
    };
    let Some(question) = questions(ask).find(|q| &q.key == key) else {
        return note_input(state, ask);
    };
    match Kind::of(question) {
        Kind::Text => return view::text_key(key),
        Kind::Number => return view::number_key(key),
        Kind::File => return view::drop_key(key),
        Kind::Unknown => return note_input(state, ask),
        Kind::One | Kind::Any => {}
    }
    let picked = state
        .window
        .asks
        .drafts
        .get(&ask.id)
        .and_then(|d| d.answers.get(key))
        .and_then(|a| a.picked.first());
    match question
        .choices
        .iter()
        .position(|c| Some(&c.label) == picked)
        .or((!question.choices.is_empty()).then_some(0))
    {
        Some(i) => view::choice_key(key, i),
        None => view::other_key(key),
    }
}

fn controls(state: &State, ask: &Ask, stop: &Stop) -> Vec<String> {
    let draft = state.window.asks.drafts.get(&ask.id);
    let removes = draft
        .into_iter()
        .flat_map(|d| d.files_on(stop))
        .map(|f| view::remove_file_key(&f.id));
    let Stop::Question(key) = stop else {
        return std::iter::once(note_input(state, ask))
            .chain(removes)
            .chain([view::ATTACH.to_owned()])
            .collect();
    };
    let Some(question) = questions(ask).find(|q| &q.key == key) else {
        return vec![note_input(state, ask)];
    };
    let answer = draft.and_then(|d| d.answers.get(key));
    match Kind::of(question) {
        Kind::Text => {
            let suggested = question.recommended.as_ref().is_some_and(|r| !r.is_empty());
            let written = answer.is_some_and(|a| !a.text.text.trim().is_empty());
            return std::iter::once(view::text_key(key))
                .chain((suggested && !written).then(|| view::suggestion_key(key)))
                .collect();
        }
        Kind::Number => {
            let suggested = question.recommended.as_ref().is_some_and(|r| !r.is_empty());
            let written = answer.is_some_and(|a| !a.text.text.trim().is_empty());
            return std::iter::once(view::number_key(key))
                .chain((suggested && !written).then(|| view::suggestion_key(key)))
                .collect();
        }
        Kind::File => return removes.chain([view::drop_key(key)]).collect(),
        Kind::Unknown => return vec![input_of(state, ask, stop)],
        Kind::One | Kind::Any => {}
    }
    let condition = answer
        .filter(|a| !a.picked.is_empty())
        .map(|a| match a.condition {
            Some(_) => view::condition_key(key),
            None => view::add_condition_key(key),
        });
    (0..question.choices.len())
        .map(|i| view::choice_key(key, i))
        .chain(condition)
        .chain([view::other_key(key)])
        .collect()
}

fn tab_controls(state: &State, ask: &Ask, stop: &Stop) -> Vec<String> {
    let input = input_of(state, ask, stop);
    let all = controls(state, ask, stop);
    let Stop::Question(key) = stop else {
        return all;
    };
    let other = view::other_key(key);
    let past_condition_field = all.contains(&view::condition_key(key));
    let choices = questions(ask)
        .find(|q| &q.key == key)
        .map_or(0, |q| q.choices.len());
    let after_choices = all
        .into_iter()
        .skip(choices)
        .filter(|c| *c != input && (*c != other || past_condition_field))
        .collect::<Vec<_>>();
    std::iter::once(input).chain(after_choices).collect()
}

fn enter(state: &mut State, ask: &Ask, stop: Stop, tx: &mut Tx) {
    let input = input_of(state, ask, &stop);
    focus_in(state, ask, stop, input, tx);
}

fn focus_in(state: &mut State, ask: &Ask, stop: Stop, control: String, tx: &mut Tx) {
    if control == view::NOTE {
        state.draft(&ask.id).note_opened = true;
    }
    activate(state, &ask.id, stop);
    tx.focus_and_reveal(control, tx.by_keys() || tx.focus_visible());
}

pub(crate) fn activate(state: &mut State, ask: &str, stop: Stop) {
    state.draft(ask).active = Some(stop);
}

fn shown_open(state: &State) -> Option<Ask> {
    let (id, replied) = state.shown_ask()?;
    if replied {
        return None;
    }
    state.facts.asks.iter().find(|a| a.id == id).cloned()
}

pub(crate) fn tab(state: &mut State, by: isize, tx: &mut Tx) -> bool {
    let Some(ask) = shown_open(state) else {
        return false;
    };
    let focused = (tx.focused())
        .filter(|f| *f != SHEET && *f != view::ASK_VIEW)
        .map(str::to_owned);
    let here = match &focused {
        Some(focused) => match stop_of(state, &ask, focused) {
            Some(stop) => stop,
            None => return false,
        },
        None => active(state, &ask),
    };
    if by > 0 && focused.is_none() && !is_begun(state, &ask.id) {
        enter(state, &ask, here, tx);
        return true;
    }
    let inside = tab_controls(state, &ask, &here);
    let within = focused
        .and_then(|f| inside.iter().position(|c| *c == f))
        .and_then(|at| step_in(&inside, at, by));
    if let Some(control) = within {
        focus_in(state, &ask, here, control, tx);
        return true;
    }
    let draft = state.window.asks.drafts.get(&ask.id);
    let stops = stops(&ask, draft);
    let at = stops.iter().position(|s| *s == here).unwrap_or(0) as isize;
    let Some(next) = step_in(&stops, at as usize, by) else {
        return false;
    };
    let mut entered = tab_controls(state, &ask, &next);
    let control = if by > 0 {
        entered.swap_remove(0)
    } else {
        entered
            .pop()
            .unwrap_or_else(|| input_of(state, &ask, &next))
    };
    focus_in(state, &ask, next, control, tx);
    true
}

fn step_in<T: Clone>(items: &[T], at: usize, by: isize) -> Option<T> {
    let to = at as isize + by;
    usize::try_from(to)
        .ok()
        .and_then(|to| items.get(to))
        .cloned()
}

pub(crate) fn arrow(state: &mut State, by: isize, tx: &mut Tx) -> bool {
    let Some(ask) = shown_open(state) else {
        return false;
    };
    let Some(focused) = tx.focused().map(str::to_owned) else {
        return false;
    };
    let Some(stop) = stop_of(state, &ask, &focused) else {
        return false;
    };
    let inside = controls(state, &ask, &stop);
    let at = inside.iter().position(|c| *c == focused).unwrap_or(0);
    if let Some(control) = step_in(&inside, at, by) {
        focus_in(state, &ask, stop, control, tx);
    }
    true
}

pub(crate) fn number(state: &mut State, n: usize, tx: &mut Tx) -> bool {
    let Some(ask) = shown_open(state) else {
        return false;
    };
    let Stop::Question(key) = active(state, &ask) else {
        return false;
    };
    let Some(question) = questions(&ask).find(|q| q.key == key).cloned() else {
        return false;
    };
    let kind = Kind::of(&question);
    if !kind.chooses() || n == 0 {
        return false;
    }
    if n == question.choices.len() + 1 {
        activate(state, &ask.id, Stop::Question(key.clone()));
        tx.focus_and_reveal(view::other_key(&key), tx.by_keys() || tx.focus_visible());
        return true;
    }
    let Some(choice) = question.choices.get(n - 1) else {
        return false;
    };
    choose(state, &ask.id, &key, kind, &choice.label, tx);
    tx.scroll_into_view(view::choice_key(&key, n - 1));
    true
}

pub(crate) fn note_open(state: &State, ask: &Ask) -> bool {
    let draft = state.window.asks.drafts.get(&ask.id);
    questions(ask).next().is_none()
        || draft.is_some_and(|d| {
            d.note_opened || !d.note.text.is_empty() || d.files_on(&Stop::Note).next().is_some()
        })
}

fn note_input(state: &State, ask: &Ask) -> String {
    if note_open(state, ask) {
        view::NOTE.to_owned()
    } else {
        view::ADD_NOTE.to_owned()
    }
}

pub(crate) fn press_note(state: &mut State, ask: &str) {
    state.draft(ask).note_opened = true;
    activate(state, ask, Stop::Note);
}

pub(crate) fn open_note(state: &mut State, tx: &mut Tx) -> bool {
    let Some(ask) = shown_open(state) else {
        return false;
    };
    state.draft(&ask.id).note_opened = true;
    enter(state, &ask, Stop::Note, tx);
    true
}

pub(crate) fn quote(state: &mut State, tx: &mut Tx) -> bool {
    let Some(ask) = shown_open(state) else {
        return false;
    };
    let Some(passage) = tx
        .text_selection()
        .map(|s| s.text().trim().to_owned())
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    let quoted: Vec<String> = passage
        .lines()
        .map(|line| format!("> {}", line.trim()).trim_end().to_owned())
        .collect();
    let note = state.note(&ask.id);
    let written = note.text.trim_end();
    let text = if written.is_empty() {
        format!("{}\n", quoted.join("\n"))
    } else {
        format!("{written}\n\n{}\n", quoted.join("\n"))
    };
    *note = rewritten(note, text);
    state.window.asks.quotable = None;
    tx.clear_text_selection();
    enter(state, &ask, Stop::Note, tx);
    true
}

pub(crate) fn rewritten(edit: &LongText, text: String) -> LongText {
    let mut rewritten = LongText::new(text);
    rewritten.set_dragged_height(edit.dragged_height());
    rewritten
}

#[derive(Default)]
pub(crate) struct Answer {
    pub picked: Vec<String>,
    pub other: LongText,
    pub text: LongText,
    pub condition: Option<LongText>,
    pub from_page: proposals::FromPage,
}

impl Answer {
    fn replace_picks(&mut self, kind: Kind, picked: Vec<String>) {
        let still_qualifies = match kind {
            Kind::Any => !picked.is_empty(),
            Kind::One | Kind::Text | Kind::File | Kind::Number | Kind::Unknown => {
                self.picked == picked
            }
        };
        if !still_qualifies {
            self.condition = None;
        }
        self.picked = picked;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    One,
    Any,
    Text,
    File,
    Number,
    Unknown,
}

impl Kind {
    pub(crate) fn of(question: &AskQuestion) -> Kind {
        match question.kind {
            attn_protocol::AskQuestionKind::One => Kind::One,
            attn_protocol::AskQuestionKind::Any => Kind::Any,
            attn_protocol::AskQuestionKind::Text => Kind::Text,
            attn_protocol::AskQuestionKind::File => Kind::File,
            attn_protocol::AskQuestionKind::Number => Kind::Number,
            attn_protocol::AskQuestionKind::Unrecognized(_) => Kind::Unknown,
        }
    }

    pub(crate) fn chooses(self) -> bool {
        matches!(self, Kind::One | Kind::Any)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Owner {
    Live(attn_protocol::SessionID),
    Crew(String),
    Waiting(attn_protocol::SessionID),
    UntendedSeed(String),
    ClosedSession(attn_protocol::SessionID),
}

impl Owner {
    pub(crate) fn key(&self) -> String {
        match self {
            Owner::Live(id) => format!("session.{id}"),
            Owner::Crew(member) => format!("crew.{member}"),
            Owner::Waiting(session) => format!("waiting.{session}"),
            Owner::UntendedSeed(seed) => format!("seed.{seed}"),
            Owner::ClosedSession(session) => format!("closed.{session}"),
        }
    }
}

pub(crate) struct Item<'a> {
    pub ask: &'a Ask,
    pub holder: Option<&'a Session>,
    pub waiting: Option<Waiting<'a>>,
    pub owner: Owner,
    pub from: String,
    pub to_chief: bool,
    pub questions: usize,
    pub snoozed_until: Option<&'a str>,
}

pub(crate) struct Lists<'a> {
    pub live: Vec<Item<'a>>,
    pub snoozed: Vec<Item<'a>>,
    pub replied: Vec<Item<'a>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Claim<'a> {
    Session(&'a attn_protocol::SessionID),
    Crew(&'a str),
    Stake(&'a str),
}

impl<'a> Claim<'a> {
    fn of(session: &'a Session) -> [Option<Claim<'a>>; 3] {
        [
            Some(Claim::Session(&session.id)),
            session.crew_member.as_deref().map(Claim::Crew),
            session.seed_id.as_deref().map(Claim::Stake),
        ]
    }
}

fn first_of_each<K: Eq + Hash, V>(
    wanted: impl Iterator<Item = K>,
    all: impl Iterator<Item = (K, V)>,
) -> HashMap<K, V> {
    let mut missing: HashSet<K> = wanted.collect();
    let mut found = HashMap::new();
    for (key, value) in all {
        if missing.is_empty() {
            break;
        }
        if missing.remove(&key) {
            found.insert(key, value);
        }
    }
    found
}

struct Asked<'a> {
    ask: &'a Ask,
    seed: Option<&'a Seed>,
}

impl<'a> Asked<'a> {
    fn of(ask: &'a Ask, facts: &'a Facts) -> Asked<'a> {
        Asked::all(std::iter::once(ask), facts).remove(0)
    }

    fn all(asks: impl Iterator<Item = &'a Ask>, facts: &'a Facts) -> Vec<Asked<'a>> {
        let asks: Vec<&Ask> = asks.collect();
        let seeds = first_of_each(
            asks.iter().filter_map(|ask| ask.seed_id.as_deref()),
            (facts.garden.of(&facts.profiles.selected).iter())
                .map(|seed| (seed.id.as_str(), &**seed)),
        );
        (asks.into_iter())
            .map(|ask| Asked {
                ask,
                seed: (ask.seed_id.as_deref()).and_then(|id| seeds.get(id).copied()),
            })
            .collect()
    }

    fn claims(&self) -> [Option<Claim<'a>>; 2] {
        let ask = self.ask;
        let only = |claim| [Some(claim), None];
        match (self.seed, &ask.seed_id, &ask.crew_member) {
            (Some(seed), _, _) => match &seed.tender {
                Some(tender) => [
                    tender.session_id.as_ref().map(Claim::Session),
                    tender
                        .r#ref
                        .as_str()
                        .strip_prefix("member:")
                        .map(Claim::Crew),
                ],
                None if questions(ask).next().is_none() => only(Claim::Session(&ask.session_id)),
                None => [None, None],
            },
            (None, Some(seed), _) => only(Claim::Stake(seed)),
            (None, None, Some(member)) => only(Claim::Crew(member)),
            (None, None, None) => only(Claim::Session(&ask.session_id)),
        }
    }

    fn belongs_to(&self, session: &Session) -> bool {
        let held = Claim::of(session);
        (self.claims().iter().flatten()).any(|claim| held.contains(&Some(*claim)))
    }

    fn crew_member(&self) -> Option<&'a str> {
        match self.seed {
            Some(seed) => seed.tender.as_ref()?.r#ref.as_str().strip_prefix("member:"),
            None => self.ask.crew_member.as_deref(),
        }
    }
}

fn holders<'a>(asked: &[Asked<'a>], facts: &'a Facts) -> Vec<Option<&'a Session>> {
    let claims: Vec<_> = asked.iter().map(Asked::claims).collect();
    let sessions = first_of_each(
        claims.iter().flatten().flatten().copied(),
        (facts.sessions.iter().enumerate()).flat_map(|(at, session)| {
            (Claim::of(session).into_iter().flatten()).map(move |claim| (claim, (at, session)))
        }),
    );
    (claims.iter())
        .map(|claims| {
            (claims.iter().flatten())
                .filter_map(|claim| sessions.get(claim))
                .min_by_key(|(at, _)| *at)
                .map(|(_, session)| *session)
        })
        .collect()
}

pub(crate) fn items<'a>(asks: impl Iterator<Item = &'a Ask>, facts: &'a Facts) -> Vec<Item<'a>> {
    let asked = Asked::all(asks, facts);
    let holders = holders(&asked, facts);
    (asked.iter().zip(holders))
        .map(|(asked, holder)| Item::new(asked, holder, facts))
        .collect()
}

impl<'a> Item<'a> {
    pub(crate) fn of(ask: &'a Ask, facts: &'a Facts) -> Item<'a> {
        items(std::iter::once(ask), facts).remove(0)
    }

    fn new(asked: &Asked<'a>, holder: Option<&'a Session>, facts: &'a Facts) -> Item<'a> {
        let ask = asked.ask;
        let crew_member = asked.crew_member();
        let waiting = holder
            .is_none()
            .then(|| waiting_tender(asked, facts))
            .flatten();
        let owner = owner_of(ask, holder, crew_member, waiting.as_ref().map(|w| w.tender));
        Item {
            ask,
            holder,
            from: from(
                ask,
                holder,
                crew_member,
                waiting.as_ref().map(|s| s.tender),
                &facts.harnesses,
            ),
            owner,
            waiting,
            to_chief: to_chief(ask, facts),
            questions: questions(ask).count(),
            snoozed_until: None,
        }
    }

    fn waiting_since(&self) -> Option<&'a str> {
        let holder = self.holder.filter(|s| s.turn_owed == Some(true))?;
        Some((holder.turn_opened_at.as_deref()).unwrap_or(&self.ask.created_at))
    }
}

impl<'a> Lists<'a> {
    pub(crate) fn of(facts: &'a Facts, now_ms: i64) -> Lists<'a> {
        let (mut open, mut replied): (Vec<Item>, Vec<Item>) = items(facts.asks.iter(), facts)
            .into_iter()
            .partition(|item| item.ask.reply.is_none());
        open.sort_by_key(|item| {
            let (ask, turn) = (item.ask, item.waiting_since());
            (turn.is_none(), turn, &ask.created_at, &ask.id)
        });
        let (mut live, mut snoozed) = (Vec::new(), Vec::new());
        for mut item in open {
            let until = item.holder.and_then(|s| s.turn_snoozed_until.as_deref());
            if queue::is_snoozed(until, now_ms) {
                item.snoozed_until = until;
                snoozed.push(item);
            } else {
                live.push(item);
            }
        }
        snoozed.sort_by(|a, b| a.snoozed_until.cmp(&b.snoozed_until));
        replied.sort_by(|a, b| {
            let at = |item: &Item<'a>| item.ask.reply.as_ref().map(|r| &r.answered_at);
            at(b).cmp(&at(a)).then_with(|| a.ask.id.cmp(&b.ask.id))
        });
        Lists {
            live: cluster_by_owner(live),
            snoozed: cluster_by_owner(snoozed),
            replied,
        }
    }

    pub(crate) fn shown(self, replied: bool) -> Vec<Item<'a>> {
        let mut items = self.live;
        items.extend(self.snoozed);
        if replied {
            items.extend(self.replied);
        }
        items
    }
}

fn cluster_by_owner<'a>(items: Vec<Item<'a>>) -> Vec<Item<'a>> {
    let mut groups: Vec<(Owner, Vec<Item<'a>>)> = Vec::new();
    for item in items {
        if let Some((_, group)) = groups.iter_mut().find(|(owner, _)| *owner == item.owner) {
            group.push(item);
        } else {
            groups.push((item.owner.clone(), vec![item]));
        }
    }
    groups.into_iter().flat_map(|(_, group)| group).collect()
}

fn owner_of(
    ask: &Ask,
    holder: Option<&Session>,
    crew_member: Option<&str>,
    waiting: Option<&WaitTender>,
) -> Owner {
    if let Some(session) = holder {
        return Owner::Live(session.id.clone());
    }
    if let Some(member) = crew_member {
        return Owner::Crew(member.to_owned());
    }
    if let Some(tender) = waiting {
        return Owner::Waiting(tender.session_id.clone());
    }
    if let Some(seed) = &ask.seed_id {
        return Owner::UntendedSeed(seed.clone());
    }
    Owner::ClosedSession(ask.session_id.clone())
}

fn stranded(ask: &Ask) -> bool {
    ask.stranded == Some(true)
}

pub(crate) fn stranded_line(ask: &Ask) -> Option<&'static str> {
    stranded(ask).then_some(match ask.reply {
        None => "No agent will get this answer",
        Some(_) => "No agent will get a follow-up",
    })
}

#[derive(Clone, Copy)]
pub(crate) struct ToChief(bool);

fn to_chief(ask: &Ask, facts: &Facts) -> bool {
    stranded(ask) && crate::chief::of(facts).is_some()
}

fn waiting_tender<'a>(asked: &Asked<'a>, facts: &Facts) -> Option<Waiting<'a>> {
    let wait = crate::garden::model::open_wait(asked.seed?)?;
    let tender = wait.tender.as_ref()?;
    let blocked = wait.resume_blocked.as_deref().unwrap_or_default();
    let (answer, resumes) = if !blocked.is_empty() {
        (
            format!("Resume blocked: {blocked}. Your answer waits for it."),
            false,
        )
    } else {
        match facts.settings.get(TENDER_RESUME).map(String::as_str) {
            Some("off") => (
                "Seed mail does not resume it, so your answer waits in its seed's mailbox.".into(),
                false,
            ),
            _ => ("Your answer resumes it.".into(), true),
        }
    };
    Some(Waiting {
        tender,
        answer,
        resumes,
    })
}

fn from(
    ask: &Ask,
    holder: Option<&Session>,
    crew_member: Option<&str>,
    waiting: Option<&WaitTender>,
    harnesses: &[attn_protocol::Harness],
) -> String {
    if holder.is_some_and(|s| s.chief_of_staff == Some(true)) {
        return "Chief".into();
    }
    if let Some(member) = crew_member {
        let name = crew_display_name(member);
        return match holder {
            Some(_) => name,
            None => format!("{name} (between sessions)"),
        };
    }
    if let (None, Some(tender)) = (holder, waiting) {
        return format!(
            "{} · waiting",
            crate::desktop::agent_card::dormant_name(tender, harnesses)
        );
    }
    match (holder, &ask.seed_id) {
        (Some(session), _) => crate::sidebar::display_name(session, harnesses),
        (None, Some(seed)) => format!("waiting for {}", next_tender_of(seed, ask)),
        (None, None) => "Closed agent".into(),
    }
}

/// What the queue says under the subject of `ask`, which no agent is left to hold.
pub(crate) fn left_line(ask: &Ask) -> String {
    match ask.seed_title.as_deref().filter(|title| !title.is_empty()) {
        Some(seed) => format!("no agent · {seed}"),
        None => "no agent".to_owned(),
    }
}

fn next_tender_of(seed: &str, ask: &Ask) -> String {
    let title = ask.seed_title.as_deref().filter(|t| !t.is_empty());
    format!("the next tender of {}", title.unwrap_or(seed))
}

fn follow_up_notice(ask: &Ask, chief: bool, holder: Option<&str>, facts: &Facts) -> String {
    if chief {
        return "Follow-up sent to Chief".into();
    }
    let asked = Asked::of(ask, facts);
    let crew_member = asked.crew_member();
    if let Some(id) = holder {
        return match facts.sessions.iter().find(|s| s.id.as_str() == id) {
            Some(session) => format!(
                "Follow-up sent to {}",
                from(ask, Some(session), crew_member, None, &facts.harnesses)
            ),
            None => "Follow-up sent".into(),
        };
    }
    let waits_for = match (waiting_tender(&asked, facts), crew_member, &ask.seed_id) {
        (Some(waiting), _, _) if waiting.resumes => {
            let name = crate::desktop::agent_card::dormant_name(waiting.tender, &facts.harnesses);
            return format!("Follow-up resumes {name}");
        }
        (Some(waiting), _, _) => format!(
            "{} · waiting",
            crate::desktop::agent_card::dormant_name(waiting.tender, &facts.harnesses)
        ),
        (None, Some(member), _) => format!("{}'s next session", crew_display_name(member)),
        (None, None, Some(seed)) => next_tender_of(seed, ask),
        (None, None, None) => "its agent".into(),
    };
    format!("Follow-up waits for {waits_for}")
}

pub(crate) fn crew_display_name(id: &str) -> String {
    let id = id.trim();
    if id == CREW_DAEMON_ID {
        return id.into();
    }
    let mut chars = id.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

pub(crate) fn questions(ask: &Ask) -> impl Iterator<Item = &AskQuestion> {
    ask.parts.iter().filter_map(|p| p.question.as_ref())
}

pub(crate) fn default_of(ask: &Ask) -> Option<&AskDefault> {
    questions(ask).find_map(|q| q.default.as_ref())
}

pub(crate) fn available(facts: &Facts) -> bool {
    !facts.asks.is_empty() || crate::setting::on(&facts.settings, SETTING)
}

pub(crate) fn open_count(facts: &Facts, now_ms: i64) -> usize {
    Lists::of(facts, now_ms).live.len()
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Chip {
    pub ask: String,
    pub subject: String,
    pub more: usize,
    pub of_a_bot: bool,
}

/// The open asks that the header of the agent `session` stands for, oldest first: for a bot's chat
/// also those of its workers and its routines.
pub(crate) fn in_header<'a>(facts: &'a Facts, session: &Session) -> Vec<&'a Ask> {
    match crate::sidebar::bots::bot_for_session(facts, session) {
        Some(bot) => crate::sidebar::bots::asks_brought(facts, bot),
        None => of_session(facts, session),
    }
}

pub(crate) fn chip_of(facts: &Facts, session: &Session) -> Option<Chip> {
    let asks = in_header(facts, session);
    let first = asks.first()?;
    Some(Chip {
        ask: first.id.clone(),
        subject: inline::Line::plain(&first.subject),
        more: asks.len() - 1,
        of_a_bot: crate::sidebar::bots::bot_for_session(facts, session).is_some(),
    })
}

/// The oldest ask that the bot whose chat is `session` brings into the queue, which shows on its
/// card in the chat.
pub(crate) fn card_of_a_bot(state: &State, session: &attn_protocol::SessionID) -> Option<String> {
    let facts = &state.facts;
    let chat = facts.sessions.iter().find(|s| &s.id == session)?;
    queue::asks_since(facts, chat)?;
    let bot = crate::sidebar::bots::bot_for_session(facts, chat)?;
    let asks = crate::sidebar::bots::asks_brought(facts, bot);
    asks.first().map(|ask| ask.id.clone())
}

/// Shows the oldest open ask of the agent `session`, or the asks screen when it has none.
pub(crate) fn show_oldest(state: &mut State, session: &attn_protocol::SessionID, tx: &mut Tx) {
    let oldest = (state.facts.sessions.iter())
        .find(|s| &s.id == session)
        .and_then(|s| {
            of_session(&state.facts, s)
                .first()
                .map(|ask| ask.id.clone())
        });
    show(state, oldest.as_deref(), tx);
}

/// The mark of `agent`'s open asks in the row or pill `row_key`, whose press opens the oldest.
pub(crate) fn opener(
    row_key: &str,
    agent: &crate::sidebar::AgentRow,
    t: &attn_ui::Tokens,
) -> Option<rune::El> {
    let id = agent.id.clone();
    (agent.asks > 0).then(|| {
        attn_ui::blocks::asks_button(format!("{row_key}.ask"), agent.asks, t)
            .on_press(move |state: &mut State, tx: &mut Tx| show_oldest(state, &id, tx))
    })
}

pub(crate) struct OpenAsks<'a>(Vec<Asked<'a>>);

impl<'a> OpenAsks<'a> {
    pub(crate) fn of(facts: &'a Facts) -> OpenAsks<'a> {
        let mut open = Asked::all(facts.asks.iter().filter(|a| a.reply.is_none()), facts);
        open.sort_by(|a, b| a.ask.created_at.cmp(&b.ask.created_at));
        OpenAsks(open)
    }

    pub(crate) fn of_session(&self, session: &Session) -> impl Iterator<Item = &'a Ask> {
        (self.0.iter())
            .filter(|asked| asked.belongs_to(session))
            .map(|asked| asked.ask)
    }
}

pub(crate) fn of_session<'a>(facts: &'a Facts, session: &Session) -> Vec<&'a Ask> {
    OpenAsks::of(facts).of_session(session).collect()
}

impl Draft {
    pub(crate) fn answers(&self, ask: &Ask) -> Vec<AskAnswer> {
        let active = active_questions(ask, AnswerSource::Draft(Some(self)));
        questions(ask)
            .filter(|q| active.contains(q.key.as_str()))
            .filter_map(|q| {
                let stop = Stop::Question(q.key.clone());
                let files: Vec<String> = self.files_on(&stop).map(|f| f.id.clone()).collect();
                if !files.is_empty() {
                    return Some(AskAnswer {
                        key: q.key.clone(),
                        picked: Vec::new(),
                        attachments: Some(files),
                        ..AskAnswer::default()
                    });
                }
                let answer = self.answers.get(&q.key)?;
                let picked = &answer.picked;
                let other = answer.other.text.trim();
                let text = answer.text.text.trim();
                if picked.is_empty() && other.is_empty() && text.is_empty() {
                    return None;
                }
                let condition = answer
                    .condition
                    .as_ref()
                    .map(|c| c.text.trim())
                    .filter(|c| !c.is_empty() && !picked.is_empty());
                Some(AskAnswer {
                    key: q.key.clone(),
                    picked: picked.to_vec(),
                    other: (!other.is_empty()).then(|| other.to_owned()),
                    text: (!text.is_empty()).then(|| text.to_owned()),
                    condition: condition.map(str::to_owned),
                    attachments: None,
                    artifact: answer.taken().map(proposals::Proposal::seen),
                })
            })
            .collect()
    }

    pub(crate) fn files_on<'a>(&'a self, stop: &'a Stop) -> impl Iterator<Item = &'a File> {
        (self.files.iter().filter(move |at| at.stop == *stop)).map(|at| &at.file)
    }

    pub(crate) fn active_files<'a>(&'a self, ask: &'a Ask) -> Vec<&'a File> {
        let active = active_questions(ask, AnswerSource::Draft(Some(self)));
        self.files
            .iter()
            .filter(|at| match &at.stop {
                Stop::Note => true,
                Stop::Question(key) => active.contains(key.as_str()),
            })
            .map(|at| &at.file)
            .collect()
    }

    pub(crate) fn sendable(&self, ask: &Ask) -> bool {
        let active = active_questions(ask, AnswerSource::Draft(Some(self)));
        let invalid_number = questions(ask).any(|q| {
            active.contains(q.key.as_str())
                && Kind::of(q) == Kind::Number
                && self
                    .answers
                    .get(&q.key)
                    .is_some_and(|a| number_error(q, &a.text.text).is_some())
        });
        if invalid_number {
            return false;
        }
        let active_files = self.active_files(ask);
        let written = !self.answers(ask).is_empty()
            || !self.note.text.trim().is_empty()
            || !active_files.is_empty();
        written && active_files.iter().all(|f| f.failed().is_none())
    }
}

pub(crate) fn dismissible(ask: &Ask, draft: Option<&Draft>) -> bool {
    ask.reply.is_none()
        && questions(ask).next().is_none()
        && draft.is_none_or(|d| d.note.text.trim().is_empty() && d.files.is_empty())
}

pub(crate) fn dismissed(ask: &Ask) -> bool {
    ask.reply.as_ref().and_then(|r| r.dismissed) == Some(true)
}

pub(crate) fn recommended_plan(ask: &Ask, draft: Option<&Draft>) -> Vec<(String, Kind, String)> {
    let mut simulated: HashMap<String, (Vec<String>, bool)> = draft
        .map(|d| {
            d.answers
                .iter()
                .map(|(k, a)| {
                    (
                        k.clone(),
                        (a.picked.clone(), !a.other.text.trim().is_empty()),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let mut active: HashSet<&str> = HashSet::new();
    let mut plan = Vec::new();
    for q in questions(ask) {
        let is_active = q.when.as_deref().is_none_or(|conds| {
            conds.iter().all(|cond| {
                active.contains(cond.key.as_str())
                    && simulated.get(&cond.key).is_some_and(|(picked, has_other)| {
                        when_matches_values(cond, picked, *has_other)
                    })
            })
        });
        if !is_active {
            continue;
        }
        active.insert(q.key.as_str());
        let Some(rec) = q.recommended.as_ref().filter(|r| !r.is_empty()) else {
            continue;
        };
        let kind = Kind::of(q);
        match kind {
            Kind::One | Kind::Any => {
                simulated.insert(q.key.clone(), (vec![rec.clone()], false));
                plan.push((q.key.clone(), kind, rec.clone()));
            }
            Kind::Text | Kind::Number => {
                plan.push((q.key.clone(), kind, rec.clone()));
            }
            Kind::File | Kind::Unknown => {}
        }
    }
    plan
}

pub(crate) fn next_change(state: &State, now_ms: i64) -> Option<i64> {
    let lists = Lists::of(&state.facts, now_ms);
    let wakes: Vec<i64> = lists
        .snoozed
        .iter()
        .filter_map(|item| item.snoozed_until.and_then(queue::epoch_ms))
        .collect();
    let ages: Vec<i64> = if let Some((ask, _)) = tile::on_screen(state) {
        std::iter::once(age_from(ask))
            .chain(amended_ats(ask))
            .filter_map(|at| queue::next_age_change(Some(at), now_ms))
            .collect()
    } else if is_open(state) {
        lists
            .shown(state.window.asks.show_replied)
            .iter()
            .flat_map(|item| std::iter::once(age_from(item.ask)).chain(amended_ats(item.ask)))
            .filter_map(|at| queue::next_age_change(Some(at), now_ms))
            .collect()
    } else {
        Vec::new()
    };
    let drawn = state.scripts.asks_named();
    let drawn_ages = (drawn.iter())
        .filter_map(|id| state.facts.ask(id))
        .flat_map(amended_ats)
        .filter_map(|at| queue::next_age_change(Some(at), now_ms));
    wakes.into_iter().chain(ages).chain(drawn_ages).min()
}

fn amended_ats(ask: &Ask) -> impl Iterator<Item = &str> {
    ask.parts.iter().filter_map(|p| p.amended_at.as_deref())
}

pub(crate) fn age_from(ask: &Ask) -> &str {
    ask.reply
        .as_ref()
        .map_or(ask.created_at.as_str(), |r| r.answered_at.as_str())
}

impl State {
    fn asks_items(&self) -> Vec<Item<'_>> {
        Lists::of(&self.facts, self.window.now_ms).shown(self.window.asks.show_replied)
    }

    pub(crate) fn shown_ask(&self) -> Option<(String, bool)> {
        if let Some((ask, _)) = tile::on_screen(self) {
            return Some((ask.id.clone(), ask.reply.is_some()));
        }
        let items = self.asks_items();
        let picked = self.window.asks.selected.as_deref();
        items
            .iter()
            .find(|i| Some(i.ask.id.as_str()) == picked)
            .or(items.iter().find(|i| i.ask.reply.is_none()))
            .map(|i| (i.ask.id.clone(), i.ask.reply.is_some()))
    }

    fn draft(&mut self, ask: &str) -> &mut Draft {
        self.window.asks.drafts.entry(ask.to_owned()).or_default()
    }

    pub(crate) fn answer(&mut self, ask: &str, question: &str) -> &mut Answer {
        self.draft(ask)
            .answers
            .entry(question.to_owned())
            .or_default()
    }

    pub(crate) fn note(&mut self, ask: &str) -> &mut LongText {
        &mut self.draft(ask).note
    }
}

pub(crate) fn is_open(state: &State) -> bool {
    state.window.layer() == Some(Layer::Asks)
}

/// Whether the dialog or a tile shows an ask.
pub(crate) fn on_screen(state: &State) -> bool {
    is_open(state) || tile::on_screen(state).is_some()
}

/// Whether the dialog, or a tile with the same ask, has the fields of `ask` that a module screen
/// draws too.
fn stands_over_part(state: &State, ask: &str) -> bool {
    is_open(state) || tile::on_screen(state).is_some_and(|(shown, _)| shown.id == ask)
}

pub(crate) fn toggle(state: &mut State, tx: &mut Tx) {
    if is_open(state) {
        close(state, tx);
    } else {
        show(state, None, tx);
    }
}

fn on_screen_ask(state: &State) -> Option<String> {
    let on_screen = state.window.on_screen(&state.facts)?;
    let session = state.facts.sessions.iter().find(|s| s.id == on_screen)?;
    let asks = of_session(&state.facts, session);
    let selected = state.window.asks.selected.as_deref();
    asks.iter()
        .find(|a| Some(a.id.as_str()) == selected)
        .or(asks.first())
        .map(|a| a.id.clone())
}

/// Shows `ask`, or without one the Asks panel. An open question that a bot brought shows on its
/// card in the bot's chat, one of an agent in its tile where the queue holds asks, and any other
/// ask in the panel.
pub(crate) fn show(state: &mut State, ask: Option<&str>, tx: &mut Tx) {
    if let Some(ask) = ask {
        let chat = crate::sidebar::bots::chat_that_brought(&state.facts, ask).map(str::to_owned);
        if let Some(chat) = chat {
            return crate::chat::question::open(state, &chat, ask, tx);
        }
        if let Some(session) = tile::host(state, ask) {
            return tile::show(state, &session, ask, tx);
        }
    }
    show_in_panel(state, ask, tx);
    state.window.asks.from_queue = ask
        .filter(|ask| is_a_place(&state.facts, ask))
        .map(str::to_owned);
}

/// Whether `ask` has a place of its own in the queue, with no agent left to hold it.
fn is_a_place(facts: &Facts, ask: &str) -> bool {
    queue::holds_asks(facts)
        && (facts.asks.iter())
            .find(|a| a.id == ask && a.reply.is_none())
            .is_some_and(|ask| Item::of(ask, facts).holder.is_none())
}

pub(crate) fn show_in_panel(state: &mut State, ask: Option<&str>, tx: &mut Tx) {
    let ask = ask.map(str::to_owned).or_else(|| on_screen_ask(state));
    if state.window.tile.is_some() {
        return crate::desktop::open_main_then(state, move |state, tx| {
            show_in_panel(state, ask.as_deref(), tx)
        });
    }
    state
        .window
        .open_layer_with(Layer::Asks, crate::focus::FocusReturn::Blur);
    state.tick(tx);
    if let Some(ask) = ask {
        let closed = (state.facts.asks.iter()).any(|a| a.id == ask && a.reply.is_some());
        state.window.asks.show_replied |= closed && queue::holds_asks(&state.facts);
        state.window.asks.selected = Some(ask);
    }
    sync_store(state, tx);
    focus_active(state, tx);
}

pub(crate) fn close(state: &mut State, tx: &mut Tx) {
    panel::let_keys_go(state);
    state.window.asks.focused_on = None;
    state.window.asks.from_queue = None;
    let closed = crate::focus::close_layer(state, Layer::Asks, tx);
    if !closed {
        tx.blur();
        state.window.focus_inline_if_empty(tx);
    }
    panel::follow_drawn(state, tx);
    crate::garden::follow(state, tx);
}

/// Whether the person has answered something in `ask`, or been at one of its controls.
pub(crate) fn is_begun(state: &State, ask: &str) -> bool {
    (state.window.asks.drafts.get(ask))
        .is_some_and(|draft| draft.active.is_some() || !draft.form().is_null())
}

/// Gives the keyboard to the text of the ask, whose keys scroll it, and then to `control` if the
/// ask shows all of it without a scroll and nothing else took the keyboard meanwhile.
fn focus_from_the_top(control: Option<String>, ring: bool, tx: &mut Tx) {
    tx.focus_when_shown(view::ASK_VIEW, false);
    let Some(control) = control else {
        return;
    };
    tx.elements_alone(move |_, tx| {
        let scrolled = Rc::new(Cell::new(0.0));
        let read = scrolled.clone();
        tx.scrolled_to(view::ASK_VIEW, move |at, _| {
            read.set(at.map_or(0.0, |at| at.offset[1]));
        });
        tx.elements_alone(move |elements, tx| {
            let still_has_it = (elements.iter())
                .any(|e| !e.exiting && e.focused && e.key.as_deref() == Some(view::ASK_VIEW));
            if still_has_it && shows_all_of(&control, elements, scrolled.get()) {
                tx.focus(control, ring);
            }
        });
    });
}

/// Whether `control` stands between the top and the bottom of the ask's view, `scrolled` points
/// down, once whatever moves on screen has come to rest.
fn shows_all_of(control: &str, elements: &[rune::ElementInfo], scrolled: f32) -> bool {
    let laid = |key: &str| {
        let drawn = (elements.iter()).find(|e| !e.exiting && e.key.as_deref() == Some(key))?;
        let [_, top, _, height] = drawn.target;
        Some((top, top + height))
    };
    (laid(view::ASK_VIEW).zip(laid(control))).is_some_and(|(view, control)| {
        control.0 - scrolled >= view.0 && control.1 - scrolled <= view.1
    })
}

/// Gives the keyboard to the ask on screen: to what the person was at in it, or, in one they have
/// not begun, to its first question without leaving the top.
pub(crate) fn focus_active(state: &mut State, tx: &mut Tx) {
    let in_dialog = is_open(state);
    if !in_dialog && !tile::has_keyboard(state) {
        return;
    }
    let shown = state.shown_ask();
    state.window.asks.focused_on = shown;
    state.window.asks.quotable = None;
    if panel::let_keys_go(state) {
        crate::follow_terminals(state, tx);
    }
    if in_dialog && !state.window.ephemeral.focus.is_top_layer(Layer::Asks) {
        return;
    }
    let ring = tx.by_keys() || tx.focus_visible();
    let Some((shown, _)) = state.shown_ask() else {
        return tx.focus_and_reveal(SHEET, ring);
    };
    let control = shown_open(state)
        .filter(|ask| in_dialog || questions(ask).next().is_some())
        .map(|ask| input_of(state, &ask, &active(state, &ask)));
    match control {
        Some(control) if is_begun(state, &shown) => tx.focus_when_shown_and_reveal(control, ring),
        control => focus_from_the_top(control, ring, tx),
    }
}

fn sync_store(state: &mut State, tx: &mut Tx) -> bool {
    follow_drafts(state);
    let listed: Vec<String> = state.facts.asks.iter().map(|a| a.id.clone()).collect();
    state
        .window
        .asks
        .follow_ups
        .retain(|id, _| listed.contains(id));
    let held = state.facts.held_terminals.clone();
    let shown_before = on_screen(state)
        .then(|| state.shown_ask().map(|(id, _)| id))
        .flatten();
    let panel_has_keys = state.window.ephemeral.focus.asks_terminal()
        || state.window.ephemeral.focus.asks_scripted().is_some();
    let kept =
        state
            .window
            .asks
            .panels
            .keep(&listed, &held, shown_before.as_deref(), panel_has_keys);
    for session in kept.unregister {
        let _ = state.daemon.send(&attn_protocol::UnregisterMessage {
            id: session,
            ..attn_protocol::UnregisterMessage::new()
        });
    }
    motion::sync(state, tx);
    panel::follow_drawn(state, tx);
    if !is_open(state) {
        tile::follow(state, tx);
        if on_screen(state) {
            crate::garden::follow(state, tx);
        }
        return kept.left_terminal;
    }
    if let Some((was, false)) = &state.window.asks.focused_on
        && state.window.asks.selected.as_ref() == Some(was)
        && state
            .facts
            .asks
            .iter()
            .any(|a| &a.id == was && a.reply.is_some())
    {
        state.window.asks.selected = None;
    }
    let shown = state.shown_ask();
    state.window.asks.selected = shown.as_ref().map(|(id, _)| id.clone());
    crate::garden::follow(state, tx);
    kept.left_terminal
}

pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    let left_terminal = sync_store(state, tx);
    if !is_open(state) {
        if left_terminal {
            focus_active(state, tx);
        }
        return;
    }
    let shown = state.shown_ask();
    if shown == state.window.asks.focused_on && !left_terminal {
        return;
    }
    if let Some((ask, _)) = &state.window.asks.focused_on
        && shown.as_ref().is_none_or(|(id, _)| id != ask)
    {
        state.window.asks.error = None;
    }
    focus_active(state, tx);
}

pub(crate) fn step(state: &mut State, by: isize, tx: &mut Tx) {
    if !is_open(state)
        && let Some(session) = tile::session(state).cloned()
    {
        return tile::step(state, &session, by, tx);
    }
    let items = state.asks_items();
    let at = state
        .shown_ask()
        .and_then(|(shown, _)| items.iter().position(|i| i.ask.id == shown))
        .map_or(-1, |at| at as isize);
    let Some(next) = usize::try_from(at + by).ok().and_then(|n| items.get(n)) else {
        return;
    };
    let next = next.ask.id.clone();
    state.window.asks.selected = Some(next);
    sync_store(state, tx);
    focus_active(state, tx);
}

fn choose(state: &mut State, ask: &str, question: &str, kind: Kind, label: &str, tx: &mut Tx) {
    if !is_open(state) {
        turning::rests_in_place(tx);
    }
    activate(state, ask, Stop::Question(question.to_owned()));
    state.draft(ask).sends_after_upload = None;
    let answer = state.answer(ask, question);
    match kind {
        Kind::One => {
            answer.replace_picks(kind, vec![label.to_owned()]);
            answer.other = LongText::default();
        }
        Kind::Any => {
            let mut picked = answer.picked.clone();
            if let Some(at) = picked.iter().position(|p| p == label) {
                picked.remove(at);
            } else {
                picked.push(label.to_owned());
            }
            answer.replace_picks(kind, picked);
        }
        Kind::Text | Kind::File | Kind::Number | Kind::Unknown => {}
    }
    answer.changed_by_person();
}

pub(crate) fn other_edited(state: &mut State, ask: &str, question: &str, kind: Kind) {
    state.draft(ask).sends_after_upload = None;
    let answer = state.answer(ask, question);
    if kind == Kind::One {
        answer.replace_picks(kind, Vec::new());
    }
    answer.changed_by_person();
}

pub(crate) fn add_condition(
    state: &mut State,
    ask: &str,
    question: &str,
    field: &str,
    tx: &mut Tx,
) {
    state
        .answer(ask, question)
        .condition
        .get_or_insert_with(LongText::default);
    activate(state, ask, Stop::Question(question.to_owned()));
    let ring = tx.by_keys() || tx.focus_visible();
    tx.focus_and_reveal(field, ring);
}

pub(crate) fn accept_recommended(state: &mut State, ask: &str) {
    let Some(found) = state.facts.asks.iter().find(|a| a.id == ask).cloned() else {
        return;
    };
    let plan = recommended_plan(&found, state.window.asks.drafts.get(ask));
    if found.reply.is_some() || plan.len() < 2 || state.window.asks.sending.is_some() {
        return;
    }
    for (key, kind, value) in plan {
        let answer = state.answer(ask, &key);
        match kind {
            Kind::Text | Kind::Number => {
                answer.text = rewritten(&answer.text, value);
                answer.replace_picks(kind, Vec::new());
                answer.other = LongText::default();
            }
            Kind::One | Kind::Any => {
                answer.replace_picks(kind, vec![value]);
                answer.other = LongText::default();
                answer.text = LongText::default();
            }
            Kind::File | Kind::Unknown => {}
        }
        answer.changed_by_person();
    }
}

pub(crate) fn send(state: &mut State, tx: &mut Tx) {
    match state.shown_ask() {
        Some((id, false)) => send_shown(state, &id, tx),
        Some((id, true)) => send_follow_up(state, id, tx),
        None => {}
    }
}

/// Sends the answer in the draft of the open `ask`, or dismisses an ask that asks nothing.
fn send_shown(state: &mut State, id: &str, tx: &mut Tx) {
    let Some(ask) = state.facts.asks.iter().find(|a| a.id == id) else {
        return;
    };
    if dismissible(ask, state.window.asks.drafts.get(id)) {
        return dismiss_ask(state, id.to_owned(), tx);
    }
    let to_chief = ToChief(to_chief(ask, &state.facts));
    send_ask(state, id.to_owned(), to_chief, tx)
}

/// Opens the `n`th command of `ask` in a terminal beside it in the Asks panel.
fn run_command(state: &mut State, ask: &str, n: usize, tx: &mut Tx) {
    if state.window.tile.is_some() {
        let ask = ask.to_owned();
        return crate::desktop::open_main_then(state, move |state, tx| {
            run_command(state, &ask, n, tx)
        });
    }
    if !on_screen(state) || state.shown_ask().is_none_or(|(shown, _)| shown != ask) {
        show_in_panel(state, Some(ask), tx);
    }
    panel::open_command(state, ask, n, tx);
}

fn dismiss_ask(state: &mut State, id: String, tx: &mut Tx) {
    if state.window.asks.sending.is_some() || tx.key_repeat() {
        return;
    }
    let after = After::of(state, &id);
    let request = start_sending(state, &id);
    let message = AskDismissMessage {
        request_id: request.clone(),
        ask_id: id.clone(),
        ..AskDismissMessage::new()
    };
    state.ask_as(
        request.clone(),
        &message,
        move |state, answer, tx| {
            end_send(state, &request);
            match answer.outcome() {
                Ok(_) => leave_closed(state, &id, after, tx),
                Err(why) => state.window.asks.error = Some((id, why)),
            }
        },
        tx,
    );
}

/// Where the user goes once an answer lands, as it stood when the answer went out.
struct After {
    in_dialog: Option<String>,
    turns: Vec<Turn>,
}

impl After {
    fn of(state: &State, id: &str) -> After {
        After {
            in_dialog: next_open(state, id),
            turns: state.window.queue_turns.clone(),
        }
    }
}

fn next_open(state: &State, id: &str) -> Option<String> {
    let lists = Lists::of(&state.facts, state.window.now_ms);
    let section = if lists.snoozed.iter().any(|i| i.ask.id == id) {
        lists.snoozed
    } else {
        lists.live
    };
    let at = section.iter().position(|i| i.ask.id == id).unwrap_or(0);
    section
        .get(at + 1)
        .or(at.checked_sub(1).and_then(|before| section.get(before)))
        .map(|i| i.ask.id.clone())
}

fn leave_closed(state: &mut State, id: &str, after: After, tx: &mut Tx) {
    took(state, id);
    if is_open(state) && state.window.asks.from_queue.as_deref() == Some(id) {
        close(state, tx);
        return crate::sidebar::go_on_from(state, &Entry::Ask(id.to_owned()), &after.turns, tx);
    }
    if state.shown_ask().is_none_or(|(shown, _)| shown != id) {
        return;
    }
    if tile::on_screen(state).is_some()
        && let Some(session) = tile::session(state).cloned()
    {
        tile::go_on(state, &session, id, &after.turns, tx);
    } else {
        state.window.asks.selected = after.in_dialog;
        follow(state, tx);
    }
}

fn send_ask(state: &mut State, id: String, ToChief(chief): ToChief, tx: &mut Tx) {
    if state.window.asks.sending.is_some() {
        return;
    }
    let Some(ask) = state.facts.asks.iter().find(|a| a.id == id).cloned() else {
        return;
    };
    let draft = state.draft(&id);
    if !draft.sendable(&ask) {
        return;
    }
    if draft.active_files(&ask).into_iter().any(File::uploading) {
        draft.sends_after_upload = Some(ToChief(chief));
        state.window.asks.error = None;
        return;
    }
    draft.sends_after_upload = None;
    let answers = draft.answers(&ask);
    let note = draft.note.text.trim().to_owned();
    let attachments: Vec<String> = draft.files_on(&Stop::Note).map(|f| f.id.clone()).collect();
    let artifacts_seen = Some(panel::seen_artifacts(state, &id)).filter(|seen| !seen.is_empty());
    let fingerprint = serde_json::json!({
        "answers": &answers,
        "note": (!note.is_empty()).then_some(&note),
        "attachments": (!attachments.is_empty()).then_some(&attachments),
        "to_chief": chief,
        "artifacts_seen": &artifacts_seen,
    });
    let answer_id = {
        let draft = state.draft(&id);
        match &draft.answer_submission {
            Some(existing) if existing.fingerprint == fingerprint => existing.id.clone(),
            _ => {
                let id = uuid::Uuid::new_v4().to_string();
                draft.answer_submission = Some(AnswerSubmission {
                    id: id.clone(),
                    fingerprint,
                });
                id
            }
        }
    };
    let after = After::of(state, &id);
    let request = start_sending(state, &id);
    let message = AskAnswerMessage {
        request_id: request.clone(),
        ask_id: id.clone(),
        answer_id: Some(answer_id.clone()),
        answers,
        note: (!note.is_empty()).then_some(note),
        attachments: (!attachments.is_empty()).then_some(attachments),
        to_chief: chief.then_some(true),
        artifacts_seen,
        ..AskAnswerMessage::new()
    };
    state.ask_as(
        request.clone(),
        &message,
        move |state, answer, tx| {
            end_send(state, &request);
            match answer.outcome() {
                Ok(_) => {
                    if let Some(draft) = state.window.asks.drafts.get_mut(&ask.id)
                        && draft
                            .answer_submission
                            .as_ref()
                            .is_some_and(|s| s.id == answer_id)
                    {
                        draft.answer_submission = None;
                        draft.taken = true;
                    }
                    leave_closed(state, &ask.id, after, tx);
                }
                Err(why) => state.window.asks.error = Some((ask.id.clone(), why)),
            }
        },
        tx,
    );
}

fn uploaded(state: &mut State, ask_id: &str, tx: &mut Tx) {
    let Some(ask) = state.facts.asks.iter().find(|a| a.id == ask_id).cloned() else {
        return;
    };
    let Some(draft) = state.window.asks.drafts.get_mut(ask_id) else {
        return;
    };
    if draft.active_files(&ask).into_iter().any(File::uploading) {
        return;
    }
    let Some(to_chief) = draft.sends_after_upload.take() else {
        return;
    };
    if draft
        .active_files(&ask)
        .into_iter()
        .all(|f| f.failed().is_none())
    {
        send_ask(state, ask_id.to_owned(), to_chief, tx);
    }
}

pub(crate) fn follow_up(state: &mut State, tx: &mut Tx) {
    let Some((id, true)) = state.shown_ask() else {
        return;
    };
    state.window.asks.follow_ups.entry(id).or_default();
    let ring = tx.by_keys() || tx.focus_visible();
    tx.focus_and_reveal(view::FOLLOW_UP, ring);
}

pub(crate) fn follow_up_edit<'a>(state: &'a mut State, ask: &str) -> &'a mut LongText {
    &mut state
        .window
        .asks
        .follow_ups
        .entry(ask.to_owned())
        .or_default()
        .edit
}

fn send_follow_up(state: &mut State, id: String, tx: &mut Tx) {
    if state.window.asks.sending.is_some() {
        return;
    }
    let Some(ask) = state.facts.asks.iter().find(|a| a.id == id).cloned() else {
        return;
    };
    let chief = to_chief(&ask, &state.facts);
    let Some(draft) = state.window.asks.follow_ups.get_mut(&id) else {
        return;
    };
    let text = draft.edit.text.trim();
    if text.is_empty() {
        return;
    }
    let submission = draft.submission.get_or_insert_with(AskFollowUpMessage::new);
    if submission.text != text || submission.to_chief.unwrap_or(false) != chief {
        submission.follow_up_id = Some(uuid::Uuid::new_v4().to_string());
        submission.ask_id = id.clone();
        submission.text = text.to_owned();
        submission.to_chief = chief.then_some(true);
    }
    let mut message = submission.clone();
    let request = start_sending(state, &id);
    message.request_id = request.clone();
    let follow_up_id = message.follow_up_id.clone();
    state.ask_as(
        request.clone(),
        &message,
        move |state, answer, tx| {
            end_send(state, &request);
            let Some(draft) = state.window.asks.follow_ups.get_mut(&id) else {
                return;
            };
            let Some(sent) = draft
                .submission
                .as_ref()
                .filter(|sent| sent.follow_up_id == follow_up_id)
            else {
                return;
            };
            match answer.outcome() {
                Ok(reply) => {
                    let close = draft.edit.text.trim() == sent.text;
                    draft.submission = None;
                    if state
                        .window
                        .asks
                        .sending
                        .as_ref()
                        .is_some_and(|s| s.ask == id)
                    {
                        state.window.asks.sending = None;
                    }
                    took(state, &id);
                    let holder = reply.body["holder"].as_str();
                    let notice = follow_up_notice(&ask, chief, holder, &state.facts);
                    if close {
                        state.window.asks.follow_ups.remove(&id);
                        if on_screen(state) {
                            tx.focus_and_reveal(SHEET, tx.by_keys() || tx.focus_visible());
                        }
                    }
                    state.window.notify(notice, tx);
                }
                Err(why) => state.window.asks.error = Some((id, why)),
            }
        },
        tx,
    );
}

pub(crate) fn open_agent(state: &mut State, session: &attn_protocol::SessionID, tx: &mut Tx) {
    if is_open(state) {
        close(state, tx);
    }
    tile::show_agent(state, session, tx);
}

pub(crate) fn toggle_snooze(state: &mut State, tx: &mut Tx) {
    let Some((id, _)) = state.shown_ask() else {
        return;
    };
    let Some(ask) = state.facts.asks.iter().find(|a| a.id == id) else {
        return;
    };
    let Item { holder, from, .. } = Item::of(ask, &state.facts);
    let Some(holder) = holder
        .filter(|s| !crate::outpost::offline(s, &state.facts))
        .cloned()
    else {
        return;
    };
    if queue::is_snoozed(holder.turn_snoozed_until.as_deref(), state.window.now_ms) {
        crate::sidebar::wake(state, &holder.id);
        return;
    }
    crate::sidebar::snooze::open(state, &holder.id, from, Some(view::SNOOZE.into()), tx);
}

pub(crate) fn copy(state: &mut State, tx: &mut Tx) {
    let Some((id, _)) = state.shown_ask() else {
        return;
    };
    let Some(ask) = state.facts.asks.iter().find(|a| a.id == id) else {
        return;
    };
    let from = Item::of(ask, &state.facts).from;
    tx.copy(markdown(state, ask, &from));
}

struct Opening<'a> {
    subject: Option<&'a str>,
    first: Option<&'a str>,
}

impl<'a> Opening<'a> {
    fn prose(&self, at: usize, part: &'a AskPart) -> Option<&'a str> {
        if at == 0 {
            self.first
        } else {
            part.markdown.as_deref()
        }
    }
}

fn opening<'a>(state: &State, ask: &'a Ask) -> Opening<'a> {
    let mut shown = Opening {
        subject: Some(&ask.subject),
        first: ask.parts.first().and_then(|part| part.markdown.as_deref()),
    };
    if let Some(body) = shown.first
        && let Some(Block::Heading(1, title)) = parse_cached(body).first()
        && !title.text.trim().is_empty()
    {
        let subject = inline::Line::of(&ask.subject, &state.readings.ids);
        let named = crate::markdown::ids::links(&state.readings.ids, &title.text);
        let mut targets: HashSet<&str> =
            title.links.iter().map(|(_, _, url)| url.as_str()).collect();
        for (at, href) in &named {
            let marked = title.spans.iter().any(|(start, end, style)| {
                matches!(style, Style::Code | Style::Link | Style::Math)
                    && at.start < *end as usize
                    && (*start as usize) < at.end
            });
            if !marked {
                targets.insert(href);
            }
        }
        if subject.links().all(|(_, href)| targets.contains(href)) {
            shown.subject = None;
        } else if targets.is_empty()
            && let Some((_, heading)) = Parser::new_ext(body, crate::markdown::anchors::OPTIONS)
                .into_offset_iter()
                .next()
        {
            let rest = body[heading.end..].trim_start_matches(['\r', '\n']);
            shown.first = (!rest.is_empty()).then_some(rest);
        }
    }
    shown
}

fn markdown(state: &State, ask: &Ask, from: &str) -> String {
    let mut blocks = Vec::new();
    let opening = opening(state, ask);
    if let Some(subject) = opening.subject {
        blocks.push(format!("# {subject}"));
    }
    let mut question_index = 0usize;
    for (at, part) in ask.parts.iter().enumerate() {
        match (&part.question, opening.prose(at, part)) {
            (Some(question), _) => {
                question_index += 1;
                blocks.push(question_block(question_index, question, &ask.created_at));
            }
            (None, Some(prose)) => blocks.push(match &part.amended_at {
                Some(at) => format!("Updated {at}:\n\n{}", prose.trim_end()),
                None => prose.to_owned(),
            }),
            (None, None) => {}
        }
    }
    blocks.push(format!("Ask {} from {from}", ask.id));
    blocks.join("\n\n") + "\n"
}

fn question_block(index: usize, question: &AskQuestion, opened_at: &str) -> String {
    let base_opener = match Kind::of(question) {
        Kind::One => ":::question".to_owned(),
        Kind::Any => ":::question-multi".to_owned(),
        Kind::Text => ":::question-text".to_owned(),
        Kind::File => ":::question-file".to_owned(),
        Kind::Number => {
            if question.number.as_ref().and_then(|n| n.integer) == Some(true) {
                ":::question-int".to_owned()
            } else {
                ":::question-number".to_owned()
            }
        }
        Kind::Unknown => format!(":::question-{}", question.kind),
    };
    let opener = if question.key == format!("q{index}") {
        base_opener
    } else {
        format!("{base_opener} {}", question.key)
    };
    let mut lines = vec![opener, question.prompt.clone()];
    lines.extend(question.context.clone().filter(|c| !c.is_empty()));
    lines.extend(question.when.iter().flatten().map(|w| {
        let op = if w.op == attn_protocol::AskWhenOp::Neq {
            "!="
        } else {
            "="
        };
        format!("When: {} {op} {}", w.key, w.value)
    }));
    lines.extend(question.choices.iter().map(|c| match &c.description {
        Some(d) if !d.is_empty() => format!("- [ ] {} — {d}", c.label),
        _ => format!("- [ ] {}", c.label),
    }));
    if let Some(spec) = &question.number {
        if let Some(min) = spec.min {
            lines.push(format!("Min: {}", format_number(min)));
        }
        if let Some(max) = spec.max {
            lines.push(format!("Max: {}", format_number(max)));
        }
    }
    lines.extend(
        question
            .recommended
            .as_ref()
            .filter(|r| !r.is_empty())
            .map(|r| format!("Recommended: {r}")),
    );
    lines.extend(question.default.as_ref().and_then(|d| {
        let waited = queue::epoch_ms(&d.due_at)? - queue::epoch_ms(opened_at)?;
        Some(format!("Default: {} after {}", d.choice, duration(waited)))
    }));
    lines.push(":::".to_owned());
    lines.join("\n")
}

fn duration(waited_ms: i64) -> String {
    let seconds = (waited_ms + 500) / 1000;
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let mut out = String::new();
    for (n, unit) in [(h, "h"), (m, "m"), (s, "s")] {
        if n > 0 {
            out.push_str(&format!("{n}{unit}"));
        }
    }
    if out.is_empty() { "0s".into() } else { out }
}
