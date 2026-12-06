//! The strip under a chat that says how it stands: working and for how long, what waits for the
//! person, background jobs, whether it is live, and its model and spend.

use attn_client::{Chat, Connection, Facts, Live};
use attn_ui::Tokens;
use rune::El;
use serde_json::Value;

use crate::State;
use crate::settings::route::ChipWords;

pub(super) fn build(
    pane: &str,
    chat: &Chat,
    (facts, chip): (&Facts, Option<&ChipWords>),
    now_ms: i64,
    t: &Tokens,
) -> El {
    let state = chat.state().cloned().unwrap_or_default();
    let key = |part: &str| format!("tile.{pane}.chat.{part}");
    let mut said = Vec::new();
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
        said.push((key("live"), why, t.warning));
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
    said.push((key("status"), status, ink));
    if state.get("compacting").is_some() {
        said.push((key("compacting"), "Compacting".to_owned(), t.text_tertiary));
    }
    if let Some(error) = state
        .get("retry")
        .and_then(|r| r.get("error"))
        .and_then(Value::as_str)
    {
        said.push((key("retry"), format!("Retrying: {error}"), t.warning));
    }
    if let Some(why) = state.get("compactionFailed").and_then(Value::as_str) {
        said.push((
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
        said.push((key("inbox"), queued, t.text_secondary));
    }
    let jobs = state
        .get("jobs")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    if jobs > 0 {
        let jobs = format!(
            "{jobs} {} in the background",
            if jobs == 1 { "job" } else { "jobs" }
        );
        said.push((key("jobs"), jobs, t.text_secondary));
    }
    let mut aside = Vec::new();
    let model = chip.and_then(|chip| chip.said().model_and_effort());
    if let Some(model) = model.or_else(|| model_id(&state)) {
        aside.push((key("model"), model));
    }
    if let Some(tokens) = state.get("tokens").and_then(Value::as_f64) {
        aside.push((
            key("tokens"),
            crate::desktop::usage::compact_tokens(tokens as i64),
        ));
    }
    attn_ui::blocks::chat_state(key("state"), said, aside, t)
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

/// How long a run has worked, as the strip ticks it: seconds, then minutes and seconds.
fn elapsed(ms: i64) -> String {
    let seconds = (ms.max(0) / 1000) as u64;
    match seconds {
        0..60 => format!("{seconds}s"),
        _ => format!("{}m {}s", seconds / 60, seconds % 60),
    }
}

/// When the strip of a chat this window shows next changes on its own: the next second of a
/// run that works, while the window and its tiles are in view.
pub(crate) fn next_change(state: &State, now_ms: i64) -> Option<i64> {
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
            .and_then(|state| state.get("status"))
            .and_then(Value::as_str)
            == Some("working")
    });
    working.then(|| (now_ms / 1000 + 1) * 1000)
}
