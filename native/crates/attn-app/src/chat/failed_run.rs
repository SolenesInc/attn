use attn_client::{Chat, Facts, Row, RowKind};
use attn_ui::Tokens;
use attn_ui::blocks::{Checklist, LaunchCard, StepMark};
use attn_ui::system::{Button, Look, Size};
use rune::{El, KeyPlatform, Tx};
use serde_json::Value;

use crate::State;
use crate::keymap::{ScopedCommand, scoped_label};

/// Measured in the app: 188 with a one-line error and no step, 223 with a step and a two-line error.
pub(super) const TYPICAL_CARD: f32 = 205.0;

/// A run that ended on a card: its agent did not start, or it failed after that.
#[derive(Clone, Hash)]
pub(super) struct FailedRun {
    heading: String,
    step: Option<String>,
    retry: bool,
}

/// Whether `row` ends a run on a card. A run the person stopped and one that reached a usage
/// limit end on a line.
pub(super) fn ends_on_card(row: &Row) -> bool {
    row.kind() == Some(RowKind::End)
        && text(row.value(), "outcome") != "interrupted"
        && text(row.value(), "reason") != "rate_limited"
}

pub(super) fn of(facts: &Facts, session: &str, chat: &Chat, row: &Row) -> Option<FailedRun> {
    if !ends_on_card(row) {
        return None;
    }
    let retry = super::talk::ended_unanswered(chat).is_some_and(|last| last.id() == row.id());
    if row.value().get("notStarted").and_then(Value::as_bool) != Some(true) {
        return Some(FailedRun {
            heading: "The run failed".into(),
            step: None,
            retry,
        });
    }
    let session = facts.sessions.iter().find(|s| s.id == session)?;
    let harness = crate::harness::catalog::name(&facts.harnesses, text(row.value(), "harness"));
    let who = crate::sidebar::bots::bot_running_in(facts, session)
        .map_or(harness.as_str(), |bot| bot.name.as_str());
    Some(FailedRun {
        heading: format!("{who} did not start"),
        step: Some(format!("Start the {harness} conversation")),
        retry,
    })
}

/// The card of a failed start that is all the chat holds, high in the chat's place.
pub(super) fn alone(facts: &Facts, chat: &Chat, at: (&str, &str), t: &Tokens) -> Option<El> {
    let mut rows = chat.rows();
    let (Some(row), None, true) = (rows.next(), rows.next(), chat.whole()) else {
        return None;
    };
    let run = of(facts, at.1, chat, row).filter(|run| run.step.is_some())?;
    Some(LaunchCard::placed(card(&run, at, row, t), t))
}

pub(super) fn card(run: &FailedRun, (pane, session): (&str, &str), row: &Row, t: &Tokens) -> El {
    let key = format!("tile.{pane}.chat.failed.{}", row.id());
    let error = Some(text(row.value(), "message")).filter(|error| !error.is_empty());
    let error_key = format!("{key}.error");
    let card = LaunchCard::new(key.clone(), run.heading.clone());
    let card = match (&run.step, error) {
        (Some(step), error) => {
            let steps = Checklist::new(format!("{key}.steps"), "Steps").step(
                format!("{key}.step"),
                step.clone(),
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
                        KeyPlatform::current(),
                    ))
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                        super::talk::continue_click(state, &session, tx)
                    })
                    .build(t)
                    .key(format!("tile.{pane}.chat.retry")),
            )
        }
        false => card,
    };
    card.card(t).role("group").label(run.heading.clone())
}

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value.get(field).and_then(Value::as_str).unwrap_or_default()
}
