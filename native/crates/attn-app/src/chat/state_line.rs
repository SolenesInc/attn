use attn_client::{Chat, Connection, Facts, Live};
use attn_ui::Tokens;
use attn_ui::blocks::{
    BackgroundTask, LiveCalls, LiveMark, chat_background_line, chat_background_list,
    chat_failure_bar, chat_live_card, chat_live_line, chat_meter,
};
use rune::{El, col};
use serde_json::Value;

use super::Tile;
use crate::State;

pub(super) fn live_card(
    (pane, session, bots_own): (&str, &str, bool),
    chat: &Chat,
    tile: &Tile,
    (now_ms, still): (i64, bool),
    t: &Tokens,
) -> Option<El> {
    let line = live_line((pane, session, bots_own), chat, tile, (now_ms, still), t);
    let background = background((pane, session), chat, tile, line.is_some(), now_ms, t);
    let sections: Vec<El> = line.into_iter().chain(background).collect();
    (!sections.is_empty()).then(|| chat_live_card(sections, t))
}

pub(super) fn background_tasks(chat: &Chat) -> &[Value] {
    chat.state()
        .and_then(|state| state.get("background"))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn background(
    (pane, session): (&str, &str),
    chat: &Chat,
    tile: &Tile,
    beside_live_line: bool,
    now_ms: i64,
    t: &Tokens,
) -> Option<El> {
    let running = background_tasks(chat);
    let open = tile.open.contains(&super::background_key(session));
    let task = |value: &Value| background_task((pane, session), tile, value, now_ms, t);
    let count = running.len();
    let key = format!("tile.{pane}.chat.background.said");
    let title = ("Running in the background".to_owned(), t.state_working);
    let line = match running {
        [] => return None,
        [only] => {
            let mut only = task(only);
            let since = only.since.take();
            let said = match beside_live_line {
                true => ("1 in the background".to_owned(), t.text_secondary),
                false => title,
            };
            return Some(chat_background_line(key, said, since, Some(only), None, t));
        }
        _ if beside_live_line => {
            let said = (format!("{count} in the background"), t.text_secondary);
            chat_background_line(key, said, None, None, Some(open), t)
        }
        [.., newest] => {
            let newest = (!open).then(|| BackgroundTask {
                since: None,
                acts: Vec::new(),
                ..task(newest)
            });
            let count = format!("{count} {}", background_noun(running));
            chat_background_line(key, title, Some(count), newest, Some(open), t)
        }
    };
    let session = session.to_owned();
    let line = line
        .key(format!("tile.{pane}.chat.background"))
        .label(match open {
            true => "Hide what runs in the background",
            false => "Show what runs in the background",
        })
        .description(crate::keymap::scoped_label(
            crate::keymap::ScopedCommand::ChatBackground,
            attn_ui::platform(),
        ))
        .on_press(move |state: &mut State| super::toggle_background(state, &session));
    Some(
        col()
            .w_full()
            .child(line)
            .children(open.then(|| chat_background_list(running.iter().map(task).collect(), t))),
    )
}

fn background_task(
    (pane, session): (&str, &str),
    tile: &Tile,
    value: &Value,
    now_ms: i64,
    t: &Tokens,
) -> BackgroundTask {
    let field = |name: &str| value.get(name).and_then(Value::as_str);
    let (kind, unnamed) = match field("kind") {
        Some("command") => (&attn_ui::icon::TERMINAL, "A command"),
        Some("agent") => (&attn_ui::icon::AGENT, "A subagent"),
        _ => (&attn_ui::icon::WORKING, "A task"),
    };
    let id = field("id").unwrap_or_default();
    let said = field("description").unwrap_or(unnamed);
    BackgroundTask {
        key: format!("tile.{pane}.chat.background.{id}"),
        kind,
        said: said.to_owned(),
        since: value.get("since").and_then(Value::as_f64).map(|since| {
            let since = crate::calendar::clock_or_day(since as i64, now_ms);
            format!("since {since}")
        }),
        acts: super::call_acts::buttons(
            (pane, session, id),
            "background",
            &super::call_acts::offered(value),
            said,
            tile.asked.contains_key(id),
            t,
        ),
    }
}

fn background_noun(running: &[Value]) -> &'static str {
    let all = |kind: &str| {
        running
            .iter()
            .all(|task| task.get("kind").and_then(Value::as_str) == Some(kind))
    };
    match () {
        _ if all("command") => "commands",
        _ if all("agent") => "subagents",
        _ => "tasks",
    }
}

