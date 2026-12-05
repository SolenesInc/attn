//! The strip under a chat that says how it stands: working and for how long, what waits for the
//! person, whether it is live, and its model and spend.

use attn_client::{Chat, Connection, Facts, Live, RowKind};
use attn_ui::Tokens;
use attn_ui::blocks::{chat_state, chat_state_aside, chat_state_part};
use attn_ui::system::{Button, Look, Size};
use rune::El;
use serde_json::Value;

use super::{Tile, Tiles};
use crate::State;
use crate::settings::route::ChipWords;

pub(super) fn build(
    (pane, session): (&str, &str),
    (chat, tile, tiles, facts, chip): (&Chat, &Tile, &Tiles, &Facts, Option<&ChipWords>),
    now_ms: i64,
    t: &Tokens,
) -> El {
    let state = chat.state().cloned().unwrap_or_default();
    let key = |part: &str| format!("tile.{pane}.chat.{part}");
    let mut said: Vec<El> = Vec::new();
    let live = facts.connection == Connection::Connected && *chat.live() == Live::Watching;
    if !live {
        let why = match chat.live() {
            Live::Ended(why) => format!("Not live: {why}"),
            Live::Away(outpost) => format!(
                "Not live: {} can't be reached",
                crate::desktop::host::outpost_name(outpost, &facts.outposts)
            ),
            Live::Watching | Live::Closed => "Not live: showing what this app held".to_owned(),
        };
        said.push(chat_state_part(key("live"), why, t.warning));
    }
    let approvals = state
        .get("approvals")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let status = match state.get("status").and_then(Value::as_str) {
        Some("working") => match state.get("since").and_then(Value::as_f64) {
            Some(since) => format!("Working for {}", elapsed(now_ms - since as i64)),
            None => "Working".to_owned(),
        },
        Some("waiting") if approvals == 1 => "Waiting for you: 1 approval".to_owned(),
        Some("waiting") if approvals > 1 => format!("Waiting for you: {approvals} approvals"),
        Some("waiting") => "Waiting for you".to_owned(),
        _ => "Ready".to_owned(),
    };
    let ink = match state.get("status").and_then(Value::as_str) {
        Some("working") => t.state_working,
        Some("waiting") => t.state_approval,
        _ => t.text_tertiary,
    };
    said.push(chat_state_part(key("status"), status, ink));
    if state.get("compacting").is_some() {
        said.push(chat_state_part(
            key("compacting"),
            "Compacting".to_owned(),
            t.text_tertiary,
        ));
    }
    if let Some(error) = state
        .get("retry")
        .and_then(|r| r.get("error"))
        .and_then(Value::as_str)
    {
        said.push(chat_state_part(
            key("retry"),
            format!("Retrying: {error}"),
            t.warning,
        ));
    }
    if let Some(why) = state.get("compactionFailed").and_then(Value::as_str) {
        said.push(chat_state_part(
            key("compaction"),
            format!("Compaction failed: {why}"),
            t.warning,
        ));
    }
    let queued = state
        .get("inbox")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    if queued > 0 {
        let queued = format!(
            "{queued} {} queued",
            if queued == 1 { "message" } else { "messages" }
        );
        said.push(chat_state_part(key("inbox"), queued, t.text_secondary));
    }
    let mut aside: Vec<El> = Vec::new();
    let detail_open = tiles
        .detail_menu
        .as_ref()
        .is_some_and(|(p, s)| p == pane && s == session);
    let (pane_detail, session_detail) = (pane.to_owned(), session.to_owned());
    aside.push(
        El::from(
            Button::new(tile.detail.label())
                .look(Look::Quiet)
                .size(Size::Compact)
                .expanded(detail_open)
                .on_press(move |state: &mut State| {
                    super::toggle_detail_menu(state, &pane_detail, &session_detail)
                })
                .build(t),
        )
        .key(key("detail"))
        .label(format!("Detail: {}", tile.detail.label())),
    );
    let model = chip.and_then(|chip| chip.said().model_and_effort());
    if let Some(model) = model.or_else(|| model_id(&state)) {
        aside.push(chat_state_aside(key("model"), model, t));
    }
    if let Some(tokens) = state.get("tokens").and_then(Value::as_f64) {
        aside.push(chat_state_aside(
            key("tokens"),
            crate::desktop::usage::compact_tokens(tokens as i64),
            t,
        ));
    }
    chat_state(key("state"), said, aside, t)
}

