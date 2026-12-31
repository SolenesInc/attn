use attn_client::{Chat, Facts, Row, RowKind};
use attn_protocol::{ChatConnection, ChatLimit};
use attn_ui::Tokens;
use attn_ui::blocks::{LaunchCard, chat_failed_start, chat_failure_bar, chat_failure_card};
use attn_ui::system::{Button, IconSize, Look, Size, icon_button};
use rune::{El, Tx};
use serde_json::Value;

use super::{Tile, Tiles, talk};
use crate::State;
use crate::accounts::{Card, Harness};
use crate::keymap::{ScopedCommand, scoped_label};
use crate::settings::route::providers::Availability;
use crate::settings::route::{self, providers};

pub(super) const NOT_STARTED: &str = "Agent did not start";
const KEY_REJECTED: &str = "Your API key was rejected";
const CHOOSE_MODEL: &str = "Choose a model for this chat";

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum Step {
    SignIn,
    Connect,
    ReplaceKey,
    ChooseModel,
    Compact,
    Install,
}

impl Step {
    fn label(self) -> &'static str {
        match self {
            Step::SignIn => "Sign in",
            Step::Connect => "Connect",
            Step::ReplaceKey => "Replace key",
            Step::ChooseModel => "Choose another model",
            Step::Compact => "Compact",
            Step::Install => "Install",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Step::SignIn => "sign_in",
            Step::Connect => "connect",
            Step::ReplaceKey => "replace_key",
            Step::ChooseModel => "choose_model",
            Step::Compact => "compact",
            Step::Install => "install",
        }
    }

    fn take(self, state: &mut State, (pane, session): (&str, &str), tx: &mut Tx) {
        match self {
            Step::Compact => talk::compact(state, session, tx),
            Step::ChooseModel => {
                crate::settings::open_route_picker(
                    state,
                    talk::model_target(session),
                    talk::composer_key(pane),
                    tx,
                );
            }
            Step::SignIn | Step::Connect | Step::ReplaceKey | Step::Install => {
                if matches!(self, Step::Connect | Step::ReplaceKey)
                    && let Some(provider) = failed_provider(state, session)
                {
                    return route::repair(
                        state,
                        talk::model_target(session),
                        talk::composer_key(pane),
                        provider,
                        self == Step::ReplaceKey,
                        tx,
                    );
                }
                let harness = harness_of(state, session).unwrap_or_default();
                crate::settings::open_route_picker_on(
                    state,
                    talk::model_target(session),
                    &harness,
                    Some(talk::composer_key(pane)),
                    tx,
                );
            }
        }
    }
}

/// One period of a plan's limit. The next period is another one.
#[derive(Clone, Hash, PartialEq, Eq)]
pub(super) struct LimitPeriod {
    harness: Harness,
    connection: String,
    resets_at: i64,
}

impl LimitPeriod {
    pub(super) fn of(harness: &Harness, c: &ChatConnection, limit: &ChatLimit) -> LimitPeriod {
        LimitPeriod {
            harness: harness.clone(),
            connection: c.id.clone(),
            resets_at: limit.resets_at,
        }
    }
}

/// Why a run of a chat failed and what the person can do about it, worked out from the failure,
/// the chat's model and the connections as they are now.
#[derive(Clone, Hash)]
pub(crate) struct Failure {
    /// The end of the run that failed. None for a failure that the chat's log does not tell of.
    row: Option<String>,
    sentence: String,
    note: Option<String>,
    details: Option<String>,
    /// The card shows the details only once they are opened.
    folds: bool,
    steps: Vec<Step>,
    /// The chat went on after the failure, or the person closed or fixed it.
    pub(super) is_over: bool,
    /// Whether the daemon still marks the chat as failed for it.
    marks_chat: bool,
    /// Whether the key of Continue takes the first step. At another place of the chat it sends.
    keyed: bool,
    closes: Closes,
}

/// What the person closes with the card or the bar.
#[derive(Clone, Hash)]
pub(super) enum Closes {
    Failure,
    PickFailure,
    Warning(LimitPeriod),
}

