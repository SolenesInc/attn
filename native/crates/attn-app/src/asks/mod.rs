pub(crate) mod artifacts;
pub(crate) mod attach;
pub(crate) mod commands;
pub(crate) mod comments;
pub(crate) mod inline;
mod mentions;
pub(crate) mod motion;
pub(crate) mod panel;
pub(crate) mod proposals;
mod saving;
mod view;

use std::collections::{BTreeMap, HashMap, HashSet};

use attn_client::Facts;
use attn_protocol::{
    Ask, AskAnswer, AskAnswerMessage, AskDefault, AskFollowUpMessage, AskQuestion, AskWhen,
    Session, WaitTender,
};
use rune::{TextEdit, Tx};

use crate::State;
use crate::shell::Layer;
use crate::sidebar::queue;

pub(crate) use saving::{PAUSE, poll as save_drafts};
pub(crate) use view::{
    ChipLevel, chip, chip_widths, document, follow_href, marker, open_command_key, panel_key,
    preview, sheet, title_button,
};

pub(crate) const SETTING: &str = "asks_enabled";
pub(crate) const SHEET: &str = "asks.sheet";
const CREW_DAEMON_ID: &str = "attn";
const TENDER_RESUME: &str = "garden.tender_resume";

/// The closed agent that tends an ask's waiting seed, and what an answer does for it.
pub(crate) struct Waiting<'a> {
    pub tender: &'a WaitTender,
    pub answer: String,
    pub resumes: bool,
}

/// The sheet's own state: which ask it shows, what the person has written in each, and the
/// send in flight.
#[derive(Default)]
pub struct Asks {
    /// The ask the sheet shows, kept while it is closed; the first of its list while none is
    /// picked or the one picked is gone.
    pub(crate) selected: Option<String>,
    pub(crate) show_replied: bool,
    /// The footer lists the sheet's keys, which it otherwise leaves behind its Keys button.
    pub(crate) keys_shown: bool,
    /// The ask whose "Follows …" line is unfolded to show the earlier answer.
    pub(crate) follows_open: Option<String>,
    pub(crate) drafts: HashMap<String, Draft>,
    /// The follow-ups being written to replied asks, each kept while its ask stays listed.
    pub(crate) follow_ups: HashMap<String, FollowUp>,
    pub(crate) sending: Option<Sending>,
    /// Files are dragged over the sheet.
    pub(crate) dropping: bool,
    /// Files are dragged over the drop zone of the file question with this key.
    pub(crate) dropping_on: Option<String>,
    /// Why the daemon refused the answer to an ask, shown under that ask.
    pub(crate) error: Option<(String, String)>,
    /// The ask, and whether it was replied, that the keyboard last moved into.
    focused_on: Option<(String, bool)>,
    /// The keyboard moves into the sheet at the next follow, whatever it shows.
    take_keyboard: bool,
    mentions: Option<mentions::Mentions>,
    /// The first text of the selection in the ask, by its key path, once no press is still making
    /// the selection: the Quote button floats over it.
    pub(crate) quotable: Option<String>,
    pub(crate) motion: motion::Motion,
    /// The panel beside each ask, with the seeds and files opened from it.
    pub(crate) panels: panel::Panels,
    /// The versions of the artifacts the panels show, as the app's daemon tells them.
    pub(crate) feeds: artifacts::Feeds,
}

#[derive(Default)]
pub(crate) struct FollowUp {
    edit: TextEdit,
    submission: Option<AskFollowUpMessage>,
}

/// An answer or follow-up that left for the daemon and has no reply yet: the ask, the request
/// that carries it, and when Send comes back without one, set at the first poll after it left.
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

const UNANSWERED: &str =
    "The daemon has not answered yet and may still take this. Send again to retry.";

/// Brings Send back once the daemon has left the send in flight unanswered past
/// `UNANSWERED_SECONDS`, and says so under its ask. True when it gave up.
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

/// Starts a send of `ask` and gives the id of the request to carry it.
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

/// Ends the send that `request` carried, unless Send already came back without its reply.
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

/// The daemon took what was sent to `ask`: a message that it had not answered goes.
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
    pub note: TextEdit,
    /// The person opened the note or put the keyboard in it, so it shows though it holds nothing.
    pub note_opened: bool,
    /// The stop ⇥, the number keys and clicks last made active; the ask's first unanswered
    /// choice question until then.
    pub active: Option<Stop>,
    pub files: Vec<attach::File>,
    /// Send was pressed while a file still uploaded: the answer goes once every file is up, to
    /// the Chief when the press was Send to Chief.
    pub sends_after_upload: Option<ToChief>,
    generation: i64,
    saved: saving::Held,
    /// Why the daemon refused a save, until it takes one: a pending save or a missing reply
    /// leaves it.
    refusal: Option<String>,
    /// What was written, and when it is saved unless it changes before then.
    pending: Option<(serde_json::Value, f64)>,
}

