use attn_client::RowKind;
use attn_ui::Tokens;
use attn_ui::blocks::{CHAT_MEASURE, MINIMAP_GUTTER, minimap_preview, minimap_tick};
use rune::{El, Tx, col, memo};
use serde_json::Value;

use super::{Item, Tile};
use crate::State;

const MIN_TURNS: usize = 2;
const TICK_STEP: f32 = 8.0;
const RAIL_MARGIN: f32 = 96.0;
const PROMPT_MAX_CHARS: usize = 120;
const REPLY_MAX_CHARS: usize = 240;

struct Turn {
    row_index: usize,
    row_key: String,
    prompt: String,
}

fn compact_markdown(source: &str, max_chars: usize) -> String {
    let cleaned: String = source
        .lines()
        .map(|line| {
            line.trim()
                .trim_start_matches(['#', '>', '-', '*', '`'])
                .trim()
        })
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        collapsed
    } else {
        let head: String = collapsed.chars().take(max_chars).collect();
        format!("{}…", head.trim_end())
    }
}

fn collect_turns(items: &[Item]) -> Vec<Turn> {
    let mut turns: Vec<Turn> = Vec::new();
    for (row_index, item) in items.iter().enumerate() {
        if !item.starts_turn() {
            continue;
        }
        turns.push(Turn {
            row_index,
            row_key: item.key.clone(),
            prompt: said_in_short(item.row.value()),
        });
    }
    turns
}

/// The words of a person's message on one line, or what it holds in place of words.
pub(super) fn said_in_short(message: &Value) -> String {
    let text = message
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let pictures = super::pictures::of(message).len();
    let prompt = compact_markdown(
        &super::composer_md::by_label(text, pictures),
        PROMPT_MAX_CHARS,
    );
    match pictures {
        _ if !prompt.is_empty() => prompt,
        0 => "User message".to_owned(),
        count => super::pictures::counted(count),
    }
}

/// `text`, the start of a person's message, on one line.
pub(super) fn words_in_short(text: &str) -> String {
    let pictures = text.matches("[Picture ").count();
    compact_markdown(
        &super::composer_md::by_label(text, pictures),
        PROMPT_MAX_CHARS,
    )
}

fn turn_reply(items: &[Item], start: usize, end: usize) -> Option<String> {
    items[start..end].iter().rev().find_map(|item| {
        if item.within.is_some() || item.aside || item.row.kind() != Some(RowKind::Assistant) {
            return None;
        }
        let text = item.row.value().get("text").and_then(Value::as_str)?;
        let reply = compact_markdown(text, REPLY_MAX_CHARS);
        (!reply.is_empty()).then_some(reply)
    })
}

fn bar_width(index: usize, hovered: Option<usize>) -> f32 {
    match hovered.map(|h| h.abs_diff(index)) {
        Some(0) => 24.0,
        Some(1) => 16.0,
        Some(2) => 10.0,
        _ => 8.0,
    }
}

fn has_gutter(viewport: Option<(u32, u32)>) -> Option<(f32, f32)> {
    let (w, h) = viewport?;
    let w = w as f32;
    let h = h as f32;
    let gutter = (w - CHAT_MEASURE) / 2.0;
    (gutter >= MINIMAP_GUTTER).then_some((gutter, h))
}

pub(super) fn build(pane: &str, session: &str, tile: &Tile, t: &Tokens) -> Option<El> {
    let (_, viewport_h) = has_gutter(tile.viewport)?;
    if tile
        .items
        .iter()
        .filter(|item| item.starts_turn())
        .take(MIN_TURNS)
        .count()
        < MIN_TURNS
    {
        return None;
    }
    let version = (
        tile.generation,
        tile.viewport,
        tile.row().map(str::to_owned),
        tile.minimap_hover,
        if tile.minimap_hover.is_some() {
            tile.revisions
        } else {
            0
        },
        *t,
    );
    Some(memo(
        format!("tile.{pane}.chat.minimap.memo"),
        version,
        || {
            let turns = collect_turns(&tile.items);
            let rail_max_h = (viewport_h - RAIL_MARGIN).max(64.0);
            let capacity = ((rail_max_h / TICK_STEP).floor() as usize).max(MIN_TURNS);
            let indices: Vec<usize> = if turns.len() <= capacity {
                (0..turns.len()).collect()
            } else {
                (0..capacity)
                    .map(|b| (b * (turns.len() - 1)) / (capacity - 1))
                    .collect()
            };
            let selected_idx = tile.row().and_then(|key| tile.at(key));
            let active_turn = match selected_idx {
                Some(at) => turns
                    .iter()
                    .rposition(|turn| turn.row_index <= at)
                    .unwrap_or(0),
                None => turns.len().saturating_sub(1),
            };
            let hovered = tile.minimap_hover.filter(|&h| h < indices.len());
            let mut ticks = Vec::with_capacity(indices.len());
            for (tick_idx, &turn_idx) in indices.iter().enumerate() {
                let turn = &turns[turn_idx];
                let pane_click = pane.to_owned();
                let session_click = session.to_owned();
                let row_key = turn.row_key.clone();
                let session_hover = session.to_owned();
                let tick = minimap_tick(
                    bar_width(tick_idx, hovered),
                    turn_idx == active_turn,
                    hovered == Some(tick_idx),
                    t,
                )
                .key(format!("tile.{pane}.chat.minimap.tick.{tick_idx}"))
                .role("button")
                .label(format!("Jump to turn {}: {}", turn_idx + 1, turn.prompt))
                .on_hover_change(move |state: &mut State, inside, tx: &mut Tx| {
                    set_hover(state, &session_hover, tick_idx, inside, tx)
                })
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    super::jump_to_turn_key(state, &pane_click, &session_click, &row_key, tx)
                });
                ticks.push(tick);
            }
            let rail_h = (ticks.len() as f32) * TICK_STEP;
            let rail_top = ((viewport_h - rail_h) / 2.0).max(16.0);
            let rail = col()
                .key(format!("tile.{pane}.chat.minimap"))
                .role("navigation")
                .label("Turn minimap")
                .absolute(12.0, rail_top)
                .children(ticks);
            let preview = hovered.map(|tick_idx| {
                let turn_idx = indices[tick_idx];
                let turn = &turns[turn_idx];
                let next_start = turns
                    .get(turn_idx + 1)
                    .map_or(tile.items.len(), |next| next.row_index);
                let reply = turn_reply(&tile.items, turn.row_index + 1, next_start);
                let y = (rail_top + tick_idx as f32 * TICK_STEP - 24.0)
                    .clamp(12.0, (viewport_h - 108.0).max(12.0));
                minimap_preview(
                    format!("tile.{pane}.chat.minimap.preview"),
                    turn.prompt.clone(),
                    reply,
                    t,
                )
                .absolute(48.0, y)
            });
            col()
                .pin(Some(0.0), Some(0.0), None, Some(0.0))
                .w(0.0)
                .child(rail)
                .children(preview)
        },
    ))
}

fn set_hover(state: &mut State, session: &str, tick: usize, inside: bool, tx: &mut Tx) {
    let chats = &mut state.window.desk.chats;
    let Some(tile) = chats.tiles.get_mut(session) else {
        tx.live_only();
        return;
    };
    let next = if inside {
        Some(tick)
    } else if tile.minimap_hover == Some(tick) {
        None
    } else {
        tile.minimap_hover
    };
    if tile.minimap_hover == next {
        tx.live_only();
        return;
    }
    tile.minimap_hover = next;
    chats.revision += 1;
}