struct Told<'a> {
    kind: &'a str,
    details: &'a str,
    model: &'a str,
    limit: &'a str,
    resets_at: Option<i64>,
    ended_at: Option<i64>,
    no_model: bool,
}

impl<'a> Told<'a> {
    fn by(row: &'a Value) -> Told<'a> {
        Told {
            kind: said(row, "kind"),
            details: said(row, "details"),
            model: said(row, "model"),
            limit: said(row, "limit"),
            ended_at: row.get("at").and_then(Value::as_i64),
            resets_at: row
                .get("failure")
                .and_then(|failure| failure.get("resets_at")?.as_i64()),
            no_model: row
                .get("failure")
                .and_then(|failure| failure.get("no_model")?.as_bool())
                .unwrap_or(false),
        }
    }
}

/// What the row's failure says as `field`, empty when it says nothing there.
pub(crate) fn said<'a>(row: &'a Value, field: &str) -> &'a str {
    row.get("failure")
        .and_then(|failure| failure.get(field)?.as_str())
        .unwrap_or_default()
}

/// Whether `row` ends a run on a card. A run the person stopped ends on a line.
pub(super) fn ends_on_card(row: &Row) -> bool {
    row.kind() == Some(RowKind::End)
        && row.value().get("outcome").and_then(Value::as_str) != Some("interrupted")
}

fn harness_of(state: &State, session: &str) -> Option<String> {
    let session = state
        .facts
        .sessions
        .iter()
        .find(|s| s.id.as_str() == session)?;
    Some(session.agent.clone())
}

/// The connection that serves the model, in a harness that lists its connections.
fn connection_for<'a>(
    state: &'a State,
    ran_by: &Harness,
    model: &str,
) -> Option<(&'a ChatConnection, &'a str)> {
    let connections = providers::connections(state, ran_by);
    if connections.is_empty() || model.is_empty() {
        return None;
    }
    let models = talk::models(state, &ran_by.host, &ran_by.agent);
    let provider = match models.iter().find(|known| known.id == model) {
        Some(known) => known.provider.as_str(),
        None => providers::provider_in(connections, model)?,
    };
    Some((providers::serving(connections, provider)?, provider))
}

fn failed_provider(state: &State, session: &str) -> Option<(String, String)> {
    let (picked, model) = talk::picked(state, session)?;
    let harness = failed_with(&state.facts, session).unwrap_or(picked);
    let ran = failed_end(&state.facts, session).map(|end| said(end.value(), "model"));
    let model = ran.filter(|id| !id.is_empty()).unwrap_or(&model);
    let (connection, _) = connection_for(state, &harness, model)?;
    Some((harness.agent, connection.id.clone()))
}

/// The harness of the newest run that failed, on the chat's machine.
pub(crate) fn failed_with(facts: &Facts, session: &str) -> Option<Harness> {
    let ran = failed_end(facts, session)?
        .value()
        .get("harness")?
        .as_str()?;
    let held = facts.sessions.iter().find(|s| s.id.as_str() == session)?;
    Some(Harness {
        host: held.host.clone().unwrap_or_default(),
        agent: ran.to_owned(),
    })
}

/// The end that the session's failure tells of. The chat's log holds none when attn stopped following the chat.
fn failed_end<'a>(facts: &'a Facts, session: &str) -> Option<&'a Row> {
    let chat = facts.chats.get(session).filter(|chat| talk::idle(chat))?;
    let kind = kind_of(facts, session)?;
    let end = (chat.rows().rev()).find(|row| row.kind() == Some(RowKind::End))?;
    (ends_on_card(end) && said(end.value(), "kind") == kind).then_some(&**end)
}

/// The failure that the chat stands on, which the daemon alone decides.
pub(super) fn kind_of<'a>(facts: &'a Facts, session: &str) -> Option<&'a str> {
    let held = facts.sessions.iter().find(|s| s.id.as_str() == session)?;
    held.failure
        .as_ref()
        .map(attn_protocol::ChatFailureKind::as_str)
}

