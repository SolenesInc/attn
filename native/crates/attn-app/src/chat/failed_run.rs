use attn_client::{Chat, Row, RowKind};
use attn_ui::Tokens;
use attn_ui::blocks::chat_failed_start;
use rune::El;
use serde_json::Value;

use super::failure::{NOT_STARTED, ends_on_card, said};
use crate::State;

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
            Some(RowKind::Card) | None => false,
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

/// The line of a failed start that a later start left behind.
pub(super) fn line(
    (pane, session, item): (&str, &str, &str),
    row: &Row,
    open: bool,
    t: &Tokens,
) -> El {
    let error = Some(said(row.value(), "details")).filter(|details| !details.is_empty());
    let (session, item) = (session.to_owned(), item.to_owned());
    let press = move |state: &mut State| super::fold_or_unfold(state, &session, &item);
    chat_failed_start(
        &format!("tile.{pane}.chat.failed.{}", row.id()),
        NOT_STARTED,
        error.map(str::to_owned),
        open,
        t,
        press,
    )
}

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value.get(field).and_then(Value::as_str).unwrap_or_default()
}
