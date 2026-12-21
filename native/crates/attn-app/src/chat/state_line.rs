use attn_client::{Chat, Connection, Facts, Live, RowKind};
use attn_ui::Tokens;
use attn_ui::blocks::{chat_meter, chat_state, chat_state_aside, chat_state_part};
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
    let busy = |doing: &str| match state.get("since").and_then(Value::as_f64) {
        Some(since) => format!("{doing} for {}", elapsed(now_ms - since as i64)),
        None => doing.to_owned(),
    };
    let (status, ink) = match state.get("status").and_then(Value::as_str) {
        Some("working") if super::approval::waits(tile) => ("Needs your OK".to_owned(), t.warning),
        Some("working") => (busy("Working"), t.state_working),
        Some("compacting") => (busy("Compacting"), t.state_working),
        _ => ("Ready".to_owned(), t.text_tertiary),
    };
    said.push(chat_state_part(key("status"), status, ink));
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
    if let Some(meter) = meter(&state, key("meter"), t) {
        aside.push(meter);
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

fn meter(state: &Value, key: String, t: &Tokens) -> Option<El> {
    let count = |field: &str| state.get(field).and_then(Value::as_f64);
    let used = count("context")?;
    let window = count("contextWindow").filter(|window| *window > 0.0)?;
    let said = format!(
        "{} / {}",
        crate::desktop::usage::compact_count(used as i64),
        crate::desktop::usage::compact_count(window as i64)
    );
    let share = |tokens: f64| (tokens / window) as f32;
    Some(chat_meter(
        key,
        (share(used), count("compactThreshold").map(share)),
        said,
        t,
    ))
}

pub(super) fn names_a_model(chat: &Chat) -> bool {
    chat.state().and_then(model_id).is_some()
}

pub(crate) fn model_id(state: &Value) -> Option<String> {
    let model = state.get("model")?;
    let harness = model.get("harness").and_then(Value::as_str)?;
    let named = model
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or(harness);
    Some(match model.get("effort").and_then(Value::as_str) {
        Some(effort) => format!("{named} · {effort}"),
        None => named.to_owned(),
    })
}

pub(super) fn status_lane_label(chat: &Chat, tile: &Tile) -> Option<Option<String>> {
    let state = chat.state()?;
    if state.get("status").and_then(Value::as_str) != Some("working")
        || super::approval::waits(tile)
    {
        return None;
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
    let working = state.window.desk.chats.tiles.iter().any(|(session, tile)| {
        state
            .facts
            .chats
            .get(session)
            .filter(|_| !super::approval::waits(tile))
            .and_then(|chat| chat.state())
            .is_some_and(|state| {
                matches!(
                    state.get("status").and_then(Value::as_str),
                    Some("working" | "compacting")
                ) && state.get("since").and_then(Value::as_f64).is_some()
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