/// The failure that the row ends on.
pub(super) fn of_row(state: &State, session: &str, row: &Row) -> Option<Failure> {
    if !ends_on_card(row) {
        return None;
    }
    let chat = state.facts.chats.get(session)?;
    let stands = failed_end(&state.facts, session).is_some_and(|last| last.id() == row.id());
    let ran = (row.value().get("harness").and_then(Value::as_str)).map(str::to_owned);
    let mut failure = worded(state, session, chat, ran, &Told::by(row.value()), stands)?;
    failure.row = Some(row.id().to_owned());
    failure.is_over |= !stands;
    failure.marks_chat = stands;
    Some(failure)
}

/// The failure that the chat stands on and that is not fixed, in the words of the end that tells of it when there is one.
pub(crate) fn standing(state: &State, session: &str) -> Option<Failure> {
    marked(state, session).filter(|failure| !failure.is_over)
}

/// Identifies the standing failure so the composer can tell when a new failure arrives.
pub(super) fn standing_id(state: &State, session: &str) -> Option<String> {
    let failure = standing(state, session)?;
    Some(failure.row.unwrap_or_else(|| {
        kind_of(&state.facts, session)
            .unwrap_or_default()
            .to_owned()
    }))
}

/// The failure that the daemon marks the chat with, also when it is fixed.
fn marked(state: &State, session: &str) -> Option<Failure> {
    let kind = kind_of(&state.facts, session)?;
    if let Some(row) = failed_end(&state.facts, session) {
        return of_row(state, session, row);
    }
    let chat = state.facts.chats.get(session)?;
    let told = Told {
        kind,
        details: "",
        model: "",
        limit: "",
        resets_at: None,
        ended_at: None,
        no_model: false,
    };
    worded(state, session, chat, None, &told, true)
}