/// Whether the chat says which model it runs on.
pub(super) fn names_a_model(chat: &Chat) -> bool {
    chat.state().and_then(model_id).is_some()
}

/// The model as the chat names it, for a strip whose chip can't name it yet.
fn model_id(state: &Value) -> Option<String> {
    let model = state.get("model")?;
    let provider = model.get("provider").and_then(Value::as_str)?;
    let named = model
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or(provider);
    Some(match model.get("effort").and_then(Value::as_str) {
        Some(effort) => format!("{named} · {effort}"),
        None => named.to_owned(),
    })
}

pub(super) fn status_lane_label(chat: &Chat) -> Option<Option<String>> {
    let state = chat.state()?;
    let working = state.get("status").and_then(Value::as_str) == Some("working");
    let compacting = state.get("compacting").is_some();
    let retry = state
        .get("retry")
        .and_then(|r| r.get("error"))
        .and_then(Value::as_str);
    if !working && !compacting && retry.is_none() {
        return None;
    }
    if compacting {
        return Some(Some("Compacting…".to_owned()));
    }
    if let Some(err) = retry {
        return Some(Some(format!("Retrying: {err}")));
    }
    if let Some(last) = chat.rows().next_back() {
        let v = last.value();
        match last.kind() {
            Some(RowKind::Reasoning) => return Some(None),
            Some(RowKind::Assistant)
                if v.get("streaming").and_then(Value::as_bool) == Some(true) =>
            {
                return Some(None);
            }
            Some(RowKind::Call) if v.get("status").and_then(Value::as_str) == Some("running") => {
                let verb = super::rows::verb(
                    v.get("kind").and_then(Value::as_str).unwrap_or_default(),
                    v.get("name").and_then(Value::as_str).unwrap_or_default(),
                    "running",
                );
                let label = match v.get("subject").and_then(Value::as_str) {
                    Some(subject) if !subject.is_empty() => format!("{verb} {subject}…"),
                    _ => format!("{verb}…"),
                };
                return Some(Some(label));
            }
            _ => {}
        }
    }
    Some(Some("Working…".to_owned()))
}

fn elapsed(ms: i64) -> String {
    let seconds = (ms.max(0) / 1000) as u64;
    match seconds {
        0..60 => format!("{seconds}s"),
        _ => format!("{}m {}s", seconds / 60, seconds % 60),
    }
}

pub(super) fn working_tick(state: &State, now_ms: i64) -> Option<i64> {
    working_next_change(state, now_ms).map(|_| now_ms / 1000)
}

fn working_next_change(state: &State, now_ms: i64) -> Option<i64> {
    let tiles_show =
        state.window.tile.is_some() || state.window.view == crate::shell::View::Desktop;
    if state.hidden || !tiles_show {
        return None;
    }
    let working = state.window.desk.chats.tiles.keys().any(|session| {
        state
            .facts
            .chats
            .get(session)
            .and_then(|chat| chat.state())
            .is_some_and(|state| {
                state.get("status").and_then(Value::as_str) == Some("working")
                    && state.get("since").and_then(Value::as_f64).is_some()
            })
    });
    working.then(|| (now_ms / 1000 + 1) * 1000)
}

pub(crate) fn next_change(state: &State, now_ms: i64) -> Option<i64> {
    working_next_change(state, now_ms)
        .into_iter()
        .chain(super::talk::next_change(state, now_ms))
        .min()
}
