use attn_client::{Chat, Connection, Facts, Live};
use attn_ui::Tokens;
use attn_ui::blocks::{LiveCalls, chat_live_line, chat_meter, chat_offline_banner};
use rune::{El, KeyPlatform};
use serde_json::Value;

use super::Tile;
use crate::State;

pub(super) fn live_line(
    (pane, session): (&str, &str),
    chat: &Chat,
    tile: &Tile,
    now_ms: i64,
    t: &Tokens,
) -> Option<El> {
    let state = chat.state()?;
    let busy = |doing: &str| match state.get("since").and_then(Value::as_f64) {
        Some(since) => format!("{doing} for {}", elapsed(now_ms - since as i64)),
        None => doing.to_owned(),
    };
    let (status, ink, spinning) = match state.get("status").and_then(Value::as_str) {
        Some("working") if super::approval::waits(tile) => {
            ("Needs your OK".to_owned(), t.warning, false)
        }
        Some("working") => (busy("Working"), t.state_working, true),
        Some("compacting") => (busy("Compacting"), t.state_working, false),
        _ => return None,
    };
    let calls = tile.live.current.as_ref().map(|current| LiveCalls {
        count: tile.live.count,
        failed: tile.live.failed,
        current: super::rows::current_call(current, t),
        open: tile.live.open,
    });
    let presses = calls.is_some();
    let line = chat_live_line(
        format!("tile.{pane}.chat.status"),
        status,
        ink,
        spinning,
        calls,
        t,
    )
    .key(format!("tile.{pane}.chat.live_calls"));
    if !presses {
        return Some(line);
    }
    let session = session.to_owned();
    Some(
        line.label(match tile.live.open {
            true => "Hide calls",
            false => "Show calls",
        })
        .description(crate::keymap::scoped_label(
            crate::keymap::ScopedCommand::ChatCalls,
            KeyPlatform::current(),
        ))
        .on_press(move |state: &mut State| super::toggle_live_calls(state, &session)),
    )
}

pub(super) fn offline_banner(pane: &str, chat: &Chat, facts: &Facts, t: &Tokens) -> Option<El> {
    let live = facts.connection == Connection::Connected && *chat.live() == Live::Watching;
    if live {
        return None;
    }
    let why = match chat.live() {
        Live::Ended(why) => format!("Not live: {why}"),
        Live::Away(outpost) => format!(
            "Not live: {} can't be reached",
            crate::desktop::host::outpost_name(outpost, &facts.outposts)
        ),
        Live::Watching | Live::Closed => "Not live: showing what this app held".to_owned(),
    };
    Some(chat_offline_banner(
        format!("tile.{pane}.chat.live"),
        why,
        t,
    ))
}

pub(super) fn context_meter(pane: &str, chat: &Chat, t: &Tokens) -> Option<El> {
    let state = chat.state()?;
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
        format!("tile.{pane}.chat.meter"),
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

fn elapsed(ms: i64) -> String {
    let seconds = (ms.max(0) / 1000) as u64;
    match seconds {
        0..60 => format!("{seconds}s"),
        _ => format!("{}m {}s", seconds / 60, seconds % 60),
    }
}

pub(super) fn working_tick(state: &State, now_ms: i64) -> Option<i64> {
    working_next_change(state, now_ms, true).map(|_| now_ms / 1000)
}

fn working_next_change(state: &State, now_ms: i64, window_visible: bool) -> Option<i64> {
    if !crate::visibility::tiles_show(state, window_visible) {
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

pub(crate) fn next_change(state: &State, now_ms: i64, window_visible: bool) -> Option<i64> {
    working_next_change(state, now_ms, window_visible)
        .into_iter()
        .chain(super::talk::next_change(state, now_ms, window_visible))
        .min()
}