/// Where ⇥ stops in an open ask, in order: each question, then the note.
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

/// Every question in `ask` whose `when` conditions hold in document order under `source`.
/// An unanswered or inactive target makes both `eq` and `neq` false, cascading hide automatically.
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
    match cond.op.as_str() {
        "eq" => hit,
        "neq" => !hit,
        _ => false,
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

/// The stop the number keys act on in `ask`: the one last made active (while still visible), else
/// its first visible choice question with no pick, else its first visible choice question, else
/// its first stop.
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

/// Files dropped on the sheet, outside a file question's drop zone, attach where
/// attach_target says.
pub(crate) fn drop_on_sheet(state: &mut State, paths: &[std::path::PathBuf], tx: &mut Tx) {
    if let Some(ask) = shown_open(state) {
        let to = attach_target(state, &ask);
        attach::dropped(state, &ask.id, &to, paths, tx);
    }
}

/// A file pasted into a field of an open ask attaches where attach_target says, and so does an
/// image unless the clipboard also holds text, which the field types.
pub(crate) fn paste_into_field(
    state: &mut State,
    content: &rune::ClipboardContent,
    tx: &mut Tx,
) -> bool {
    paste(state, content, attach::Into::Field, tx)
}

/// A file or image pasted while no field holds the keyboard attaches where attach_target says.
pub(crate) fn paste_on_sheet(state: &mut State, content: &rune::ClipboardContent, tx: &mut Tx) {
    if tx.focused() == Some(panel::TERMINAL) {
        crate::keys::on_paste(state, content, tx);
        return;
    }
    paste(state, content, attach::Into::Sheet, tx);
}

fn paste(
    state: &mut State,
    content: &rune::ClipboardContent,
    into: attach::Into,
    tx: &mut Tx,
) -> bool {
    let Some(ask) = shown_open(state) else {
        return false;
    };
    let to = attach_target(state, &ask);
    attach::paste(state, &ask.id, &to, content, into, tx)
}

/// Where a paste outside a field or a drop on the sheet attaches in the ask: the active stop
/// when it is a file question, else the note.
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

/// A choice question has a pick, or another answer written in its Other field.
fn chosen(draft: Option<&Draft>, question: &AskQuestion) -> bool {
    draft
        .and_then(|d| d.answers.get(&question.key))
        .is_some_and(|a| !a.picked.is_empty() || !a.other.text.trim().is_empty())
}

/// The stop whose control is keyed `focused`.
fn stop_of(state: &State, ask: &Ask, focused: &str) -> Option<Stop> {
    let draft = state.window.asks.drafts.get(&ask.id);
    stops(ask, draft)
        .into_iter()
        .find(|stop| controls(state, ask, stop).iter().any(|c| c == focused))
}

/// The control a stop puts the keyboard in: a written or numeric question's field, a choice
/// question's chosen or first choice, the note.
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

/// Every control of a stop, in the order the sheet shows them, which ↓ and ↑ walk: a choice
/// question's choices, its condition once it has a pick, and Other; a written question's field
/// and Use the suggestion while the field is empty; a file question's files' Remove and Attach
/// file; the note, its files' Remove and Attach file.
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

/// The controls ⇥ visits in a stop: its input, then the controls after a choice question's
/// choices. Other is left to ↓ and the number keys, but for while the condition's field stands
/// before it, where ↓ stays in the field.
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

/// Makes `stop` of the ask shown active and puts the keyboard in its control.
fn enter(state: &mut State, ask: &Ask, stop: Stop, tx: &mut Tx) {
    let input = input_of(state, ask, &stop);
    focus_in(state, ask, stop, input, tx);
}

fn focus_in(state: &mut State, ask: &Ask, stop: Stop, control: String, tx: &mut Tx) {
    if control == view::NOTE {
        state.draft(&ask.id).note_opened = true;
    }
    activate(state, &ask.id, stop);
    tx.focus(control, tx.by_keys() || tx.focus_visible());
}

/// Makes `stop` of `ask` active, as a click inside it does.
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

/// ⇥ and ⇧⇥: moves the active stop of the ask shown `by` one, from the stop the keyboard is in.
/// Past the first or last stop, and from any other control of the sheet, the key goes on to
/// move focus through the sheet's controls as Tab does.
pub(crate) fn tab(state: &mut State, by: isize, tx: &mut Tx) -> bool {
    let Some(ask) = shown_open(state) else {
        return false;
    };
    let focused = tx.focused().filter(|f| *f != SHEET).map(str::to_owned);
    let here = match &focused {
        Some(focused) => match stop_of(state, &ask, focused) {
            Some(stop) => stop,
            None => return false,
        },
        None => active(state, &ask),
    };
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

/// The item `by` one from `at` in `items`, if there is one.
fn step_in<T: Clone>(items: &[T], at: usize, by: isize) -> Option<T> {
    let to = at as isize + by;
    usize::try_from(to)
        .ok()
        .and_then(|to| items.get(to))
        .cloned()
}

/// ↓ and ↑: moves the keyboard `by` one through the controls of the stop it is in, stopping at
/// either end. A pick takes Space, as in a group of radio buttons or checkboxes.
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

/// A number key `n`: picks choice `n` of the active question; the number after its last choice
/// puts the keyboard in its Other field.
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
        tx.focus(view::other_key(&key), tx.by_keys() || tx.focus_visible());
        return true;
    }
    let Some(choice) = question.choices.get(n - 1) else {
        return false;
    };
    activate(state, &ask.id, Stop::Question(key.clone()));
    pick(state, &ask.id, &key, kind, &choice.label, tx);
    true
}