fn worded(
    state: &State,
    session: &str,
    chat: &Chat,
    ran: Option<String>,
    told: &Told<'_>,
    stands: bool,
) -> Option<Failure> {
    let (facts, now_ms) = (&state.facts, state.window.now_ms);
    let held = facts.sessions.iter().find(|s| s.id.as_str() == session)?;
    let ran = ran.unwrap_or_else(|| held.agent.clone());
    let ran_by = Harness {
        host: held.host.clone().unwrap_or_default(),
        agent: ran.clone(),
    };
    let listed = state.window.accounts.listed(&ran_by);
    let set_up = state.window.accounts.card(&ran_by);
    let picked = |field: &str| {
        (chat.state())
            .and_then(|state| state.get("model")?.get(field)?.as_str())
            .unwrap_or_default()
    };
    let chosen = picked("model");
    let left_the_harness = !["", ran.as_str()].contains(&picked("harness"));
    let another = left_the_harness || !told.model.is_empty() && chosen != told.model;
    let failed_model = if another { told.model } else { chosen };
    let failed = connection_for(state, &ran_by, failed_model);
    let connection = failed.map(|(c, _)| c);
    let pick = stands.then(|| talk::picked(state, session)).flatten();
    let current = match &pick {
        Some((harness, model)) if another => connection_for(state, harness, model),
        _ => failed,
    };
    let is_connected_since = connection.is_some_and(|c| {
        c.state == "connected"
            && (c.since.as_deref())
                .and_then(crate::calendar::ms_of_rfc3339)
                .zip(told.ended_at)
                .is_some_and(|(since, end)| since > end)
    });
    let is_signed_in = connection.is_none()
        && set_up.is_none()
        && listed.is_some_and(|listed| listed.status == attn_protocol::ChatProviderStatus::Ready)
        && !state.window.accounts.reading(&ran_by);
    let left = left_the_harness
        || match told.kind {
            "signed_out" | "key_refused" | "no_credit" => connection
                .zip(current)
                .is_some_and(|(before, (now, _))| before.id != now.id),
            "model_not_offered" if told.no_model => !chosen.is_empty(),
            _ => ![chosen, told.model].contains(&"") && chosen != told.model,
        };
    let limit_is_over = (told.resets_at).is_some_and(|seconds| seconds * 1000 <= now_ms);
    let is_fixed = match told.kind {
        "signed_out" => is_connected_since || is_signed_in,
        "key_refused" => is_connected_since,
        "context_full" => talk::compacted_since_it_ended(chat),
        _ => false,
    };
    let (sentence, steps, folds) = match told.kind {
        "signed_out" => {
            let state = connection.map(|connection| connection.state.as_str());
            let signed_out = "You are not signed in";
            let (sentence, steps) = match state {
                Some("ended") => ("Your sign-in has ended", vec![Step::SignIn]),
                Some("none") => ("The provider is not connected", vec![Step::Connect]),
                Some("refused") => (KEY_REJECTED, vec![Step::ReplaceKey, Step::ChooseModel]),
                None if set_up.is_some() => (signed_out, vec![Step::SignIn]),
                None if listed.is_some_and(|listed| {
                    listed.status == attn_protocol::ChatProviderStatus::Unconfirmed
                }) =>
                {
                    (signed_out, vec![Step::SignIn])
                }
                _ => (signed_out, Vec::new()),
            };
            (sentence.to_owned(), steps, false)
        }
        "key_refused" if stands && connection.is_some_and(|c| c.state == "unsubscribed") => (
            "This model is not available".to_owned(),
            vec![Step::ChooseModel],
            true,
        ),
        "key_refused" => (
            KEY_REJECTED.to_owned(),
            match connection {
                Some(_) => vec![Step::ReplaceKey, Step::ChooseModel],
                None => vec![Step::ChooseModel],
            },
            false,
        ),
        "no_credit" => (
            "Account is out of credit".to_owned(),
            vec![Step::ChooseModel],
            false,
        ),
        "rate_limited" => {
            let limit = match told.limit {
                "" => "Usage limit",
                limit => limit,
            };
            let until = told.resets_at.map(|seconds| {
                let at = crate::calendar::clock_or_weekday(seconds * 1000, now_ms);
                format!(" until {at}")
            });
            (
                format!("{limit} reached{}", until.unwrap_or_default()),
                vec![Step::ChooseModel],
                false,
            )
        }
        "overloaded" => (
            "The provider is unavailable right now".to_owned(),
            vec![Step::ChooseModel],
            false,
        ),
        "model_not_offered" => (
            if told.no_model {
                CHOOSE_MODEL.to_owned()
            } else {
                "This model is not available".to_owned()
            },
            vec![Step::ChooseModel],
            false,
        ),
        "context_full" => (
            "This chat is too long for the model".to_owned(),
            vec![Step::Compact],
            true,
        ),
        "agent_exited" => ("Agent stopped unexpectedly".to_owned(), Vec::new(), true),
        "agent_silent" => ("Agent stopped responding".to_owned(), Vec::new(), true),
        "not_started" => (
            NOT_STARTED.to_owned(),
            match set_up {
                Some(Card::NotInstalled { .. }) => vec![Step::Install],
                _ => Vec::new(),
            },
            true,
        ),
        "attn_failed" => ("attn ran into a problem".to_owned(), Vec::new(), true),
        "storage_failed" => (
            "attn could not read or save this chat".to_owned(),
            Vec::new(),
            true,
        ),
        _ => ("Something went wrong".to_owned(), Vec::new(), true),
    };
    let is_over = left || limit_is_over || is_fixed;
    let details = match (stands && told.kind == "context_full" && !is_over)
        .then(|| compaction_failure_since_end(chat))
        .flatten()
    {
        Some(why) => Some(why.to_owned()),
        None => Some(told.details.to_owned())
            .filter(|details| !details.is_empty() && *details != sentence),
    };
    Some(Failure {
        row: None,
        sentence,
        note: None,
        details,
        folds,
        steps,
        is_over,
        marks_chat: stands,
        keyed: !talk::is_away(state, session) && talk::attempted_pick(state, session).is_none(),
        closes: Closes::Failure,
    })
}

fn compaction_failure_since_end(chat: &Chat) -> Option<&str> {
    (chat.rows().rev())
        .take_while(|row| row.kind() != Some(RowKind::End))
        .find_map(|row| {
            (row.kind() == Some(RowKind::Notice)
                && row.value().get("event").and_then(Value::as_str) == Some("compaction_failed"))
            .then(|| {
                row.value()
                    .get("reason")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|why| !why.is_empty())
            })
            .flatten()
        })
}

