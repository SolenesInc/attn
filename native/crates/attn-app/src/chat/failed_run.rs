use attn_client::{Chat, Facts, Row, RowKind};
use attn_ui::Tokens;
use attn_ui::blocks::{Checklist, LaunchCard, StepMark, chat_failed_start};
use attn_ui::system::{Button, Look, Size};
use rune::{El, Tx};
use serde_json::Value;

use crate::State;
use crate::keymap::{ScopedCommand, scoped_label};

/// Measured with a one-line error: 206 with Retry, 148 without. An agent that did not start, with a two-line error: 223.
pub(super) const TYPICAL_CARD: f32 = 205.0;

/// A run that ended on a card: its agent did not start, or it failed after that.
#[derive(Clone, Hash)]
pub(super) struct FailedRun {
    unstarted: Option<Unstarted>,
    retry: bool,
}

/// Who did not start, and the harness it runs on.
#[derive(Clone, Hash)]
struct Unstarted {
    who: String,
    harness: String,
}

impl FailedRun {
    fn heading(&self) -> String {
        match &self.unstarted {
            Some(Unstarted { who, .. }) => format!("{who} did not start"),
            None => "The run failed".into(),
        }
    }
}

/// Whether `row` ends a run on a card. A run the person stopped and one that reached a usage
/// limit end on a line.
pub(super) fn ends_on_card(row: &Row) -> bool {
    row.kind() == Some(RowKind::End)
        && text(row.value(), "outcome") != "interrupted"
        && failure(row.value(), "kind") != "rate_limited"
}

/// Whether `row` ends on the card of an agent that did not start.
pub(super) fn did_not_start(row: &Row) -> bool {
    ends_on_card(row) && not_started(row)
}

fn not_started(row: &Row) -> bool {
    row.value().get("notStarted").and_then(Value::as_bool) == Some(true)
}

/// How many of the chat's rows, oldest first, came before the newest one that shows that its
/// agent had started: what the agent made, or the end of a run that had started. A "continued"
/// notice shows it only while the chat holds no message before it. Then no words waited, and the
/// home wrote the notice after the start. With words waiting, it writes the notice before.
pub(super) fn rows_before_newest_start(chat: &Chat) -> usize {
    let mut words_waited = !chat.whole();
    let mut before = 0;
    for (i, row) in chat.rows().enumerate() {
        let started = match row.kind() {
            Some(RowKind::User | RowKind::Attn) => {
                words_waited = true;
                false
            }
            Some(RowKind::Assistant | RowKind::Reasoning | RowKind::Call | RowKind::Work) => true,
            Some(RowKind::End) => !not_started(row),
            Some(RowKind::Notice) => continued(row) && !words_waited,
            Some(RowKind::Card | RowKind::WentBack) | None => false,
        };
        if started {
            before = i;
        }
    }
    before
}

pub(super) fn continued(row: &Row) -> bool {
    row.kind() == Some(RowKind::Notice) && text(row.value(), "event") == "continued"
}

pub(super) fn of(facts: &Facts, session: &str, chat: &Chat, row: &Row) -> Option<FailedRun> {
    if !ends_on_card(row) {
        return None;
    }
    let retry = super::talk::ended_unanswered(chat).is_some_and(|last| last.id() == row.id());
    if !not_started(row) {
        return Some(FailedRun {
            unstarted: None,
            retry,
        });
    }
    let session = facts.sessions.iter().find(|s| s.id == session)?;
    let harness = crate::harness::catalog::name(&facts.harnesses, text(row.value(), "harness"));
    let who = crate::sidebar::bots::bot_running_in(facts, session)
        .map_or(harness.as_str(), |bot| bot.name.as_str())
        .to_owned();
    Some(FailedRun {
        unstarted: Some(Unstarted { who, harness }),
        retry,
    })
}

/// The card of a failed start that is all the chat holds, high in the chat's place.
pub(super) fn alone(facts: &Facts, chat: &Chat, at: (&str, &str), t: &Tokens) -> Option<El> {
    let mut rows = chat.rows();
    let (Some(row), None, true) = (rows.next(), rows.next(), chat.whole()) else {
        return None;
    };
    let run = of(facts, at.1, chat, row).filter(|run| run.unstarted.is_some())?;
    Some(LaunchCard::placed(card(&run, at, row, t), t))
}

fn key(pane: &str, row: &Row) -> String {
    format!("tile.{pane}.chat.failed.{}", row.id())
}

/// What the row's failure says as `field`, empty when it says nothing there.
pub(crate) fn failure<'a>(row: &'a Value, field: &str) -> &'a str {
    row.get("failure")
        .map_or("", |failure| text(failure, field))
}

fn details(row: &Row) -> Option<&str> {
    Some(failure(row.value(), "details")).filter(|details| !details.is_empty())
}

/// The sentence of the row's failure, unless the heading of an agent that did not start says it.
fn sentence(row: &Row) -> Option<&str> {
    let heading_says_it = failure(row.value(), "kind") == "not_started";
    Some(failure(row.value(), "text")).filter(|text| !text.is_empty() && !heading_says_it)
}

/// The line of a failed start that a later start left behind.
pub(super) fn line(
    run: &FailedRun,
    (pane, session, item): (&str, &str, &str),
    row: &Row,
    open: bool,
    t: &Tokens,
) -> Option<El> {
    let who = &run.unstarted.as_ref()?.who;
    let error = details(row).or_else(|| sentence(row)).map(str::to_owned);
    let (session, item) = (session.to_owned(), item.to_owned());
    let press = move |state: &mut State| super::fold_or_unfold(state, &session, &item);
    Some(chat_failed_start(
        &key(pane, row),
        who,
        error,
        open,
        t,
        press,
    ))
}

pub(super) fn card(run: &FailedRun, (pane, session): (&str, &str), row: &Row, t: &Tokens) -> El {
    let key = key(pane, row);
    let error = details(row);
    let error_key = format!("{key}.error");
    let card = LaunchCard::new(key.clone(), run.heading());
    let card = match sentence(row) {
        Some(sentence) => card.says(sentence),
        None => card,
    };
    let card = match (&run.unstarted, error) {
        (Some(Unstarted { harness, .. }), error) => {
            let steps = Checklist::new(format!("{key}.steps"), "Steps").step(
                format!("{key}.step"),
                format!("Start the {harness} conversation"),
                StepMark::Failed,
                None,
            );
            card.steps(match error {
                Some(error) => steps.error(error_key, error),
                None => steps,
            })
        }
        (None, Some(error)) => card.error(error_key, error),
        (None, None) => card,
    };
    let card = match run.retry {
        true => {
            let session = session.to_owned();
            card.action(
                Button::new("Retry")
                    .look(Look::Primary)
                    .size(Size::Compact)
                    .keycap(scoped_label(
                        ScopedCommand::ChatContinue,
                        attn_ui::platform(),
                    ))
                    .on_press(move |state: &mut State, tx: &mut Tx| {
                        super::talk::continue_click(state, &session, tx)
                    })
                    .build(t)
                    .key(format!("tile.{pane}.chat.retry")),
            )
        }
        false => card,
    };
    card.card(t).role("group").label(run.heading())
}

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value.get(field).and_then(Value::as_str).unwrap_or_default()
}