/// Picks `label` in a question of `ask`. A pick in a one-choice question moves the active
/// question, and the keyboard, on to the next choice question with no pick.
pub(crate) fn pick(
    state: &mut State,
    ask: &str,
    question: &str,
    kind: Kind,
    label: &str,
    tx: &mut Tx,
) {
    choose(state, ask, question, kind, label);
    if kind != Kind::One {
        return;
    }
    let Some(found) = state.facts.asks.iter().find(|a| a.id == ask).cloned() else {
        return;
    };
    let draft = state.window.asks.drafts.get(ask);
    let active_set = active_questions(&found, AnswerSource::Draft(draft));
    let unpicked = |q: &&&AskQuestion| {
        active_set.contains(q.key.as_str()) && Kind::of(q).chooses() && !chosen(draft, q)
    };
    let all: Vec<&AskQuestion> = questions(&found).collect();
    let at = all.iter().position(|q| q.key == question).unwrap_or(0);
    let next = all[at + 1..]
        .iter()
        .chain(&all[..at])
        .find(unpicked)
        .map(|q| Stop::Question(q.key.clone()));
    if let Some(next) = next {
        enter(state, &found, next, tx);
    }
}

/// The note of `ask` shows its field: the person opened it or put the keyboard in it, it holds
/// words or files, or the ask asks no question, so the note is its whole answer. Otherwise it
/// shows Add a note.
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

/// A press in the note of `ask`: the note becomes the active stop and stays open, so clearing
/// its words keeps the keyboard in it.
pub(crate) fn press_note(state: &mut State, ask: &str) {
    state.draft(ask).note_opened = true;
    activate(state, ask, Stop::Note);
}

/// Opens the note of the ask shown and puts the keyboard in it.
pub(crate) fn open_note(state: &mut State, tx: &mut Tx) -> bool {
    let Some(ask) = shown_open(state) else {
        return false;
    };
    state.draft(&ask.id).note_opened = true;
    enter(state, &ask, Stop::Note, tx);
    true
}

/// Appends the text selected in the ask shown to its note as `> ` lines, and puts the
/// keyboard at the note's end.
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

/// `edit` holding `text` instead, at the height its grip was dragged to.
pub(crate) fn rewritten(edit: &TextEdit, text: String) -> TextEdit {
    let mut rewritten = TextEdit::new(text);
    rewritten.set_dragged_height(edit.dragged_height());
    rewritten
}

#[derive(Default)]
pub(crate) struct Answer {
    pub picked: Vec<String>,
    pub other: TextEdit,
    pub text: TextEdit,
    /// The condition on the pick, once "Add a condition" opened its field.
    pub condition: Option<TextEdit>,
    /// What the artifact's page did with the answer.
    pub from_page: proposals::FromPage,
}

impl Answer {
    /// Replaces the picks. The condition qualified the picks it was written for: in a one-choice
    /// question it goes with a different pick, in a multi-choice one it qualifies the set and
    /// stays while any pick remains.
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
    /// A kind a newer daemon asks that this app cannot answer.
    Unknown,
}

impl Kind {
    pub(crate) fn of(question: &AskQuestion) -> Kind {
        match question.kind.as_str() {
            "one" => Kind::One,
            "any" => Kind::Any,
            "text" => Kind::Text,
            "file" => Kind::File,
            "number" => Kind::Number,
            _ => Kind::Unknown,
        }
    }

    pub(crate) fn chooses(self) -> bool {
        matches!(self, Kind::One | Kind::Any)
    }
}

/// Who holds an ask for grouping in the asks rail, mirroring the daemon's addressee chain:
/// a live session, a crew member between sessions, a closed tender waiting on a seed, an
/// untended seed, or a closed non-seed session.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Owner {
    Live(String),
    Crew(String),
    Waiting(String),
    UntendedSeed(String),
    ClosedSession(String),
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

/// One row of the sheet's list: the ask, the agent that holds it or the closed waiting agent
/// that its answer resumes, who owns the ask for rail grouping, how the sheet names that agent,
/// and whether its answer goes to the Chief because no agent would take it.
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