pub(super) fn hides_compaction_reason(state: &State, session: &str, row: &Row) -> bool {
    if row.kind() != Some(RowKind::Notice)
        || row.value().get("event").and_then(Value::as_str) != Some("compaction_failed")
    {
        return false;
    }
    let Some(chat) = state.facts.chats.get(session) else {
        return false;
    };
    let Some(end) = failed_end(&state.facts, session) else {
        return false;
    };
    if said(end.value(), "kind") != "context_full" || standing(state, session).is_none() {
        return false;
    }
    (chat.rows().rev())
        .take_while(|r| r.id() != end.id())
        .any(|r| r.id() == row.id())
}

pub(super) fn reached<'a>(
    state: &'a State,
    (harness, id): &(Harness, String),
) -> Option<(&'a ChatConnection, &'a ChatLimit)> {
    let Availability::Answer(c, model, _) = providers::availability(state, harness, id)? else {
        return None;
    };
    Some((
        c,
        providers::limit(c, &model.provider, state.window.now_ms)?,
    ))
}

fn at_limit(
    state: &State,
    harness: &Harness,
    c: &ChatConnection,
    limit: &ChatLimit,
    holds_a_message: bool,
) -> Failure {
    let mut name = limit.name.chars();
    let period = match (limit.name.as_str(), name.next()) {
        ("5-hour", _) => "Five-hour".into(),
        (_, Some(first)) => format!("{}{}", first.to_uppercase(), name.as_str()),
        (_, None) => "Usage".into(),
    };
    let at = crate::calendar::clock_or_weekday(limit.resets_at * 1000, state.window.now_ms);
    let mut note = Vec::new();
    if holds_a_message {
        note.push("Your message is not sent.".to_owned());
    }
    if let Some(console) = &c.console
        && let Some(key) = &c.key_setting
        && let Some(balance) = providers::connections(state, harness).iter().find(|other| {
            other.id != c.id
                && other.key_setting.as_ref() == Some(key)
                && other.payers.iter().flatten().any(|payer| payer.per_token)
        })
    {
        note.push(format!(
            "If Use balance is on in {console}, {} takes it from your balance.",
            balance.name
        ));
    }
    Failure {
        row: None,
        sentence: format!("{period} limit reached until {at}"),
        note: (!note.is_empty()).then(|| note.join(" ")),
        details: None,
        folds: true,
        steps: vec![Step::ChooseModel],
        is_over: false,
        marks_chat: false,
        keyed: true,
        closes: Closes::Warning(LimitPeriod::of(harness, c, limit)),
    }
}

fn continue_warning(
    state: &State,
    session: &str,
    harness: &Harness,
    connection: Option<(&ChatConnection, &str)>,
) -> Option<Failure> {
    let (c, provider) = connection?;
    if c.state != "connected" {
        return None;
    }
    let limit = providers::limit(c, provider, state.window.now_ms)?;
    let is_closed = talk::closed_limit(state, session, &LimitPeriod::of(harness, c, limit));
    (!is_closed).then(|| at_limit(state, harness, c, limit, false))
}

pub(super) fn warning(state: &State, session: &str) -> Option<Failure> {
    if let Some(pick) = talk::attempted_pick(state, session) {
        let (c, limit) = reached(state, pick)?;
        return Some(at_limit(state, &pick.0, c, limit, true));
    }
    if !talk::was_stopped(state.facts.chats.get(session)?)
        || talk::is_away(state, session)
        || kind_of(&state.facts, session).is_some()
    {
        return None;
    }
    let (harness, model) = talk::picked(state, session)?;
    let connection = connection_for(state, &harness, &model);
    continue_warning(state, session, &harness, connection)
}

/// Closes the warning that the chat shows. False when it shows none.
pub(super) fn close_warning(state: &mut State, session: &str, tx: &mut Tx) -> bool {
    close(warning(state, session), state, session, tx)
}