fn live_line(
    (pane, session, bots_own): (&str, &str, bool),
    chat: &Chat,
    tile: &Tile,
    (now_ms, still): (i64, bool),
    t: &Tokens,
) -> Option<El> {
    let state = chat.state().filter(|_| tile.works(chat))?;
    let busy = |doing: &str| match state.get("since").and_then(Value::as_f64) {
        Some(since) => format!("{doing} for {}", elapsed(now_ms - since as i64)),
        None => doing.to_owned(),
    };
    let (status, ink, mark) =
        if let Some(since) = state.get("stoppingSince").and_then(Value::as_f64) {
            (
                format!("Stopping for {}", elapsed(now_ms - since as i64)),
                t.text_secondary,
                LiveMark::None,
            )
        } else {
            match state.get("status").and_then(Value::as_str) {
                Some("working") if super::approval::waits(tile) => {
                    ("Needs your OK".to_owned(), t.warning, LiveMark::None)
                }
                Some("working") if bots_own => return None,
                Some("working") => (
                    busy("Working"),
                    t.state_working,
                    if still {
                        LiveMark::Still
                    } else {
                        LiveMark::Moving
                    },
                ),
                Some("compacting") => (busy("Compacting"), t.state_working, LiveMark::None),
                _ => return None,
            }
        };
    let has_live = tile.live.current.is_some() || tile.live.thoughts > 0;
    let calls = has_live.then(|| LiveCalls {
        count: tile.live.count,
        failed: tile.live.failed,
        thoughts: tile.live.thoughts,
        thought: tile.live.latest_thought.clone(),
        current: tile
            .live
            .current
            .as_deref()
            .map(|current| super::rows::current_call(current, t)),
        open: tile.live.open,
    });
    let presses = calls.is_some();
    let line = chat_live_line(
        format!("tile.{pane}.chat.status"),
        status,
        ink,
        mark,
        calls,
        t,
    )
    .key(format!("tile.{pane}.chat.live_calls"));
    if !presses {
        return Some(line);
    }
    let label = match (tile.live.count > 0, tile.live.open) {
        (true, true) => "Hide calls",
        (true, false) => "Show calls",
        (false, true) => "Hide thoughts",
        (false, false) => "Show thoughts",
    };
    let session = session.to_owned();
    Some(
        line.label(label)
            .description(crate::keymap::scoped_label(
                crate::keymap::ScopedCommand::ChatCalls,
                attn_ui::platform(),
            ))
            .on_press(move |state: &mut State| super::toggle_live_calls(state, &session)),
    )
}

/// Whether what the app holds of the chat follows its owner, which also answers reads.
pub(super) fn is_live(facts: &Facts, chat: &Chat) -> bool {
    facts.connection == Connection::Connected && *chat.live() == Live::Watching
}

pub(super) fn offline_bar(pane: &str, chat: &Chat, facts: &Facts, t: &Tokens) -> Option<El> {
    if is_live(facts, chat) {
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
    Some(chat_failure_bar(
        format!("tile.{pane}.chat.live"),
        why,
        None,
        (None, None),
        Vec::new(),
        None,
        t,
    ))
}

pub(super) fn context_meter(pane: &str, chat: &Chat, t: &Tokens) -> Option<[El; 2]> {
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
    let working = crate::visibility::SurfaceVisibility::layout(state)
        .seen_by_the_person()
        .visible_panes(&state.facts)
        .into_iter()
        .any(|pane| {
            let session = pane.session_id.as_str();
            let Some(tile) = state.window.desk.chats.tiles.get(session) else {
                return false;
            };
            state
                .facts
                .chats
                .get(session)
                .filter(|chat| tile.works(chat))
                .and_then(|chat| chat.state())
                .filter(|chat_state| {
                    let stopping = chat_state
                        .get("stoppingSince")
                        .and_then(Value::as_f64)
                        .is_some();
                    let compacts =
                        chat_state.get("status").and_then(Value::as_str) == Some("compacting");
                    stopping
                        || !super::approval::waits(tile)
                            && (compacts || super::bot_of(&state.facts, session).is_none())
                })
                .is_some_and(|chat_state| {
                    chat_state
                        .get("stoppingSince")
                        .and_then(Value::as_f64)
                        .is_some()
                        || chat_state.get("since").and_then(Value::as_f64).is_some()
                })
        });
    working.then(|| (now_ms / 1000 + 1) * 1000)
}

pub(crate) fn next_change(state: &State, now_ms: i64, window_visible: bool) -> Option<i64> {
    let limits = crate::visibility::tiles_show(state, window_visible)
        .then(|| super::limits::change_at(state, now_ms))
        .flatten();
    working_next_change(state, now_ms, window_visible)
        .into_iter()
        .chain(limits)
        .chain(super::talk::next_change(state, now_ms, window_visible))
        .chain(state.window.accounts.next_reset(now_ms))
        .min()
}