/// The open asks, grouped by current holder with waiting agents first, then a snoozed agent's
/// asks grouped the same way; and, newest first, the asks answered in the last day.
pub(crate) struct Lists<'a> {
    pub live: Vec<Item<'a>>,
    pub snoozed: Vec<Item<'a>>,
    pub replied: Vec<Item<'a>>,
}

impl<'a> Lists<'a> {
    pub(crate) fn of(facts: &'a Facts, now_ms: i64) -> Lists<'a> {
        let item = |ask: &'a Ask| {
            let holder = holder(ask, facts);
            let crew_member = crew_member_of(ask, facts);
            let waiting = holder
                .is_none()
                .then(|| waiting_tender(ask, facts))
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
        };
        let mut open: Vec<&Ask> = facts.asks.iter().filter(|a| a.reply.is_none()).collect();
        let waiting = |ask: &Ask| {
            holder(ask, facts)
                .filter(|s| s.turn_owed == Some(true))
                .map(|s| {
                    s.turn_opened_at
                        .clone()
                        .unwrap_or_else(|| ask.created_at.clone())
                })
        };
        open.sort_by(|a, b| {
            let (wa, wb) = (waiting(a), waiting(b));
            wb.is_some()
                .cmp(&wa.is_some())
                .then_with(|| wa.cmp(&wb))
                .then_with(|| a.created_at.cmp(&b.created_at))
                .then_with(|| a.id.cmp(&b.id))
        });
        let (mut live, mut snoozed) = (Vec::new(), Vec::new());
        for ask in open {
            let mut item = item(ask);
            let until = item.holder.and_then(|s| s.turn_snoozed_until.as_deref());
            if queue::is_snoozed(until, now_ms) {
                item.snoozed_until = until;
                snoozed.push(item);
            } else {
                live.push(item);
            }
        }
        snoozed.sort_by(|a, b| a.snoozed_until.cmp(&b.snoozed_until));
        let live = cluster_by_owner(live);
        let snoozed = cluster_by_owner(snoozed);
        let mut replied: Vec<&Ask> = facts.asks.iter().filter(|a| a.reply.is_some()).collect();
        replied.sort_by(|a, b| {
            let at = |ask: &Ask| ask.reply.as_ref().map(|r| r.answered_at.clone());
            at(b).cmp(&at(a)).then_with(|| a.id.cmp(&b.id))
        });
        Lists {
            live,
            snoozed,
            replied: replied.into_iter().map(item).collect(),
        }
    }

    /// What the sheet lists: the open asks, then the replied ones when they show.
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

fn crew_member_of<'a>(ask: &'a Ask, facts: &'a Facts) -> Option<&'a str> {
    if let Some(seed) = &ask.seed_id
        && let Some(known) = facts
            .garden
            .of(&facts.profiles.selected)
            .iter()
            .find(|s| &s.id == seed)
    {
        return known
            .tender
            .as_ref()
            .and_then(|t| t.r#ref.strip_prefix("member:"));
    }
    ask.crew_member.as_deref()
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

/// The agent an ask waits on: whoever the garden says tends its seed, its crew member's
/// session, or the session that asked. A seed the garden does not hold is tended by the
/// session that names it as its stake.
pub(crate) fn holder<'a>(ask: &Ask, facts: &'a Facts) -> Option<&'a Session> {
    facts.sessions.iter().find(|s| belongs_to(ask, s, facts))
}

pub(crate) fn belongs_to(ask: &Ask, session: &Session, facts: &Facts) -> bool {
    if let Some(seed) = &ask.seed_id {
        let seeds = facts.garden.of(&facts.profiles.selected);
        return match seeds.iter().find(|s| &s.id == seed) {
            Some(known) => known.tender.as_ref().is_some_and(|tender| {
                session
                    .crew_member
                    .as_ref()
                    .is_some_and(|member| tender.r#ref == format!("member:{member}"))
                    || tender.session_id.as_deref() == Some(session.id.as_str())
            }),
            None => session.seed_id.as_ref() == Some(seed),
        };
    }
    if let Some(member) = &ask.crew_member {
        return session.crew_member.as_ref() == Some(member);
    }
    ask.session_id == session.id
}

fn stranded(ask: &Ask) -> bool {
    ask.stranded == Some(true)
}

/// What the sheet says in place of a stranded ask's asker: that no agent takes its answer, or,
/// once the answer reached its agent, a follow-up.
pub(crate) fn stranded_line(ask: &Ask) -> Option<&'static str> {
    stranded(ask).then_some(match ask.reply {
        None => "No agent will get this answer",
        Some(_) => "No agent will get a follow-up",
    })
}

#[derive(Clone, Copy)]
pub(crate) struct ToChief(bool);

/// A stranded ask's answer goes to the selected profile's Chief, when it has one.
fn to_chief(ask: &Ask, facts: &Facts) -> bool {
    stranded(ask) && crate::chief::of(facts).is_some()
}

/// The closed agent that tends the ask's waiting seed, and whether an answer resumes it: a
/// blocked resume and the `garden.tender_resume` setting can leave the answer waiting.
fn waiting_tender<'a>(ask: &Ask, facts: &'a Facts) -> Option<Waiting<'a>> {
    let seed = ask.seed_id.as_ref()?;
    let wait = crate::garden::model::open_wait(
        facts
            .garden
            .of(&facts.profiles.selected)
            .iter()
            .find(|s| &s.id == seed)?,
    )?;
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