/// The pick failure that the chat stands on, independent of run failures and working state.
pub(super) fn pick(state: &State, session: &str) -> Option<Failure> {
    let failure = state
        .facts
        .chats
        .get(session)?
        .state()?
        .get("pick_failure")?;
    let kind = failure.get("kind").and_then(Value::as_str)?;
    let sentence = match kind {
        "switch_failed" => "Could not switch the model",
        "mode_failed" => "Could not change the mode",
        _ => "Something went wrong",
    };
    let details = failure
        .get("details")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned);
    Some(Failure {
        row: Some(format!("pick/{kind}")),
        sentence: sentence.to_owned(),
        note: None,
        details,
        folds: true,
        steps: Vec::new(),
        is_over: false,
        marks_chat: true,
        keyed: false,
        closes: Closes::PickFailure,
    })
}

/// Closes the pick failure bar that the chat shows. False when it shows none.
pub(super) fn close_pick(state: &mut State, session: &str, tx: &mut Tx) -> bool {
    close(pick(state, session), state, session, tx)
}

/// Closes the failure that the chat is marked with. False when there is none.
pub(super) fn close_failure(state: &mut State, session: &str, tx: &mut Tx) -> bool {
    close(marked(state, session), state, session, tx)
}

fn close(shown: Option<Failure>, state: &mut State, session: &str, tx: &mut Tx) -> bool {
    let is_shown = shown.is_some();
    if let Some(shown) = shown {
        shown.closes.close(state, session, tx);
    }
    is_shown
}

impl Closes {
    fn close(self, state: &mut State, session: &str, tx: &mut Tx) {
        match self {
            Closes::Failure => talk::dismiss_failure(state, session, tx),
            Closes::PickFailure => talk::dismiss_pick_failure(state, session, tx),
            Closes::Warning(limit) => talk::close_limit(state, session, limit, tx),
        }
    }
}

/// Takes the first step of the failure that the chat stands on. False when it stands on none.
pub(super) fn take_first(state: &mut State, at: (&str, &str), tx: &mut Tx) -> bool {
    let first = warning(state, at.1)
        .or_else(|| standing(state, at.1))
        .and_then(|failure| failure.steps.first().copied());
    if let Some(step) = first {
        step.take(state, at, tx);
    }
    first.is_some()
}

fn open_or_fold(state: &mut State, session: &str, key: &str) {
    let chats = &mut state.window.desk.chats;
    chats.revision += 1;
    let Some(tile) = chats.tiles.get_mut(session) else {
        return;
    };
    if !tile.open.remove(key) {
        tile.open.insert(key.to_owned());
    }
    tile.read(session);
}

impl Failure {
    /// Whether the card of the failure is on screen in the chat's list. A list that has not been
    /// laid out opens at its end, where the card is.
    pub(super) fn in_view(&self, tile: &Tile) -> bool {
        let at = |row: &String| tile.items.iter().rposition(|item| item.row.id() == row);
        (self.row.as_ref().and_then(at))
            .is_some_and(|at| tile.seen.is_empty() || tile.seen.contains(&at))
    }

    fn key(&self, pane: &str) -> String {
        match &self.row {
            Some(row) => format!("tile.{pane}.chat.failed.{row}"),
            None => format!("tile.{pane}.chat.failed"),
        }
    }

    fn open_key(&self, session: &str) -> String {
        let row = self.row.as_deref().unwrap_or_default();
        format!("chat.{session}.failure.{row}")
    }

    pub(super) fn is_open(&self, tile: &Tile, session: &str) -> bool {
        tile.open.contains(&self.open_key(session))
    }

    fn steps(&self, (pane, session): (&str, &str), under: &str, t: &Tokens) -> Vec<El> {
        (self.steps.iter().enumerate())
            .map(|(i, &step)| {
                let (at_pane, at_session) = (pane.to_owned(), session.to_owned());
                let button = Button::new(step.label()).size(Size::Compact);
                let button = button.look(match i {
                    0 => Look::Primary,
                    _ => Look::Plain,
                });
                let button = match i == 0 && self.keyed {
                    true => button.keycap(scoped_label(
                        ScopedCommand::ChatContinue,
                        attn_ui::platform(),
                    )),
                    false => button,
                };
                let pressed = button.on_press(move |state: &mut State, tx: &mut Tx| {
                    step.take(state, (&at_pane, &at_session), tx)
                });
                El::from(pressed.build(t)).key(format!("{under}.{}", step.key()))
            })
            .collect()
    }

    fn details(&self, session: &str, under: &str, open: bool, t: &Tokens) -> Option<El> {
        self.details.as_ref()?;
        let (session, key) = (session.to_owned(), self.open_key(session));
        let label = match open {
            true => "Hide details",
            false => "Details",
        };
        let toggle = Button::new(label)
            .look(Look::Quiet)
            .size(Size::Compact)
            .on_press(move |state: &mut State| open_or_fold(state, &session, &key))
            .build(t);
        Some(El::from(toggle).key(format!("{under}.details")))
    }

    fn close(&self, session: &str, under: &str, t: &Tokens) -> El {
        let (session, closes) = (session.to_owned(), self.closes.clone());
        let close = icon_button(
            format!("{under}.dismiss"),
            "Dismiss",
            &rune_kit::glyphs::CLOSE,
            IconSize::Small,
        )
        .on_press(move |state: &mut State, tx: &mut Tx| closes.clone().close(state, &session, tx));
        close.build(t).into()
    }

    fn error(&self, under: &str, open: bool) -> Option<(String, String)> {
        let details = self.details.clone().filter(|_| open)?;
        Some((format!("{under}.error"), details))
    }

    /// What is left of a failure that is over: a line that opens to its error.
    pub(super) fn line(
        &self,
        (pane, session, item): (&str, &str, &str),
        open: bool,
        t: &Tokens,
    ) -> El {
        let at_session = session;
        let (session, item) = (session.to_owned(), item.to_owned());
        let press = move |state: &mut State| super::fold_or_unfold(state, &session, &item);
        let error = self.details.clone();
        let key = self.key(pane);
        let close = self.marks_chat.then(|| self.close(at_session, &key, t));
        chat_failed_start(&key, &self.sentence, (error, open), close, t, press)
    }

    pub(super) fn card(&self, at: (&str, &str), open: bool, t: &Tokens) -> El {
        let key = self.key(at.0);
        let open = open || !self.folds;
        let mut steps = self.steps(at, &key, t);
        steps.extend(
            (self.folds)
                .then(|| self.details(at.1, &key, open, t))
                .flatten(),
        );
        let error = self.error(&key, open);
        let close = self.close(at.1, &key, t);
        chat_failure_card(
            key,
            self.sentence.clone(),
            self.note.clone(),
            error,
            steps,
            Some(close),
            t,
        )
    }

    pub(super) fn bar(&self, at: (&str, &str), open: bool, t: &Tokens) -> El {
        self.bar_at(at, format!("tile.{}.chat.failure", at.0), open, t)
    }

    pub(super) fn pick_bar(&self, at: (&str, &str), open: bool, t: &Tokens) -> El {
        self.bar_at(at, format!("tile.{}.chat.pick_failure", at.0), open, t)
    }

    fn bar_at(&self, at: (&str, &str), key: String, open: bool, t: &Tokens) -> El {
        chat_failure_bar(
            key.clone(),
            self.sentence.clone(),
            self.note.clone(),
            (self.details(at.1, &key, open, t), self.error(&key, open)),
            self.steps(at, &key, t),
            Some(self.close(at.1, &key, t)),
            t,
        )
    }

    /// The card of a failed start that is all the screen shows of the chat, high in the chat's place.
    pub(super) fn alone(
        &self,
        chat: &Chat,
        at: (&str, &str),
        tiles: &Tiles,
        t: &Tokens,
    ) -> Option<El> {
        let mut rows = chat.shown();
        let (Some(row), None, true) = (rows.next(), rows.next(), chat.shown_whole()) else {
            return None;
        };
        let open = (tiles.tiles.get(at.1)).is_some_and(|tile| self.is_open(tile, at.1));
        super::failed_run::did_not_start(row).then(|| LaunchCard::placed(self.card(at, open, t), t))
    }
}