fn next_tender_of(seed: &str, ask: &Ask) -> String {
    let title = ask.seed_title.as_deref().filter(|t| !t.is_empty());
    format!("the next tender of {}", title.unwrap_or(seed))
}

/// Says where a follow-up the daemon took went: to the Chief, to the session holding the ask, to
/// the waiting tender it resumes, or, with none of them, who it waits for.
fn follow_up_notice(ask: &Ask, chief: bool, holder: Option<&str>, facts: &Facts) -> String {
    if chief {
        return "Follow-up sent to Chief".into();
    }
    let crew_member = crew_member_of(ask, facts);
    if let Some(id) = holder {
        return match facts.sessions.iter().find(|s| s.id == id) {
            Some(session) => format!(
                "Follow-up sent to {}",
                from(ask, Some(session), crew_member, None, &facts.harnesses)
            ),
            None => "Follow-up sent".into(),
        };
    }
    let waits_for = match (waiting_tender(ask, facts), crew_member, &ask.seed_id) {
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

/// The choice the agent goes with when no answer comes in time, and when.
pub(crate) fn default_of(ask: &Ask) -> Option<&AskDefault> {
    questions(ask).find_map(|q| q.default.as_ref())
}

/// Asks show while the setting is on or while any ask exists.
pub(crate) fn available(facts: &Facts) -> bool {
    !facts.asks.is_empty() || crate::setting::on(&facts.settings, SETTING)
}

/// The open asks the sheet counts: every one but a snoozed agent's.
pub(crate) fn open_count(facts: &Facts, now_ms: i64) -> usize {
    Lists::of(facts, now_ms).live.len()
}

/// What an agent's tile header shows of its open asks: the oldest, and how many more.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Chip {
    pub ask: String,
    pub subject: String,
    pub more: usize,
}

pub(crate) fn chip_of(facts: &Facts, session: &Session) -> Option<Chip> {
    let asks = of_session(facts, session);
    let first = asks.first()?;
    Some(Chip {
        ask: first.id.clone(),
        subject: inline::Line::plain(&first.subject),
        more: asks.len() - 1,
    })
}

/// An agent's open asks, oldest first.
pub(crate) fn of_session<'a>(facts: &'a Facts, session: &Session) -> Vec<&'a Ask> {
    let mut asks: Vec<&Ask> = facts
        .asks
        .iter()
        .filter(|a| a.reply.is_none() && belongs_to(a, session, facts))
        .collect();
    asks.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    asks
}

impl Draft {
    /// The answers as the daemon takes them: each active question with a pick, another choice,
    /// written/numeric text, or attached files, in the ask's order.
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

    /// The files attached at a stop: a file question, or the note.
    pub(crate) fn files_on<'a>(&'a self, stop: &'a Stop) -> impl Iterator<Item = &'a attach::File> {
        self.files.iter().filter(move |f| f.stop == *stop)
    }

    /// The files on the note and on currently active file questions.
    pub(crate) fn active_files<'a>(&'a self, ask: &'a Ask) -> Vec<&'a attach::File> {
        let active = active_questions(ask, AnswerSource::Draft(Some(self)));
        self.files
            .iter()
            .filter(|f| match &f.stop {
                Stop::Note => true,
                Stop::Question(key) => active.contains(key.as_str()),
            })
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

/// The active questions that recommend an answer, simulated in document order starting from
/// `draft` so choosing an earlier recommended option reveals and fills conditional follow-ups.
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

/// When what the asks show by the clock next changes: a snoozed asker waking, which returns its
/// asks to the counts, and, while the sheet shows them, the ages its rows and its replied
/// footer read.
pub(crate) fn next_change(state: &State, now_ms: i64) -> Option<i64> {
    let lists = Lists::of(&state.facts, now_ms);
    let wakes: Vec<i64> = lists
        .snoozed
        .iter()
        .filter_map(|item| item.snoozed_until.and_then(queue::epoch_ms))
        .collect();
    let ages: Vec<i64> = if is_open(state) {
        lists
            .shown(state.window.asks.show_replied)
            .iter()
            .flat_map(|item| std::iter::once(age_from(item.ask)).chain(amended_ats(item.ask)))
            .filter_map(|at| queue::next_age_change(Some(at), now_ms))
            .collect()
    } else {
        Vec::new()
    };
    wakes.into_iter().chain(ages).min()
}

fn amended_ats(ask: &Ask) -> impl Iterator<Item = &str> {
    ask.parts.iter().filter_map(|p| p.amended_at.as_deref())
}

/// When an ask's age counts from: its answer once replied, else its opening.
pub(crate) fn age_from(ask: &Ask) -> &str {
    ask.reply
        .as_ref()
        .map_or(ask.created_at.as_str(), |r| r.answered_at.as_str())
}

impl State {
    fn asks_items(&self) -> Vec<Item<'_>> {
        Lists::of(&self.facts, self.window.now_ms).shown(self.window.asks.show_replied)
    }

    /// The ask the sheet shows: the one picked, or the first open ask it lists. A replied ask
    /// shows only when picked.
    pub(crate) fn shown_ask(&self) -> Option<(String, bool)> {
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

    pub(crate) fn note(&mut self, ask: &str) -> &mut TextEdit {
        &mut self.draft(ask).note
    }
}

pub(crate) fn is_open(state: &State) -> bool {
    state.window.layer == Some(Layer::Asks)
}

/// Opens or closes the sheet. Opening it shows the ask of the agent on screen when that agent
/// holds one, else the ask it last showed, else the first, and takes the keyboard there;
/// closing it hands the keyboard back to the agent.
pub(crate) fn toggle(state: &mut State, tx: &mut Tx) {
    if is_open(state) {
        close(state, tx);
    } else {
        show(state, None, tx);
    }
}

/// The open ask of the agent on screen: the one the sheet last showed when it is that agent's,
/// else the agent's oldest.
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

/// Opens the sheet on `ask`, or on the ask of the agent on screen when that agent holds one,
/// or where it was, over whatever layer is open, and takes the keyboard into it even when it
/// already shows that ask.
pub(crate) fn show(state: &mut State, ask: Option<&str>, tx: &mut Tx) {
    let ask = ask.map(str::to_owned).or_else(|| on_screen_ask(state));
    state.window.layer = Some(Layer::Asks);
    state.tick(tx);
    if let Some(ask) = ask {
        state.window.asks.selected = Some(ask);
    }
    state.window.asks.take_keyboard = true;
    follow(state, tx);
}

/// Closes the sheet, keeping the ask it shows for when it opens again.
pub(crate) fn close(state: &mut State, tx: &mut Tx) {
    panel::let_keys_go(state);
    if is_open(state) {
        state.window.layer = None;
    }
    state.window.asks.focused_on = None;
    panel::follow_drawn(state, tx);
    tx.blur();
    crate::picker::refocus_inline(state, tx);
}

/// Keeps the sheet on the ask it shows as the lists change, moves on from an ask it showed
/// open once that ask is replied to, forgets what was written for
/// asks that closed, and moves the keyboard into an ask newly shown.
pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    let open: Vec<String> = state
        .facts
        .asks
        .iter()
        .filter(|a| a.reply.is_none())
        .map(|a| a.id.clone())
        .collect();
    state.window.asks.drafts.retain(|id, _| open.contains(id));
    let listed: Vec<String> = state.facts.asks.iter().map(|a| a.id.clone()).collect();
    state
        .window
        .asks
        .follow_ups
        .retain(|id, _| listed.contains(id));
    let held = state.facts.held_terminals.clone();
    let shown_before = is_open(state)
        .then(|| state.shown_ask().map(|(id, _)| id))
        .flatten();
    let kept = state
        .window
        .asks
        .panels
        .keep(&listed, &held, shown_before.as_deref());
    for session in kept.unregister {
        let _ = state.daemon.send(&attn_protocol::UnregisterMessage {
            id: session,
            ..attn_protocol::UnregisterMessage::new()
        });
    }
    if kept.left_terminal {
        state.window.asks.take_keyboard = true;
    }
    saving::restore(state);
    motion::sync(state, tx);
    panel::follow_drawn(state, tx);
    if !is_open(state) {
        return;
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
    mentions::follow(state, shown.as_ref().map(|(id, _)| id.as_str()), tx);
    crate::garden::follow(state, tx);
    let take_keyboard = std::mem::take(&mut state.window.asks.take_keyboard);
    if shown == state.window.asks.focused_on && !take_keyboard {
        return;
    }
    if let Some((ask, _)) = &state.window.asks.focused_on
        && shown.as_ref().is_none_or(|(id, _)| id != ask)
    {
        state.window.asks.error = None;
    }
    state.window.asks.focused_on = shown.clone();
    state.window.asks.quotable = None;
    if panel::let_keys_go(state) {
        crate::follow_terminals(state, tx);
    }
    let ring = tx.by_keys() || tx.focus_visible();
    match shown_open(state) {
        Some(ask) => {
            let input = input_of(state, &ask, &active(state, &ask));
            tx.focus(input, ring)
        }
        None => tx.focus(SHEET, ring),
    }
}

/// Moves to the next or previous ask the sheet lists.
pub(crate) fn step(state: &mut State, by: isize, tx: &mut Tx) {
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
    follow(state, tx);
}

fn choose(state: &mut State, ask: &str, question: &str, kind: Kind, label: &str) {
    state.draft(ask).sends_after_upload = None;
    let answer = state.answer(ask, question);
    match kind {
        Kind::One => {
            answer.replace_picks(kind, vec![label.to_owned()]);
            answer.other = TextEdit::default();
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

/// A one-choice question's written answer replaces its pick.
pub(crate) fn other_edited(state: &mut State, ask: &str, question: &str, kind: Kind) {
    state.draft(ask).sends_after_upload = None;
    let answer = state.answer(ask, question);
    if kind == Kind::One {
        answer.replace_picks(kind, Vec::new());
    }
    answer.changed_by_person();
}

/// Opens the field for a condition on the question's pick and moves the keyboard into it.
pub(crate) fn add_condition(state: &mut State, ask: &str, question: &str, tx: &mut Tx) {
    state
        .answer(ask, question)
        .condition
        .get_or_insert_with(TextEdit::default);
    activate(state, ask, Stop::Question(question.to_owned()));
    let ring = tx.by_keys() || tx.focus_visible();
    tx.focus(view::condition_key(question), ring);
}

/// A view in the ask's panel answered `name`: the question of that name shows the answer, written
/// in as a draft that goes only when the person sends the ask.
pub(crate) fn proposed(state: &mut State, ask: &str, name: &str, value: &serde_json::Value) {
    let Some(found) = state.facts.asks.iter().find(|a| a.id == ask).cloned() else {
        return;
    };
    let Some(question) = questions(&found)
        .find(|q| q.key == name)
        .filter(|_| found.reply.is_none() && state.window.asks.sending.is_none())
    else {
        return;
    };
    let words = |value: &serde_json::Value| match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let kind = Kind::of(question);
    let labels: Vec<&str> = question.choices.iter().map(|c| c.label.as_str()).collect();
    let answer = state.answer(ask, name);
    match kind {
        Kind::One if labels.contains(&words(value).as_str()) => {
            answer.replace_picks(kind, vec![words(value)]);
            answer.other = TextEdit::default();
        }
        Kind::One => {
            answer.replace_picks(kind, Vec::new());
            answer.other = rewritten(&answer.other, words(value));
        }
        Kind::Any => {
            let picked = match value {
                serde_json::Value::Array(items) => items.iter().map(words).collect(),
                one => vec![words(one)],
            };
            answer.replace_picks(kind, picked);
        }
        Kind::Text | Kind::Number => answer.text = rewritten(&answer.text, words(value)),
        Kind::File | Kind::Unknown => {}
    }
}

/// Picks every active recommended answer in document order, when several recommend one.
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
                answer.other = TextEdit::default();
            }
            Kind::One | Kind::Any => {
                answer.replace_picks(kind, vec![value]);
                answer.other = TextEdit::default();
                answer.text = TextEdit::default();
            }
            Kind::File | Kind::Unknown => {}
        }
        answer.changed_by_person();
    }
}

/// Sends the answers and note written for the ask shown, or the follow-up written to it once
/// replied. Once the daemon takes an answer the sheet moves to the ask after it in its section,
/// or before it, or stays to show the reply; a refusal keeps what was written and says why.
pub(crate) fn send(state: &mut State, tx: &mut Tx) {
    match state.shown_ask() {
        Some((id, false)) => {
            let Some(ask) = state.facts.asks.iter().find(|a| a.id == id) else {
                return;
            };
            let to_chief = ToChief(to_chief(ask, &state.facts));
            send_ask(state, id, to_chief, tx)
        }
        Some((id, true)) => send_follow_up(state, id, tx),
        None => {}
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
    if draft
        .active_files(&ask)
        .into_iter()
        .any(attach::File::uploading)
    {
        draft.sends_after_upload = Some(ToChief(chief));
        state.window.asks.error = None;
        return;
    }
    draft.sends_after_upload = None;
    let answers = draft.answers(&ask);
    let note = draft.note.text.trim().to_owned();
    let attachments: Vec<String> = draft.files_on(&Stop::Note).map(|f| f.id.clone()).collect();
    let after = {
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
    };
    let request = start_sending(state, &id);
    let message = AskAnswerMessage {
        request_id: request.clone(),
        ask_id: id.clone(),
        answers,
        note: (!note.is_empty()).then_some(note),
        attachments: (!attachments.is_empty()).then_some(attachments),
        to_chief: chief.then_some(true),
        artifacts_seen: Some(panel::seen_artifacts(state, &id)).filter(|seen| !seen.is_empty()),
        ..AskAnswerMessage::new()
    };
    state.ask_as(
        request.clone(),
        &message,
        move |state, answer, tx| {
            end_send(state, &request);
            match answer.outcome() {
                Ok(_) if state.shown_ask().is_some_and(|(shown, _)| shown == ask.id) => {
                    took(state, &ask.id);
                    state.window.asks.selected = after;
                    follow(state, tx);
                }
                Ok(_) => took(state, &ask.id),
                Err(why) => state.window.asks.error = Some((ask.id.clone(), why)),
            }
        },
        tx,
    );
}

/// A file of `ask`'s answer finished uploading, failed or was removed: a send that waited on
/// its active files goes once none is uploading, and stops when one failed.
fn uploaded(state: &mut State, ask_id: &str, tx: &mut Tx) {
    let Some(ask) = state.facts.asks.iter().find(|a| a.id == ask_id).cloned() else {
        return;
    };
    let Some(draft) = state.window.asks.drafts.get_mut(ask_id) else {
        return;
    };
    if draft
        .active_files(&ask)
        .into_iter()
        .any(attach::File::uploading)
    {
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

/// Opens the follow-up field of the replied ask shown and takes the keyboard into it.
pub(crate) fn follow_up(state: &mut State, tx: &mut Tx) {
    let Some((id, true)) = state.shown_ask() else {
        return;
    };
    state.window.asks.follow_ups.entry(id).or_default();
    let ring = tx.by_keys() || tx.focus_visible();
    tx.focus(view::FOLLOW_UP, ring);
}

pub(crate) fn follow_up_edit<'a>(state: &'a mut State, ask: &str) -> &'a mut TextEdit {
    &mut state
        .window
        .asks
        .follow_ups
        .entry(ask.to_owned())
        .or_default()
        .edit
}

/// Sends what was written to follow up on a replied ask to whoever holds it now. Once the
/// daemon takes it a notice says who it went to, or who it waits for when no session holds the
/// ask, and the field closes unless the person wrote more in it meanwhile; a refusal keeps it
/// and says why.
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
                        if is_open(state) {
                            tx.focus(SHEET, tx.by_keys() || tx.focus_visible());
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

/// Closes the sheet and opens the agent that holds the ask shown.
pub(crate) fn open_agent(state: &mut State, session: &str, tx: &mut Tx) {
    close(state, tx);
    crate::sidebar::open_agent(state, session, tx);
}

/// Snoozes or wakes the agent that holds the ask shown.
pub(crate) fn toggle_snooze(state: &mut State, tx: &mut Tx) {
    let Some((id, _)) = state.shown_ask() else {
        return;
    };
    let Some(ask) = state.facts.asks.iter().find(|a| a.id == id) else {
        return;
    };
    let Some(holder) = holder(ask, &state.facts)
        .filter(|s| !crate::outpost::offline(s, &state.facts))
        .cloned()
    else {
        return;
    };
    if queue::is_snoozed(holder.turn_snoozed_until.as_deref(), state.window.now_ms) {
        crate::sidebar::wake(state, &holder.id);
        return;
    }
    let crew_member = crew_member_of(ask, &state.facts);
    let name = from(
        ask,
        Some(&holder),
        crew_member,
        None,
        &state.facts.harnesses,
    );
    crate::sidebar::snooze::open(state, &holder.id, name, Some(view::SNOOZE.into()), tx);
}

/// Puts the shown ask on the clipboard as the markdown its agent wrote, its subject first and
/// its id and asker last.
pub(crate) fn copy(state: &mut State, tx: &mut Tx) {
    let Some((id, _)) = state.shown_ask() else {
        return;
    };
    let items = state.asks_items();
    let Some(item) = items.iter().find(|i| i.ask.id == id) else {
        return;
    };
    tx.copy(markdown(item.ask, &item.from));
}

fn markdown(ask: &Ask, from: &str) -> String {
    let mut blocks = vec![format!("# {}", ask.subject)];
    let mut question_index = 0usize;
    for part in &ask.parts {
        match (&part.question, &part.markdown) {
            (Some(question), _) => {
                question_index += 1;
                blocks.push(question_block(question_index, question, &ask.created_at));
            }
            (None, Some(prose)) => blocks.push(match &part.amended_at {
                Some(at) => format!("Updated {at}:\n\n{}", prose.trim_end()),
                None => prose.clone(),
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
        let op = if w.op == "neq" { "!=" } else { "=" };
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

/// A wait as the agent wrote it after `Default: <choice> after`: whole hours, minutes and
/// seconds, such as 2h, 1h30m or 45s. The due time drops the fraction of a second the ask
/// opened at, so the wait rounds to the nearest second.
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
