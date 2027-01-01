use std::collections::HashMap;
use std::rc::Rc;

use attn_protocol::{Ask, AskAnswer, AskQuestion, AskThread, Session};
use attn_ui::blocks::{
    Block, Byline, Disclosure, Inline, List, Popover, Reader, Section, Sheet, Stack,
};
use attn_ui::system::{
    AskChip, Button, Choice, ChoicePill, DotShape, DotSize, FieldState, IconSize, ListRow,
    LongText, Look, Reading, Size, TextInput, Tone, Type, answers, area_box, attention, checks,
    count_badge, dot, drop_overlay, file_chip, file_kind, file_size, icon_button, image_tile,
    keycaps, keys_hint, line_box, number_box, pills, read_as, tag, words,
};
use attn_ui::{Frame, Tokens, glyph};
use rune::{El, Image, Key, KeyEvent, PointerPress, Side, SurfaceFit, Tx, col, row};
use rune_kit::{CodeFrame, Markdown};

use super::inline::Line;
use super::place::At;
use super::{Chip, Item, Kind, Lists, Owner, Stop, attach, questions};
use crate::State;
use crate::browser::PageId;
use crate::desktop::header_pop::{self, Pop, What};
use crate::files::place::{self, From, Thing};
use crate::keymap::Press;
use crate::markdown::{self, ids, images, links};
use crate::references::{Hit, Ids, OpensLink, Subject, Text};
use crate::sidebar::queue;
use crate::uploads::{File, TILE};

pub(super) const SNOOZE: &str = "asks.snooze";
const OPEN_SEED: &str = "asks.open-seed";
const LIST: &str = "asks.list";
pub(crate) const ASK_VIEW: &str = "asks.ask";

/// The list rail's width and the reading column's measure, as the person chose them from the
/// asks sheet's third prototype. The answers and a list's code run to the measure, and lines of
/// prose stop at a document's. Tables and pictures take the column the rail leaves.
const RAIL_W: f32 = 264.0;
const MEASURE: f32 = 620.0;
/// The narrowest the question's column gets beside an open panel: the measure and the body's
/// insets. Past it, the question and the panel share the room the rail leaves evenly, so the
/// question's tables and pictures grow with the window too.
const QUESTION_W: f32 = MEASURE + 32.0;
/// The narrowest sheet that sets its list beside the ask: the rail and 420 points of ask, the
/// least the drawer it replaced read an ask in. A narrower sheet lists the asks over the ask.
const BESIDE_LEAST: f32 = RAIL_W + 420.0;
/// The narrowest the panel reads a seed's page or a document in, the least an ask reads in.
const PANEL_LEAST: f32 = 420.0;
/// How much of the list over the ask shows before it scrolls: two and a half groups of one ask,
/// each the room above it, its byline and a one-line row, so it reads as a list that goes on
/// and leaves the sheet to the ask it shows.
const SHOWN_ASKS: f32 = 2.5;

pub(super) fn choice_key(question: &str, i: usize) -> String {
    format!("asks.q.{question}.choice.{i}")
}

pub(super) fn other_key(question: &str) -> String {
    format!("asks.q.{question}.other.field")
}

pub(super) fn condition_key(question: &str) -> String {
    format!("asks.q.{question}.condition.field")
}

pub(super) fn add_condition_key(question: &str) -> String {
    format!("asks.q.{question}.condition")
}

pub(super) fn suggestion_key(question: &str) -> String {
    format!("asks.q.{question}.suggestion")
}

pub(super) fn proposal_key(question: &str) -> String {
    format!("asks.q.{question}.proposal")
}

pub(super) fn proposed_key(question: &str) -> String {
    format!("asks.q.{question}.proposed")
}

pub(super) const PROPOSED: &str = "Proposed by the page";

pub(super) fn restore_key(question: &str) -> String {
    format!("asks.q.{question}.restore")
}

pub(super) fn drop_key(question: &str) -> String {
    format!("asks.q.{question}.drop")
}

pub(super) fn text_key(question: &str) -> String {
    format!("asks.q.{question}.text.field")
}

pub(super) fn number_key(question: &str) -> String {
    format!("asks.q.{question}.number.field")
}

fn number_hint_key(question: &str) -> String {
    format!("asks.q.{question}.hint")
}

fn number_error_key(question: &str) -> String {
    format!("asks.q.{question}.error")
}

pub(super) const NOTE: &str = "asks.note.field";
pub(super) const ADD_NOTE: &str = "asks.note.add";
pub(super) const ATTACH: &str = "asks.attach";

pub(super) fn remove_file_key(file: &str) -> String {
    format!("asks.file.{file}.remove")
}
const QUOTE: &str = "asks.quote";
pub(super) const FOLLOW_UP: &str = "asks.follow-up.field";

fn scoped_label(command: crate::keymap::ScopedCommand) -> String {
    crate::keymap::scoped_label(command, attn_ui::platform())
}

fn send_chord() -> &'static str {
    if attn_ui::platform() == rune::KeyPlatform::Mac {
        "⌘↩"
    } else {
        "Ctrl+↩"
    }
}

pub(crate) fn sheet(state: &State, t: &Tokens, scale: f32) -> El {
    let lists = Lists::of(&state.facts, state.window.now_ms);
    let live = lists.live.len();
    let replied = lists.replied.len();
    let asks = &state.window.asks;
    let items = lists.shown(asks.show_replied);
    let shown = state.shown_ask().map(|(id, _)| id);
    let quoting = shown.as_ref().is_some_and(|id| {
        items
            .iter()
            .any(|i| &i.ask.id == id && i.ask.reply.is_none())
    });
    let close = icon_button("asks.close", "Close asks", glyph::TIMES, IconSize::Large)
        .on_press(super::close)
        .build(t);
    let mut rail = Sheet::new("asks.rail", "Asks");
    if live > 0 {
        rail = rail.badge(
            count_badge(live, t.accent, attn_ui::ink_on(t.accent, t))
                .key("asks.count")
                .role("status")
                .label(format!("{live} open")),
        );
    }
    let rail = rail
        .aside(replied_toggle(replied, asks.show_replied, t))
        .close(close);
    let [window_w, window_h] = state.pictures.window;
    let inset = attn_ui::blocks::Surface::under_bar_inset();
    let (wide, tall) = (
        window_w - 2.0 * inset,
        window_h - crate::shell::TITLE_BAR_HEIGHT - 2.0 * inset,
    );
    let beside_panel = shown
        .as_deref()
        .and_then(|id| super::panel::view(state, id, scale, t));
    let artifact_wide = super::panel::wide(state);
    let beside = match beside_panel {
        Some(_) => wide >= RAIL_W + QUESTION_W + PANEL_LEAST,
        None => wide >= BESIDE_LEAST,
    };
    let question_w = QUESTION_W
        .max((wide - RAIL_W) / 2.0)
        .min((wide - PANEL_LEAST).max(wide / 2.0));
    let panel = column();
    let frame = col()
        .key("asks.frame")
        .role("dialog")
        .label("Asks")
        .modal_tx(true, leave)
        .w_full()
        .h_full();
    let frame = around_column(frame);
    let now_ms = state.window.now_ms;
    let (frame, panel) = match shown.and_then(|id| items.iter().position(|i| i.ask.id == id)) {
        None => {
            let rail = rail.push(empty(replied, asks.show_replied, t));
            let rail = if items.is_empty() {
                rail
            } else {
                rail.push(list(state, &items, "", now_ms, t).build(t))
            };
            (frame, panel.child(rail.fits(tall).build(t)))
        }
        Some(at) if beside => {
            let item = &items[at];
            let rail = rail
                .fill(col().child(list(state, &items, &item.ask.id, now_ms, t).scrolling(t)))
                .build(t)
                .grow(0.0)
                .w(RAIL_W)
                .min_w(RAIL_W)
                .border_sides([0.0, 1.0, 0.0, 0.0], t.border_subtle);
            let reading = reading(
                state,
                item,
                Stands::Dialog {
                    several: items.len() > 1,
                },
                t,
            );
            let panes = row().w_full().h_full();
            let panes = match beside_panel {
                Some(beside) if artifact_wide => {
                    panes.child(beside.grow(1.0).flex_basis(0.0).min_w(0.0))
                }
                Some(beside) => panes
                    .child(rail)
                    .child(reading.grow(0.0).w(question_w).min_w(question_w))
                    .child(beside.grow(1.0).flex_basis(0.0).min_w(0.0)),
                None => panes
                    .child(rail)
                    .child(reading.grow(1.0).flex_basis(0.0).min_w(0.0)),
            };
            (frame, panel.h_full().child(panes))
        }
        Some(at) => {
            let item = &items[at];
            let floor = ListRow::two_line_height();
            let rows = ListRow::attributed_stride() * SHOWN_ASKS;
            let list = list(state, &items, &item.ask.id, now_ms, t)
                .scrolling_up_to(rows, t)
                .shrink()
                .min_h(floor);
            let (blocks, has_commands) = article(state, item, &At::panel(&item.ask.id), None, t);
            let stacked = rail
                .top(list)
                .top_floor(floor)
                .keeps_room(rows)
                .article(ASK_VIEW, Line::plain(&item.ask.subject))
                .watched(read_by_keys)
                .push(Block::custom("asks.header.block", header(state, item, t)))
                .push_all(blocks)
                .footer(footer(
                    state,
                    item,
                    Stands::Dialog {
                        several: items.len() > 1,
                    },
                    has_commands,
                    t,
                ))
                .build(t);
            let shown = match beside_panel {
                Some(beside) if artifact_wide => row()
                    .w_full()
                    .h_full()
                    .child(beside.grow(1.0).flex_basis(0.0).min_w(0.0)),
                Some(beside) => row()
                    .w_full()
                    .h_full()
                    .child(stacked.grow(0.0).w(question_w).min_w(question_w))
                    .child(beside.grow(1.0).flex_basis(0.0).min_w(0.0)),
                None => stacked,
            };
            (frame, panel.h_full().child(shown))
        }
    };
    let panel = Frame::dialog(t).draw_clipped(over_column(state, panel, quoting, t));
    let frame = frame
        .child(ids::pointed(panel, ids::Cards::Sessions))
        .children(header_pop::in_sheet(state, t));
    crate::shell::under_title_bar("asks.layer", frame, t)
}

/// Where an ask shows: in the dialog, beside or under the list, or in its agent's tile.
#[derive(Clone, Copy)]
enum Stands {
    Dialog { several: bool },
    Tile { more: usize },
}

/// What holds an ask and its panel, in the dialog and in a tile, and hears their keys.
fn column() -> El {
    col()
        .key(super::SHEET)
        .role("group")
        .label("Asks")
        .focusable(true)
        .tab_index(-1)
        .no_focus_ring()
        .on_key(sheet_key)
        .on_selection_change(|state: &mut State, change, _: &mut Tx| {
            state.window.asks.quotable = change
                .selection()
                .filter(|_| !change.dragging())
                .and_then(|s| s.texts().iter().find(|t| t.is_selected()))
                .map(|t| keyed_path(t.path()));
        })
        .on_drop_files(
            |state: &mut State, paths: &[std::path::PathBuf], _: &mut Tx| {
                state.window.asks.dropping = false;
                super::drop_on_sheet(state, paths);
            },
        )
        .on_drop_hover(|state: &mut State, over: bool, _: &mut Tx| {
            state.window.asks.dropping = over && matches!(state.shown_ask(), Some((_, false)));
        })
        .w_full()
}

fn around_column(frame: El) -> El {
    frame
        .on_press_within(|state: &mut State, tx: &mut Tx| {
            crate::browser::asks_page_lets_go(state, tx)
        })
        .on_key_preview(|state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            if ev.key == Key::Tab && state.window.ephemeral.focus.asks_webview() {
                crate::browser::asks_page_lets_go(state, tx);
            }
            false
        })
        .on_paste_content(super::paste_on_sheet)
}

/// Quote beside a selection in the ask, and where a dragged file lands.
fn over_column(state: &State, column: El, quoting: bool, t: &Tokens) -> El {
    let asks = &state.window.asks;
    let quote =
        (asks.quotable.as_deref().filter(|_| quoting)).and_then(|text| quote_button(text, t));
    let drop = (asks.dropping).then(|| drop_overlay("asks.drop", drop_said(state), t));
    column.children(quote).children(drop)
}

/// The scrolling text of an ask: it keeps its place, and the keys scroll it while they are at it.
fn read_by_keys(ask: El) -> El {
    crate::places::keeps_place(ask, ASK_VIEW)
        .scroll_anchor()
        .focusable(true)
        .tab_index(-1)
        .no_focus_ring()
}

fn reading(state: &State, item: &Item<'_>, stands: Stands, t: &Tokens) -> El {
    let (blocks, has_commands) = article(state, item, &At::panel(&item.ask.id), Some(MEASURE), t);
    let sheet = Sheet::new("asks.reading", Line::plain(&item.ask.subject));
    let sheet = match stands {
        Stands::Dialog { .. } => sheet.head(header(state, item, t)),
        Stands::Tile { .. } => sheet.headless(),
    };
    sheet
        .article(ASK_VIEW, Line::plain(&item.ask.subject))
        .watched(read_by_keys)
        .measure(MEASURE)
        .push_all(blocks)
        .footer(footer(state, item, stands, has_commands, t))
        .build(t)
}

/// The ask that the tile of its agent shows instead of the agent, `width` points wide.
pub(crate) fn in_tile(state: &State, width: f32, scale: f32, t: &Tokens) -> Option<El> {
    let (ask, _) = super::tile::on_screen(state)?;
    let item = Item::of(ask, &state.facts);
    let more = super::tile::waiting_besides(state, &ask.id);
    let reading = reading(state, &item, Stands::Tile { more }, t);
    let panel = super::panel::view(state, &ask.id, scale, t);
    let fills = |pane: El| pane.grow(1.0).flex_basis(0.0).min_w(0.0).min_h(0.0);
    let panes = match panel {
        Some(panel) if super::panel::wide(state) => row().child(fills(panel)),
        Some(panel) if width >= QUESTION_W + PANEL_LEAST => {
            let question_w = QUESTION_W.max(width / 2.0).min(width - PANEL_LEAST);
            row()
                .child(reading.grow(0.0).w(question_w).min_w(question_w))
                .child(fills(panel))
        }
        Some(panel) => col()
            .child(fills(reading))
            .child(fills(panel).border_sides([1.0, 0.0, 0.0, 0.0], t.border_subtle)),
        None => row().child(fills(reading)),
    };
    let held = column()
        .grow(1.0)
        .min_h(0.0)
        .child(panes.w_full().grow(1.0).min_h(0.0));
    let held = over_column(state, held, ask.reply.is_none(), t);
    let frame = col().key("asks.frame").w_full().grow(1.0).min_h(0.0);
    Some(around_column(frame).child(ids::pointed(held, ids::Cards::Sessions)))
}

fn replied_toggle(replied: usize, on: bool, t: &Tokens) -> El {
    let help = if on {
        "Hide the asks you replied to or dismissed in the last day (r)"
    } else {
        "Show the asks you replied to or dismissed in the last day (r)"
    };
    let said = if replied > 0 {
        format!("Replied {replied}")
    } else {
        "Replied".to_owned()
    };
    Button::new(said)
        .size(Size::Compact)
        .look(Look::Quiet)
        .chosen(on)
        .help(help)
        .on_press(toggle_replied)
        .build(t)
        .key("asks.replied")
        .into()
}

fn empty(replied: usize, showing: bool, t: &Tokens) -> Block {
    let replies = match (replied, showing) {
        (0, _) | (_, true) => None,
        (1, _) => Some("r shows the one you closed in the last day".to_owned()),
        (n, _) => Some(format!("r shows the {n} you closed in the last day")),
    };
    let said = if replied > 0 {
        "All done."
    } else {
        "No open asks."
    };
    Block::custom(
        "asks.empty.block",
        Stack::tight()
            .key("asks.empty")
            .w_full()
            .child(words(said, Type::Body, t.text_tertiary).wrap())
            .child(
                words(
                    "When an agent asks or tells you something, it lands here.",
                    Type::Small,
                    t.text_tertiary,
                )
                .wrap(),
            )
            .children(replies.map(|r| words(r, Type::Small, t.text_tertiary).wrap())),
    )
}

fn list(state: &State, items: &[Item<'_>], shown: &str, now_ms: i64, t: &Tokens) -> List {
    let replied = items.iter().any(|i| i.ask.reply.is_some());
    let live_end = items
        .iter()
        .position(|i| i.snoozed_until.is_some() || i.ask.reply.is_some())
        .unwrap_or(items.len());
    let snoozed_end = items[live_end..]
        .iter()
        .position(|i| i.ask.reply.is_some())
        .map_or(items.len(), |n| live_end + n);
    let mut live = Vec::new();
    push_groups(state, &items[..live_end], shown, now_ms, &mut live, t);
    let mut put_away = Vec::new();
    if live_end < snoozed_end {
        put_away.push(divider("asks.list.snoozed", live.is_empty(), "Snoozed", t));
        push_groups(
            state,
            &items[live_end..snoozed_end],
            shown,
            now_ms,
            &mut put_away,
            t,
        );
    }
    if snoozed_end < items.len() {
        let first = live.is_empty() && put_away.is_empty();
        put_away.push(divider(
            "asks.list.replied",
            first,
            "Replied or dismissed in the last day",
            t,
        ));
        for (at, item) in items[snoozed_end..].iter().enumerate() {
            let key = format!("asks.reply.{}", item.ask.id);
            let group = std::slice::from_ref(item);
            put_away.push(group_block(state, group, &key, at == 0, shown, now_ms, t));
        }
    }
    let label = if replied {
        "Open and replied asks"
    } else {
        "Open asks"
    };
    List::new(LIST, label)
        .listbox()
        .unruled()
        .rows(live)
        .foot(put_away)
}

fn push_groups(
    state: &State,
    section: &[Item<'_>],
    shown: &str,
    now_ms: i64,
    rows: &mut Vec<El>,
    t: &Tokens,
) {
    for (at, group) in section.chunk_by(|a, b| a.owner == b.owner).enumerate() {
        let key = format!("asks.group.{}", group[0].owner.key());
        rows.push(group_block(state, group, &key, at == 0, shown, now_ms, t));
    }
}

fn group_block(
    state: &State,
    group: &[Item<'_>],
    key: &str,
    first: bool,
    shown: &str,
    now_ms: i64,
    t: &Tokens,
) -> El {
    let current = group.iter().any(|i| i.ask.id == shown);
    let (mark, byline) = byline(state, group, key, current, now_ms, t);
    let ask_rows = group
        .iter()
        .map(|item| list_row(item, item.ask.id == shown, now_ms, t));
    ListRow::attributed(format!("{key}.block"), first, mark, byline, ask_rows)
}

fn group_title(item: &Item<'_>) -> String {
    match &item.owner {
        Owner::UntendedSeed(seed) => {
            let name = item
                .ask
                .seed_title
                .as_deref()
                .filter(|title| !title.is_empty())
                .or(item.ask.seed_slug.as_deref().filter(|s| !s.is_empty()))
                .unwrap_or(seed.as_str());
            format!("{name} · no agent")
        }
        _ => item.from.clone(),
    }
}

fn byline(
    state: &State,
    group: &[Item<'_>],
    key: &str,
    current: bool,
    now_ms: i64,
    t: &Tokens,
) -> (Option<El>, El) {
    let first = &group[0];
    let title = group_title(first);
    let count = group.len();
    let label = if count > 1 {
        format!("{title}, {count} asks")
    } else {
        title.clone()
    };
    let resting = first.snoozed_until.is_some() || first.ask.reply.is_some();
    let ink = match (resting, current) {
        (true, _) => t.text_dimmed,
        (false, true) => t.text_secondary,
        (false, false) => t.text_tertiary,
    };
    let owed = !resting && first.holder.is_some_and(|s| s.turn_owed == Some(true));
    let until = first
        .snoozed_until
        .map(|until| format!("until {}", queue::wake_time_short(Some(until), now_ms)));
    let said = Byline::new()
        .push(
            words(title, Type::Small, ink)
                .a11y_hidden()
                .single_line()
                .truncate()
                .shrink()
                .min_w(0.0),
        )
        .push_all(until.map(|until| words(until, Type::Small, ink).single_line()))
        .build(t);
    let line = row()
        .key(key)
        .role("heading")
        .label(label)
        .w_full()
        .min_w(0.0)
        .items_center()
        .child(said.grow(1.0))
        .children(owed.then(|| dot(t.accent, DotShape::Filled, DotSize::Small)));
    let mark = match (first.holder, &first.owner) {
        (Some(session), _) => Some(
            crate::sidebar::lead(
                state,
                key,
                &crate::sidebar::AgentRow::of(session, &state.facts, false),
                crate::sidebar::logos(state),
                None,
            )
            .build(t.bg_panel, t),
        ),
        (None, Owner::Crew(_)) => Some(dot(t.state_idle, DotShape::Filled, DotSize::Small)),
        (None, Owner::Waiting(_)) => Some(dot(t.text_tertiary, DotShape::Hollow, DotSize::Small)),
        (None, _) => None,
    };
    (mark, line)
}

fn divider(key: &str, first: bool, said: &'static str, t: &Tokens) -> El {
    ListRow::section_note(key, first, said, t).role("listitem")
}

fn list_row(item: &Item<'_>, selected: bool, now_ms: i64, t: &Tokens) -> El {
    let ask = item.ask;
    let default = super::default_of(ask)
        .filter(|_| ask.reply.is_none())
        .map(|due| {
            format!(
                "default {}",
                queue::wake_time_short(Some(&due.due_at), now_ms)
            )
        });
    let until = item
        .snoozed_until
        .map(|until| format!("until {}", queue::wake_time_short(Some(until), now_ms)));
    let mut said = vec![item.from.clone(), Line::plain(&ask.subject)];
    if item.questions > 1 {
        said.push(format!("{} questions", item.questions));
    }
    said.extend(default.iter().cloned());
    said.extend(until);
    if ask.reply.is_some() {
        said.push(
            if super::dismissed(ask) {
                "dismissed"
            } else {
                "replied"
            }
            .into(),
        );
    }
    let waiting = ask.reply.is_none()
        && item.snoozed_until.is_none()
        && item.holder.is_some_and(|s| s.turn_owed == Some(true));
    if waiting {
        said.push("Waiting on you".into());
    }
    let age = queue::turn_age(Some(super::age_from(ask)), now_ms);
    let id = ask.id.clone();
    let row = ListRow::new(
        format!("asks.row.{}", ask.id),
        format!("{} {age}", said.join(" · ")),
    )
    .role("option")
    .unfocusable()
    .title(Line::plain(&ask.subject))
    .compact();
    let row = match default {
        Some(default) => row.subtitle(default, t),
        None => row,
    };
    row.aside(words(age, Type::Mono, t.text_tertiary))
        .selected(selected)
        .dimmed(ask.reply.is_some() || item.snoozed_until.is_some())
        .build(t)
        .a11y_value(if selected { "current" } else { "" })
        .on_press(move |state: &mut State, tx: &mut Tx| {
            state.window.asks.selected = Some(id.clone());
            state.window.asks.error = None;
            super::follow(state, tx);
        })
}

struct Prose<'a> {
    ids: &'a ids::Ids,
    measure: Option<f32>,
    pictures: Rc<HashMap<String, Option<Image>>>,
    pictures_revision: u64,
    readings: &'a markdown::Readings,
    at: &'a At,
    document: links::Document,
    t: &'a Tokens,
}

impl<'a> Prose<'a> {
    fn of(
        state: &'a State,
        ask: &'a Ask,
        at: &'a At,
        measure: Option<f32>,
        t: &'a Tokens,
    ) -> Prose<'a> {
        Prose {
            ids: &state.readings.ids,
            measure,
            pictures: state.pictures.of_ask(&ask.id),
            pictures_revision: state.pictures.revision,
            readings: &state.readings,
            at,
            document: links::Document {
                view: at.key(ASK_VIEW),
                ..document(state, ask, at.from())
            },
            t,
        }
    }

    fn document(&self) -> links::Document {
        self.document.clone()
    }

    /// The ids its text shows, whose letters copy. Opening one from the panel gives the sheet the
    /// keyboard, as following a link does.
    fn references(&self) -> Option<Text> {
        let text = self.at.copies_ids().then(|| self.document.references())?;
        if !self.at.in_panel() {
            return Some(text);
        }
        let opens = text.opens.clone();
        let opens: OpensLink = Rc::new(
            move |state: &mut State, href: &str, hit: &Hit, tx: &mut Tx| {
                tx.focus_and_reveal(super::SHEET, false);
                opens(state, href, hit, tx);
            },
        );
        Some(Text { opens, ..text })
    }

    /// The presses of a control that shows lines of its own, which a mark in them opens once one
    /// of them is `linked`.
    fn or_mark(
        &self,
        linked: bool,
        press: impl Fn(&mut State, &mut Tx) + 'static,
    ) -> impl Fn(&mut State, &mut Tx) + 'static {
        let press: Rc<dyn Fn(&mut State, &mut Tx)> = Rc::new(press);
        let marks = self.references().filter(|_| linked).map(|text| {
            let press = press.clone();
            text.or_mark(move |state: &mut State, tx: &mut Tx| press(state, tx))
        });
        move |state: &mut State, tx: &mut Tx| match &marks {
            Some(marks) => marks(state, tx),
            None => press(state, tx),
        }
    }

    /// A line that stands alone, outside any control.
    fn standing(&self, line: Line) -> (String, impl FnOnce(El) -> El + 'static) {
        let (words, _, marked) = self.acting(line, true);
        (words, marked)
    }

    /// Words of a choice. One that `answers` acts on the marks in them itself.
    fn choice(
        &self,
        words: &str,
        answers: bool,
    ) -> (String, bool, impl FnOnce(El) -> El + 'static) {
        self.acting(Line::of(words, self.ids), !answers)
    }

    fn acting(&self, line: Line, alone: bool) -> (String, bool, impl FnOnce(El) -> El + 'static) {
        let references = self.references();
        let (words, linked, marked) = self.drawn(line);
        (words, linked, move |el: El| {
            let el = marked(el);
            match references.filter(|_| linked && alone) {
                Some(text) => text.marks(el),
                None => el,
            }
        })
    }

    fn drawn(&self, line: Line) -> (String, bool, impl FnOnce(El) -> El + 'static) {
        let (t, ids, at) = (*self.t, self.ids.clone(), self.at.clone());
        let (document, references) = (self.document(), self.references());
        let (words, linked) = (line.text.clone(), line.has_links());
        (words, linked, move |el: El| {
            let el = line.drawn(el, &ids, &t);
            if !linked {
                return el;
            }
            let el = match &references {
                Some(text) => text.clone().keys(el),
                None => el,
            };
            let (pressed, pressing) = (document.clone(), references.clone());
            el.on_link(move |state: &mut State, href: &str, tx: &mut Tx| {
                press_link(state, &at, (&pressed, &pressing), href, tx)
            })
            .on_link_secondary(move |_: &mut State, href: &str, at, tx: &mut Tx| {
                link_menu((&document, &references), href, at, tx)
            })
        })
    }

    fn markdown(&self, place: &str, source: &str) -> El {
        self.reading(place, source, (), |card, _| card)
    }

    fn reading(
        &self,
        place: &str,
        source: &str,
        extra: impl std::hash::Hash,
        framed: impl Fn(El, &CodeFrame<'_>) -> El + 'static,
    ) -> El {
        let place = self.at.key(place);
        let width = self.readings.width(&place);
        let view = format!("{ASK_VIEW}/{}/{place}", self.at.ask);
        let copied = self.readings.copied_in(&view);
        let version = (
            source,
            self.measure.map(f32::to_bits),
            self.pictures_revision,
            width,
            copied,
            *self.t,
            extra,
        );
        let key = format!("{place}.reading");
        let read = markdown::memo_reading(key, &self.document, version, |document| {
            let document = document.clone();
            let bars = format!("{place}.");
            let (t, at) = (*self.t, self.at.clone());
            let read = Markdown::new(source)
                .dialect(attn_ui::markdown::DIALECT)
                .input_transform(attn_ui::markdown::as_written(source))
                .selectable(true)
                .scroll_wide(true)
                .code_frame(move |card, frame| {
                    framed(markdown::with_copy(card, frame, &view, copied, &t), frame)
                });
            let style = attn_ui::system::read_alone_style(self.t.text_secondary, self.t);
            let width = width.map(|w| w as f32);
            let attn_ui::system::Laid { style, widest } = match self.measure {
                Some(measure) => attn_ui::system::laid_out_as_set(style, measure, width, self.t),
                None => attn_ui::system::laid_across(attn_ui::system::laid_out(style, None, width)),
            };
            let read = markdown::diagrams(read, bars, &style, self.t);
            let read = markdown::pictured(read, &document, self.pictures.clone(), self.t);
            let (ids, references) = (self.ids.clone(), self.references());
            let (pressing, acting) = (references.clone(), references.clone());
            let read = ids::marked(read, self.ids, self.t)
                .link_style(move |href| ids::look(&ids, href, &t))
                .style(style)
                .on_link_secondary({
                    let document = document.clone();
                    move |_: &mut State, href: &str, at, tx: &mut Tx| {
                        link_menu((&document, &references), href, at, tx)
                    }
                })
                .on_link_tx(move |state: &mut State, href: &str, tx: &mut Tx| {
                    press_link(state, &at, (&document, &pressing), href, tx)
                });
            let read = attn_ui::system::dress_with_mentions(read, self.t, ids::is_mention)
                .build(attn_ui::kit(self.t));
            let read = attn_ui::system::held(read, widest);
            match acting {
                Some(text) => text.clone().keys(text.marks(read)),
                None => read,
            }
        });
        let shows = markdown::Shows::Ask(self.at.ask.to_string());
        col()
            .w_full()
            .on_layout_tx(move |state: &mut State, [_, _, w, _], tx: &mut Tx| {
                state.readings.measured(&place, &shows, w, tx)
            })
            .child(read)
    }
}

fn part_reading(
    state: &State,
    ask: &Ask,
    part: usize,
    source: &str,
    prose: &Prose<'_>,
    commands: &mut usize,
) -> El {
    let machines = crate::machine::Machines::of(&state.facts);
    let bars: Vec<(usize, usize, Bar)> = super::commands::of_part(ask, source)
        .into_iter()
        .map(|command| {
            let n = *commands;
            *commands += 1;
            let place = format!(
                "{} · {}",
                machines.name(command.host.as_deref()),
                command.cwd
            );
            (command.block, n, Bar::of(ask, n, place))
        })
        .collect();
    let (at, open, t) = (prose.at.clone(), ask.reply.is_none(), *prose.t);
    let extra = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (&at.ask, open, &bars).hash(&mut hasher);
        hasher.finish()
    };
    prose.reading(
        &format!("asks.part.{part}"),
        source,
        extra,
        move |card, frame| match bars.iter().find(|(block, _, _)| *block == frame.index) {
            Some((_, n, bar)) => col().w_full().child(
                col()
                    .key(at.key(command_key(*n)))
                    .role("group")
                    .label("Command")
                    .w_full()
                    .child(card)
                    .child(command_bar(&at, open, *n, bar, &t))
                    .children(command_runs(*n, bar, &t)),
            ),
            None => card,
        },
    )
}

pub(crate) fn command_key(n: usize) -> String {
    format!("asks.command.{n}")
}

pub(crate) fn open_command_key(n: usize) -> String {
    format!("asks.command.{n}.open")
}

#[derive(Hash)]
struct Bar {
    place: String,
    terms: String,
    runs: Vec<String>,
}

impl Bar {
    fn of(ask: &Ask, n: usize, place: String) -> Self {
        let command =
            (ask.commands.iter().flatten()).find(|c| usize::try_from(c.index).ok() == Some(n + 1));
        let shell = command
            .and_then(|c| c.shell.as_deref())
            .map(|shell| format!(" in {shell}"))
            .unwrap_or_default();
        let mut gets = vec!["its exit status and duration".to_owned()];
        if command.and_then(|c| c.tail) == Some(true) {
            gets.push("its last lines".to_owned());
        }
        if let Some(file) = command.and_then(|c| c.file.as_deref()) {
            gets.push(format!("the file {file}"));
        }
        let gets = match gets.split_last() {
            Some((last, [first])) => format!("{first}, and {last}"),
            Some((last, rest)) if !rest.is_empty() => format!("{}, and {last}", rest.join(", ")),
            _ => gets.concat(),
        };
        Self {
            place,
            terms: format!("Runs at once{shell}. The agent gets {gets}."),
            runs: (command
                .and_then(|c| c.runs.as_deref())
                .unwrap_or_default()
                .iter())
            .map(run_line)
            .collect(),
        }
    }
}

fn run_line(run: &attn_protocol::AskCommandRun) -> String {
    let outcome = match run.state {
        attn_protocol::AskCommandRunState::Ended => format!(
            "{} after {}",
            run.exit_code.map_or_else(
                || "no exit status".to_owned(),
                |code| format!("exit {code}")
            ),
            run_duration(run.duration_ms.unwrap_or_default())
        ),
        attn_protocol::AskCommandRunState::Refused => "refused, nothing ran".to_owned(),
        attn_protocol::AskCommandRunState::Running => "running".to_owned(),
        attn_protocol::AskCommandRunState::NotEnded
        | attn_protocol::AskCommandRunState::Unrecognized(_) => {
            "attn did not see it end".to_owned()
        }
    };
    format!("Run {} on {}: {outcome}", run.run, run.machine)
}

fn run_duration(ms: i64) -> String {
    if ms < 60_000 {
        return format!("{:.1} s", ms as f64 / 1000.0);
    }
    let seconds = (ms + 500) / 1000;
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, m, s) => format!("{m}m{s}s"),
        (h, m, s) => format!("{h}h{m}m{s}s"),
    }
}

fn command_runs(n: usize, bar: &Bar, t: &Tokens) -> Vec<El> {
    (bar.runs.iter().enumerate())
        .map(|(i, line)| {
            words(line.clone(), Type::Mono, t.text_secondary)
                .key(format!("asks.command.{n}.run.{i}"))
                .label(line.clone())
                .min_w(0.0)
                .shrink()
                .truncate()
        })
        .collect()
}

fn command_bar(at: &At, open: bool, n: usize, bar: &Bar, t: &Tokens) -> El {
    let open = open.then(|| {
        let ask = at.ask.clone();
        let button = Button::new("Run")
            .size(Size::Compact)
            .look(Look::Quiet)
            .on_press(move |state: &mut State, tx: &mut Tx| super::run_command(state, &ask, n, tx));
        let button = match n {
            0 if at.in_panel() => button.trailing(keycaps(["t"], t)),
            _ => button,
        };
        El::from(button.build(t).key(at.key(open_command_key(n))))
    });
    let terms = open.is_some().then(|| {
        words(bar.terms.clone(), Type::Small, t.text_tertiary)
            .key(format!("asks.command.{n}.terms"))
            .label(bar.terms.clone())
            .min_w(0.0)
            .shrink()
    });
    Inline::loose()
        .key(format!("asks.command.{n}.bar"))
        .children(open)
        .child(
            words(bar.place.clone(), Type::Mono, t.text_tertiary)
                .key(format!("asks.command.{n}.place"))
                .label(bar.place.clone())
                .min_w(0.0)
                .shrink()
                .truncate(),
        )
        .children(terms)
}

fn placed_files(machines: &crate::machine::Machines, ask: &Ask) -> Vec<links::Placed> {
    ask.references
        .iter()
        .flatten()
        .filter(|r| r.kind == attn_protocol::AskReferenceKind::File)
        .map(|r| links::Placed {
            href: r.text.clone(),
            path: r.path.clone(),
            host: r.host.clone(),
            away: machines.away(r.host.as_deref()),
        })
        .collect()
}

pub(crate) fn document(state: &State, ask: &Ask, from: From) -> links::Document {
    let machines = crate::machine::Machines::of(&state.facts);
    links::Document {
        path: images::ask_document(ask),
        session: None,
        host: None,
        away: machines.away(None),
        view: ASK_VIEW.into(),
        opens_seed: None,
        seed: None,
        part: None,
        ids: state.readings.ids.clone(),
        ask: Some(ask.id.clone()),
        placed: placed_files(&machines, ask),
        notebook_root: None,
        from,
    }
}

pub(crate) fn follow_href(state: &mut State, ask_id: &str, href: &str, tx: &mut Tx) {
    let Some(ask) = state.facts.asks.iter().find(|a| a.id == ask_id) else {
        return;
    };
    let document = document(state, ask, From::Ask(ask.id.clone()));
    links::follow(state, &document, href, tx);
}

fn press_link(
    state: &mut State,
    at: &At,
    (document, references): (&links::Document, &Option<Text>),
    href: &str,
    tx: &mut Tx,
) {
    let follow = |state: &mut State, document: &links::Document, href: &str, tx: &mut Tx| {
        follow_pressed_link(state, at, document, href, tx)
    };
    match references.clone() {
        Some(text) => links::press(state, document, text, href, follow, tx),
        None => follow(state, document, href, tx),
    }
}

fn link_menu(
    (document, references): (&links::Document, &Option<Text>),
    href: &str,
    at: PointerPress,
    tx: &mut Tx,
) {
    match references.clone() {
        Some(text) => links::press_menu(document, text, href, at, links::follow, tx),
        None => links::menu(document, href, at, links::follow, tx),
    }
}

fn follow_pressed_link(
    state: &mut State,
    at: &At,
    document: &links::Document,
    href: &str,
    tx: &mut Tx,
) {
    if at.in_panel() {
        tx.focus_and_reveal(super::SHEET, false);
    }
    links::follow_pressed(state, document, href, tx);
}

fn header(state: &State, item: &Item<'_>, t: &Tokens) -> El {
    let ask = item.ask;
    let seed = ask.seed_id.as_ref().map(|seed| {
        let title = ask
            .seed_title
            .clone()
            .filter(|title| !title.is_empty() && *title != item.from);
        let named = ask.seed_slug.clone().unwrap_or_else(|| seed.clone());
        Inline::loose()
            .key("asks.seed")
            .min_w(0.0)
            .shrink()
            .child(
                Ids::there(Subject::Seed(seed.clone()), &named, &named)
                    .on(words(named.clone(), Type::Mono, t.text_tertiary), t),
            )
            .children(title.map(|title| {
                words(title, Type::Small, t.text_tertiary)
                    .min_w(0.0)
                    .shrink()
                    .truncate()
            }))
    });
    Inline::loose()
        .key("asks.header")
        .w_full()
        .children(item.holder.map(|s| {
            crate::sidebar::lead(
                state,
                "asks.from",
                &crate::sidebar::AgentRow::of(s, &state.facts, false),
                crate::sidebar::logos(state),
                None,
            )
            .build(t.bg_panel, t)
        }))
        .child(
            words(
                super::stranded_line(ask)
                    .map(str::to_owned)
                    .unwrap_or_else(|| item.from.clone()),
                Type::Small,
                t.text_secondary,
            )
            .key("asks.from")
            .min_w(0.0)
            .shrink()
            .truncate(),
        )
        .children(asker_state(state, item).map(|said| {
            words(said, Type::Small, t.text_tertiary)
                .key("asks.asker-state")
                .min_w(0.0)
                .shrink()
                .truncate()
        }))
        .children(seed)
        .child(rune::el().grow(1.0))
        .child(copy_ask(t))
        .children(item.holder.map(|s| open_agent(s, &item.from, t)))
        .children(snooze_asker(state, item, t))
        .children(show_seed(item.ask, t))
}

fn copy_ask(t: &Tokens) -> El {
    ask_button(
        "asks.copy",
        "Copy ask",
        "Copy the ask as markdown (c)",
        glyph::COPY,
        t,
        super::copy,
    )
}

fn snooze_asker(state: &State, item: &Item<'_>, t: &Tokens) -> Option<El> {
    let asker = item
        .holder
        .filter(|s| !crate::outpost::offline(s, &state.facts))?;
    let until = asker.turn_snoozed_until.as_deref();
    let snoozed = queue::is_snoozed(until, state.window.now_ms);
    Some(snooze_button(snoozed, &item.from, t))
}

fn show_seed(ask: &Ask, t: &Tokens) -> Option<El> {
    let (id, from) = (ask.seed_id.clone()?, From::Ask(ask.id.clone()));
    Some(ask_button(
        OPEN_SEED,
        "Show seed",
        "Show the seed beside the ask (g)",
        &attn_ui::icon::GARDEN,
        t,
        move |state: &mut State, tx: &mut Tx| {
            place::show(state, Thing::Seed(id.clone()), from.clone(), tx)
        },
    ))
}

fn asker_state(state: &State, item: &Item<'_>) -> Option<String> {
    let holder = item.holder?;
    if crate::outpost::offline(holder, &state.facts) {
        return Some("offline".into());
    }
    if let Some(until) = item.snoozed_until {
        return Some(format!(
            "snoozed until {}",
            queue::wake_time_short(Some(until), state.window.now_ms)
        ));
    }
    if holder.turn_owed == Some(true) {
        return Some("waiting on you".into());
    }
    Some(
        crate::sidebar::model::agent_state(holder)
            .spoken()
            .to_owned(),
    )
}

fn article(
    state: &State,
    item: &Item<'_>,
    at: &At,
    measure: Option<f32>,
    t: &Tokens,
) -> (Vec<Block>, bool) {
    let ask = item.ask;
    let prose = Prose::of(state, ask, at, measure, t);
    let brief = !at.in_panel() && super::brief(state, ask);
    let mut blocks = Vec::new();
    if let Some(waiting) = item
        .waiting
        .as_ref()
        .filter(|_| ask.reply.is_none() && !item.to_chief)
    {
        blocks.push(Block::custom(
            "asks.resumes.block",
            words(waiting.answer.clone(), Type::Small, t.text_secondary).key("asks.resumes"),
        ));
    }
    if let Some(re) = &ask.re {
        blocks.push(follows(state, &ask.id, re, &prose, t));
    }
    let opening = super::opening(state, ask);
    let subject = opening.subject.filter(|_| super::subject_adds(ask));
    let routine = super::routine_asking(&state.facts, ask);
    if brief && (subject.is_some() || routine.is_some()) {
        let line = Line::of(subject.unwrap_or_default(), prose.ids);
        let (subject, marked) = prose.standing(match routine {
            Some(routine) => line.after(routine),
            None => line,
        });
        blocks.push(Block::custom(
            "asks.subject.block",
            marked(
                words(subject, Type::Small, t.text_secondary)
                    .key("asks.subject")
                    .selectable(true)
                    .wrap(),
            ),
        ));
    }
    if let Some(routine) = routine.filter(|_| !brief && !at.in_panel()) {
        blocks.push(Block::custom(
            "asks.routine.block",
            words(routine.to_owned(), Type::Small, t.text_secondary)
                .key("asks.routine")
                .single_line()
                .truncate(),
        ));
    }
    if let Some(subject) = opening.subject.filter(|_| !brief) {
        let (subject, marked) = prose.standing(Line::of(subject, prose.ids));
        blocks.push(Block::custom(
            "asks.subject.block",
            marked(
                read_as(
                    words(subject, Type::PageTitle, t.text_primary),
                    Reading::Title,
                )
                .key("asks.subject")
                .role("heading")
                .selectable(true)
                .wrap(),
            ),
        ));
    }
    if let Some(due) = super::default_of(ask).filter(|_| ask.reply.is_none()) {
        let said = format!(
            "No answer by {}, and {} goes with {}",
            queue::wake_time_long(Some(&due.due_at), state.window.now_ms),
            item.from,
            Line::plain(&due.choice)
        );
        blocks.push(Block::custom(
            "asks.default.block",
            words(said, Type::Small, t.text_secondary)
                .key("asks.default")
                .selectable(true)
                .wrap(),
        ));
    }
    let draft = state.window.asks.drafts.get(&ask.id);
    let reply_answers = ask.reply.as_ref().map(|r| r.answers.as_slice());
    let active_set = match reply_answers {
        Some(answers) => super::active_questions(ask, super::AnswerSource::Reply(answers)),
        None => super::active_questions(ask, super::AnswerSource::Draft(draft)),
    };
    let on_screen = super::proposals::on_screen(state, &ask.id);
    let mut index = 0;
    let mut commands = 0;
    for (n, part) in ask.parts.iter().enumerate() {
        if let Some(question) = &part.question
            && !active_set.contains(question.key.as_str())
        {
            continue;
        }
        blocks.push(match (&part.question, opening.prose(n, part)) {
            (Some(question), _) => {
                index += 1;
                let answer = match reply_answers {
                    Some(answers) => Shown::Replied(answers.iter().find(|a| a.key == question.key)),
                    None => Shown::Draft(draft.and_then(|d| d.answers.get(&question.key))),
                };
                let stop = Stop::Question(question.key.clone());
                let active =
                    at.in_panel() && ask.reply.is_none() && super::active(state, ask) == stop;
                let files = match &ask.reply {
                    Some(reply) => Files::Sent(sent_on(reply, Some(&question.key))),
                    None => Files::Drafted(
                        draft.into_iter().flat_map(|d| d.files_on(&stop)).collect(),
                        (state.window.asks.dropping_on.as_ref())
                            .is_some_and(|(on, key)| *on == ask.id && *key == question.key),
                    ),
                };
                let on_screen = on_screen.as_ref().map(|(a, v)| (a.as_str(), *v));
                let ways = match brief {
                    true => Ways::Pills {
                        taken: super::taken(state, &ask.id),
                    },
                    false => Ways::List,
                };
                question_section(
                    index, question, answer, files, active, on_screen, ways, &prose, t,
                )
            }
            (None, None) => continue,
            (None, Some(source)) => Block::custom(
                format!("asks.part.{n}.block"),
                col()
                    .key(format!("asks.part.{n}"))
                    .w_full()
                    .children(part.amended_at.as_deref().map(|amended| {
                        let age = queue::turn_age(Some(amended), state.window.now_ms);
                        let said = if age == "now" {
                            "Updated just now".to_owned()
                        } else {
                            format!("Updated {age} ago")
                        };
                        let said = words(said.clone(), Type::Small, t.text_tertiary)
                            .key(format!("asks.part.{n}.amended"))
                            .label(said);
                        match prose.measure {
                            Some(points) => said.w_full().max_w(points).self_center(),
                            None => said,
                        }
                    }))
                    .child(part_reading(state, ask, n, source, &prose, &mut commands)),
            )
            .wide(),
        });
    }
    if brief {
        return (with_errors(state, ask, draft, blocks, t), commands > 0);
    }
    let note_placeholder = match (item.holder, &item.waiting, &ask.seed_id) {
        _ if item.to_chief => "Anything else for the Chief?".to_owned(),
        (None, Some(waiting), _) => format!(
            "Anything else for {}?",
            crate::desktop::agent_card::dormant_name(waiting.tender, &state.facts.harnesses)
        ),
        (None, None, Some(_)) => "Anything else for its next tender?".to_owned(),
        _ => format!("Anything else for {}?", item.from),
    };
    match &ask.reply {
        Some(reply) => {
            blocks.extend(reply.note.as_ref().filter(|n| !n.is_empty()).map(|n| {
                Block::custom(
                    "asks.note.block",
                    replied_text("asks.note".into(), "Note", n, &prose),
                )
            }));
            let on_note = sent_on(reply, None);
            if !on_note.is_empty() {
                blocks.push(Block::custom(
                    "asks.files.block",
                    sent_files("asks.files", &on_note, t),
                ));
            }
            if at.in_panel()
                && let Some(draft) = state.window.asks.follow_ups.get(&ask.id)
            {
                let id = ask.id.clone();
                blocks.push(Block::custom(
                    "asks.follow-up.block",
                    written_field(
                        at,
                        Some(&draft.edit),
                        FOLLOW_UP,
                        "Follow up",
                        &if item.to_chief {
                            "What else should the Chief know?".to_owned()
                        } else {
                            format!("What else should {} know?", item.from)
                        },
                        move |state: &mut State| super::follow_up_edit(state, &id),
                        |_: &mut State, _: &mut Tx| {},
                        t,
                    ),
                ));
            }
        }
        None => {
            let on_note: Vec<&File> = draft
                .into_iter()
                .flat_map(|d| d.files_on(&Stop::Note))
                .collect();
            if !super::note_open(state, ask) {
                blocks.push(Block::custom("asks.note.block", note_closed(at, t)));
                return (with_errors(state, ask, draft, blocks, t), commands > 0);
            }
            let (id, pressed) = (ask.id.clone(), ask.id.clone());
            blocks.push(Block::custom(
                "asks.note.block",
                written_field(
                    at,
                    draft.map(|d| &d.note),
                    &at.key(NOTE),
                    "Note",
                    &note_placeholder,
                    move |state: &mut State| state.note(&id),
                    |_: &mut State, _: &mut Tx| {},
                    t,
                )
                .on_press_within(move |state: &mut State, _: &mut Tx| {
                    super::press_note(state, &pressed)
                }),
            ));
            blocks.push(Block::custom(
                "asks.files.block",
                drafted_files(at, &on_note, t),
            ));
        }
    }
    (with_errors(state, ask, draft, blocks, t), commands > 0)
}

fn with_errors(
    state: &State,
    ask: &Ask,
    draft: Option<&super::Draft>,
    mut blocks: Vec<Block>,
    t: &Tokens,
) -> Vec<Block> {
    let refused = state
        .window
        .asks
        .error
        .as_ref()
        .filter(|(id, _)| *id == ask.id)
        .map(|(_, why)| ("asks.error", why.clone()));
    let unsaved = draft.and_then(|d| d.refusal()).map(|why| {
        (
            "asks.draft-error",
            format!("Your draft was not saved: {why}"),
        )
    });
    blocks.extend(refused.into_iter().chain(unsaved).map(|(key, why)| {
        Block::custom(
            format!("{key}.block"),
            words(why.clone(), Type::Small, t.error)
                .key(key)
                .role("alert")
                .label(why)
                .wrap(),
        )
    }));
    blocks
}

fn open_agent(session: &Session, from: &str, t: &Tokens) -> El {
    let id = session.id.clone();
    ask_button(
        "asks.open-agent",
        "Open agent",
        &format!("Open {from} (o)"),
        glyph::POP_OUT,
        t,
        move |state: &mut State, tx: &mut Tx| super::open_agent(state, &id, tx),
    )
}

fn snooze_button(snoozed: bool, from: &str, t: &Tokens) -> El {
    let (said, help, mark) = if snoozed {
        ("Unsnooze", format!("Unsnooze {from} (s)"), glyph::SUNRISE)
    } else {
        (
            "Snooze",
            format!("Snooze {from} and its asks (s)"),
            glyph::MOON,
        )
    };
    ask_button(SNOOZE, said, &help, mark, t, super::toggle_snooze)
}

fn follows(state: &State, ask_id: &str, re: &AskThread, prose: &Prose, t: &Tokens) -> Block {
    let Some(subject) = &re.subject else {
        return Block::custom(
            "asks.follows.block",
            words(
                format!("Follows {}", re.ask_id),
                Type::Small,
                t.text_secondary,
            )
            .key("asks.follows")
            .selectable(true)
            .wrap(),
        );
    };
    let answered = match &re.answered_at {
        Some(at) => format!(
            "{} answered {}",
            re.answered_by.as_deref().unwrap_or("you"),
            crate::garden::model::ago(at, state.window.now_ms)
        ),
        None => "not answered".to_owned(),
    };
    let open = state.window.asks.follows_open.as_deref() == Some(ask_id);
    let id = ask_id.to_owned();
    let fold = Disclosure::new(
        "asks.follows",
        format!("Follows {} · {answered}", Line::plain(subject)),
        open,
        move |state: &mut State, _: &mut Tx| {
            let folds = &mut state.window.asks.follows_open;
            *folds = if folds.as_deref() == Some(id.as_str()) {
                None
            } else {
                Some(id.clone())
            };
        },
    )
    .body_key("asks.follows.answer");
    match &re.answer {
        Some(answer) => fold
            .push(Block::custom(
                "asks.follows.answer.block",
                col()
                    .w_full()
                    .child(prose.markdown("asks.follows.answer", answer)),
            ))
            .build(t),
        None => fold.disabled(true).build(t),
    }
}

fn ask_button(
    key: &str,
    said: &'static str,
    help: &str,
    mark: impl Into<attn_ui::Glyph>,
    t: &Tokens,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    icon_button(key.to_owned(), said, mark, IconSize::Regular)
        .help(help)
        .on_press(press)
        .build(t)
        .into()
}

enum Shown<'a> {
    Draft(Option<&'a super::Answer>),
    Replied(Option<&'a AskAnswer>),
}

impl Shown<'_> {
    fn picked(&self, label: &str) -> bool {
        match self {
            Shown::Draft(a) => a.is_some_and(|a| a.picked.iter().any(|p| p == label)),
            Shown::Replied(a) => a.is_some_and(|a| a.picked.iter().any(|p| p == label)),
        }
    }
}

/// How a question's choices show: a list to pick from and send, or pills one press answers with,
/// until the answer is `taken`.
#[derive(Clone, Copy)]
enum Ways {
    List,
    Pills { taken: bool },
}

impl Ways {
    fn prompt(self) -> Reading {
        match self {
            Ways::List => Reading::Heading,
            Ways::Pills { .. } => Reading::Subheading,
        }
    }
}

fn question_section(
    index: usize,
    question: &AskQuestion,
    answer: Shown<'_>,
    files: Files<'_>,
    active: bool,
    on_screen: Option<(&str, u32)>,
    ways: Ways,
    prose: &Prose<'_>,
    t: &Tokens,
) -> Block {
    let at = prose.at;
    let kind = Kind::of(question);
    let number_ink = if active { t.accent } else { t.text_tertiary };
    let (prompt, marked) = prose.standing(Line::of(&question.prompt, prose.ids));
    let heading = Inline::top()
        .key(format!("asks.q.{}.prompt", question.key))
        .children(matches!(ways, Ways::List).then(|| {
            read_as(
                words(index.to_string(), Type::Name, number_ink),
                Reading::Heading,
            )
        }))
        .child(marked(
            read_as(words(prompt, Type::Heading, t.text_primary), ways.prompt())
                .selectable(true)
                .wrap()
                .grow(1.0)
                .min_w(0.0),
        ));
    let context = question
        .context
        .as_ref()
        .filter(|c| !c.is_empty())
        .map(|c| {
            Block::custom(
                format!("asks.q.{}.context", question.key),
                prose
                    .markdown(&format!("asks.q.{}.context", question.key), c)
                    .w_full(),
            )
            .wide()
        });
    let body = match kind {
        Kind::Text => written(prose, question, &answer, t),
        Kind::Number => numeric(prose, question, &answer, t),
        Kind::One | Kind::Any => match ways {
            Ways::List => choice_list(question, kind, &answer, active, prose, t),
            Ways::Pills { taken } => choice_pills(question, &answer, taken, prose, t),
        },
        Kind::File => match files {
            Files::Drafted(files, dropping) => drop_zone(at, &question.key, &files, dropping, t),
            Files::Sent(files) if files.is_empty() => {
                words("Not answered", Type::Small, t.text_tertiary)
                    .key(format!("asks.q.{}.files", question.key))
            }
            Files::Sent(files) => sent_files(&format!("asks.q.{}.files", question.key), &files, t),
        },
        Kind::Unknown => words(
            "This kind of question is new to this app. Update attn to answer it.",
            Type::Small,
            t.text_tertiary,
        )
        .key(format!("asks.q.{}.unknown", question.key))
        .wrap(),
    };
    let (ask_id, key) = (at.ask.clone(), question.key.clone());
    let section = Section::new(
        at.key(format!("asks.q.{}", question.key)),
        Line::plain(&question.prompt),
    );
    let section = match prose.measure {
        Some(points) => section.measure(points),
        None => section,
    };
    section
        .heading(heading)
        .push_all(context)
        .push(Block::custom(
            format!("asks.q.{}.answer", question.key),
            body,
        ))
        .push_all(
            proposal_note(at, question, kind, &answer, on_screen, t)
                .map(|note| Block::custom(format!("asks.q.{}.page", question.key), note)),
        )
        .build(t)
        .map(|section| {
            section
                .a11y_value(if active { "active" } else { "" })
                .on_press_within(move |state: &mut State, _: &mut Tx| {
                    super::activate(state, &ask_id, Stop::Question(key.clone()))
                })
        })
        .wide()
}

fn proposal_note(
    at: &At,
    question: &AskQuestion,
    kind: Kind,
    answer: &Shown<'_>,
    on_screen: Option<(&str, u32)>,
    t: &Tokens,
) -> Option<El> {
    let Shown::Draft(Some(answer)) = answer else {
        return None;
    };
    let (ask_id, key) = (at.ask.clone(), question.key.clone());
    let note = |said: String, key: String, pressed: fn(&mut State, &str, &str)| {
        let (ask_id, question) = (ask_id.clone(), question.key.clone());
        El::from(
            Button::new(said)
                .size(Size::Compact)
                .look(Look::Plain)
                .on_press(move |state: &mut State| pressed(state, &ask_id, &question))
                .build(t)
                .key(key),
        )
        .self_start()
    };
    if let Some(waiting) = answer.waiting(on_screen) {
        return Some(note(
            format!("The page proposes {}: take it", waiting.said()),
            at.key(proposal_key(&key)),
            super::proposals::take,
        ));
    }
    let proposed = (answer.taken().is_some() && !kind.chooses())
        .then(|| words(PROPOSED, Type::Small, t.warning).key(proposed_key(&key)));
    let restore = answer.replaced().map(|mine| {
        note(
            format!("Restore your answer: {}", mine.said()),
            at.key(restore_key(&key)),
            super::proposals::restore,
        )
    });
    (proposed.is_some() || restore.is_some())
        .then(|| Stack::tight().w_full().children(proposed).children(restore))
}

fn number_cap(n: usize, active: bool, t: &Tokens) -> Option<El> {
    (n <= 9).then(|| {
        let cap = attn_ui::keycap::Keys::ledged(&[n.to_string()])
            .build(t)
            .a11y_hidden();
        if active { cap } else { cap.opacity(0.0) }
    })
}

fn written(prose: &Prose<'_>, question: &AskQuestion, answer: &Shown<'_>, t: &Tokens) -> El {
    let at = prose.at;
    let key = question.key.clone();
    match answer {
        Shown::Replied(answer) => replied_text(
            format!("asks.q.{key}.text"),
            &Line::plain(&question.prompt),
            answer.and_then(|a| a.text.as_deref()).unwrap_or_default(),
            prose,
        ),
        Shown::Draft(draft) => {
            let edit = draft.map(|a| &a.text);
            let empty = edit.is_none_or(|e| e.text.trim().is_empty());
            let placeholder = match &question.recommended {
                Some(r) if !r.is_empty() => format!("Suggested: {r}"),
                _ => "Your answer…".to_owned(),
            };
            let (ask_id, q) = (at.ask.clone(), key.clone());
            let (changed_in, changed_q) = (at.ask.clone(), key.clone());
            let field = written_field(
                at,
                edit,
                &at.key(text_key(&key)),
                &Line::plain(&question.prompt),
                &placeholder,
                move |state: &mut State| &mut state.answer(&ask_id, &q).text,
                move |state: &mut State, _: &mut Tx| {
                    state.answer(&changed_in, &changed_q).changed_by_person()
                },
                t,
            );
            let suggestion = question
                .recommended
                .clone()
                .filter(|r| !r.is_empty() && empty)
                .map(|r| {
                    let (ask_id, q) = (at.ask.clone(), key.clone());
                    El::from(
                        Button::new("Use the suggestion")
                            .size(Size::Compact)
                            .look(Look::Plain)
                            .on_press(move |state: &mut State| {
                                let answer = state.answer(&ask_id, &q);
                                answer.text = super::rewritten(&answer.text, r.clone());
                                answer.changed_by_person();
                            })
                            .build(t)
                            .key(at.key(suggestion_key(&key))),
                    )
                    .self_start()
                });
            Stack::tight().w_full().child(field).children(suggestion)
        }
    }
}

fn numeric(prose: &Prose<'_>, question: &AskQuestion, answer: &Shown<'_>, t: &Tokens) -> El {
    let at = prose.at;
    let key = question.key.clone();
    match answer {
        Shown::Replied(answer) => replied_text(
            format!("asks.q.{key}.number"),
            &Line::plain(&question.prompt),
            answer.and_then(|a| a.text.as_deref()).unwrap_or_default(),
            prose,
        ),
        Shown::Draft(draft) => {
            let edit = draft.map(|a| &a.text);
            let text = edit.map_or("", |e| e.text.as_str());
            let empty = text.trim().is_empty();
            let error = super::number_error(question, text);
            let hint = super::number_hint(question);
            let placeholder = match &question.recommended {
                Some(r) if !r.is_empty() => r.clone(),
                _ => "Number".to_owned(),
            };
            let (ask_id, q) = (at.ask.clone(), key.clone());
            let (changed_in, changed_q) = (at.ask.clone(), key.clone());
            let edit = at.typed(edit);
            let input = TextInput::new(&edit)
                .key(at.key(number_key(&key)))
                .label(Line::plain(&question.prompt))
                .placeholder(placeholder)
                .on_edit(
                    at.line_edits(move |state: &mut State| &mut state.answer(&ask_id, &q).text),
                )
                .on_change(move |state: &mut State, _: &mut Tx| {
                    state.answer(&changed_in, &changed_q).changed_by_person()
                })
                .on_key(at.keys())
                .on_input_paste(at.pastes());
            let field = El::from(number_box(input, FieldState::failed_if(error.is_some()), t));
            let row = Inline::loose()
                .w_full()
                .child(field)
                .children(hint.map(|h| {
                    words(h.clone(), Type::Small, t.text_tertiary)
                        .key(number_hint_key(&key))
                        .label(h)
                }));
            let error_line = error.map(|err| {
                words(err.clone(), Type::Small, t.error)
                    .key(number_error_key(&key))
                    .role("alert")
                    .label(err)
                    .wrap()
            });
            let suggestion = question
                .recommended
                .clone()
                .filter(|r| !r.is_empty() && empty)
                .map(|r| {
                    let (ask_id, q) = (at.ask.clone(), key.clone());
                    El::from(
                        Button::new("Use the suggestion")
                            .size(Size::Compact)
                            .look(Look::Plain)
                            .on_press(move |state: &mut State| {
                                let answer = state.answer(&ask_id, &q);
                                answer.text = super::rewritten(&answer.text, r.clone());
                                answer.changed_by_person();
                            })
                            .build(t)
                            .key(at.key(suggestion_key(&key))),
                    )
                    .self_start()
                });
            Stack::tight()
                .w_full()
                .child(row)
                .children(error_line)
                .children(suggestion)
        }
    }
}

fn choice_pills(
    question: &AskQuestion,
    answer: &Shown<'_>,
    taken: bool,
    prose: &Prose<'_>,
    t: &Tokens,
) -> El {
    let at = prose.at;
    let answers = matches!(answer, Shown::Draft(_)) && !taken;
    let n = question.choices.len();
    let notes: Vec<Option<&str>> = (question.choices.iter())
        .map(|choice| {
            choice
                .description
                .as_deref()
                .filter(|note| !note.is_empty())
        })
        .collect();
    let noted = notes.iter().any(Option::is_some);
    pills(
        at.key(format!("asks.q.{}.choices", question.key)),
        &Line::plain(&question.prompt),
    )
    .children(
        question
            .choices
            .iter()
            .zip(notes)
            .enumerate()
            .map(|(i, (choice, note))| {
                let (ask, key, label) =
                    (at.ask.clone(), question.key.clone(), choice.label.clone());
                let (name, mut linked, marked) = prose.choice(&choice.label, answers);
                let recommended = question.recommended.as_deref() == Some(choice.label.as_str());
                let mut pill = ChoicePill::new(at.key(choice_key(&question.key, i)), name)
                    .name_marks(marked, linked)
                    .wide(noted);
                if let Some(note) = note {
                    let (note, noted, marked) = prose.choice(note, answers);
                    pill = pill.note(note).note_marks(marked, noted);
                    linked |= noted;
                }
                pill.aside(recommended.then_some("Recommended"))
                    .chosen(answer.picked(&choice.label))
                    .disabled(!answers)
                    .build(
                        (i, n),
                        t,
                        prose.or_mark(linked, move |state: &mut State, tx: &mut Tx| {
                            super::answer_with(state, &ask, &key, &label, tx)
                        }),
                    )
            }),
    )
}

fn choice_list(
    question: &AskQuestion,
    kind: Kind,
    answer: &Shown<'_>,
    active: bool,
    prose: &Prose<'_>,
    t: &Tokens,
) -> El {
    let at = prose.at;
    let replied = matches!(answer, Shown::Replied(_));
    let many = kind == Kind::Any;
    let n = question.choices.len();
    let options = question.choices.iter().enumerate().map(|(i, choice)| {
        let recommended = question.recommended.as_deref() == Some(choice.label.as_str());
        let (picked_at, q, label) = (at.clone(), question.key.clone(), choice.label.clone());
        let (name, mut linked, marked) = prose.choice(&choice.label, !replied);
        let mut shown = Choice::new(at.key(choice_key(&question.key, i)), name)
            .name_marks(marked, linked)
            .many(many)
            .chosen(answer.picked(&choice.label))
            .disabled(replied)
            .selectable(true)
            .reads();
        if let Some(note) = choice.description.as_deref().filter(|d| !d.is_empty()) {
            let (note, noted, marked) = prose.choice(note, !replied);
            shown = shown.note(note).note_marks(marked, noted);
            linked |= noted;
        }
        if let Some(cap) = (number_cap(i + 1, active, t)).filter(|_| !replied && at.in_panel()) {
            shown = shown.trailing(cap);
        }
        let proposed = matches!(answer, Shown::Draft(Some(a)) if a.taken().is_some_and(|p| p.answer == crate::browser::Proposed::Choice(choice.label.clone())));
        if proposed {
            shown = shown.tag(
                words(PROPOSED, Type::Small, t.warning)
                    .key(format!("{}.proposed", choice_key(&question.key, i))),
            );
        } else if recommended {
            shown = shown.tag(
                words("Recommended", Type::Small, t.accent)
                    .key(format!("{}.recommended", choice_key(&question.key, i))),
            );
        }
        El::from(
            shown.build(
                (i, n),
                t,
                prose.or_mark(linked, move |state: &mut State, tx: &mut Tx| {
                    super::choose(state, &picked_at.ask, &q, kind, &label, tx)
                }),
            ),
        )
    });
    let condition = question
        .choices
        .iter()
        .any(|choice| answer.picked(&choice.label))
        .then(|| condition(prose, question, answer, t))
        .flatten();
    let group_key = at.key(format!("asks.q.{}.choices", question.key));
    let group = if many {
        checks(group_key, &Line::plain(&question.prompt))
    } else {
        answers(group_key, &Line::plain(&question.prompt))
    };
    let label = format!("Other answer to {}", Line::plain(&question.prompt));
    let other = match answer {
        Shown::Replied(a) => a
            .and_then(|a| a.other.as_deref())
            .filter(|o| !o.is_empty())
            .map(|o| replied_text(format!("asks.q.{}.other", question.key), &label, o, prose)),
        Shown::Draft(draft) => {
            let (ask_id, q) = (at.ask.clone(), question.key.clone());
            let edit_of = (ask_id.clone(), q.clone());
            let edit = at.typed(draft.map(|a| &a.other));
            let input = TextInput::new(&edit)
                .key(at.key(other_key(&question.key)))
                .label(label)
                .placeholder("Other…")
                .on_edit(at.line_edits(move |state: &mut State| {
                    &mut state.answer(&edit_of.0, &edit_of.1).other
                }))
                .on_change(move |state: &mut State, _: &mut Tx| {
                    super::other_edited(state, &ask_id, &q, kind)
                })
                .on_key(at.keys())
                .on_input_paste(at.pastes());
            let field = El::from(line_box(input, FieldState::Ready, t))
                .grow(1.0)
                .min_w(0.0);
            Some(
                Inline::loose().w_full().child(field).children(
                    number_cap(n + 1, active, t)
                        .filter(|_| at.in_panel())
                        .map(attn_ui::system::key_under_choices),
                ),
            )
        }
    };
    group.children(options).children(condition).children(other)
}

fn condition(
    prose: &Prose<'_>,
    question: &AskQuestion,
    answer: &Shown<'_>,
    t: &Tokens,
) -> Option<El> {
    let at = prose.at;
    let picked = question
        .choices
        .iter()
        .filter(|choice| answer.picked(&choice.label))
        .map(|choice| Line::plain(&choice.label))
        .collect::<Vec<_>>()
        .join(", ");
    let label = format!("Condition on {picked}");
    let key = at.key(add_condition_key(&question.key));
    match answer {
        Shown::Replied(a) => a
            .and_then(|a| a.condition.as_deref())
            .map(|condition| replied_text(key, &label, &format!("Condition: {condition}"), prose)),
        Shown::Draft(draft) => {
            let (ask_id, q) = (at.ask.clone(), question.key.clone());
            let field = at.key(condition_key(&question.key));
            Some(match draft.and_then(|a| a.condition.as_ref()) {
                None => El::from(
                    Button::new("Add a condition")
                        .size(Size::Compact)
                        .look(Look::Plain)
                        .on_press(move |state: &mut State, tx: &mut Tx| {
                            super::add_condition(state, &ask_id, &q, &field, tx)
                        })
                        .build(t)
                        .key(key),
                )
                .self_start(),
                Some(edit) => {
                    let edit = at.typed(Some(edit));
                    let input = TextInput::new(&edit)
                        .key(field)
                        .label(label)
                        .placeholder(format!("Your condition on {picked}…"))
                        .on_edit(at.line_edits(move |state: &mut State| {
                            state
                                .answer(&ask_id, &q)
                                .condition
                                .get_or_insert_with(LongText::default)
                        }))
                        .on_key(at.keys())
                        .on_input_paste(at.pastes());
                    line_box(input, FieldState::Ready, t).into()
                }
            })
        }
    }
}

fn replied_text(key: String, label: &str, value: &str, prose: &Prose<'_>) -> El {
    let t = prose.t;
    let (shown, ink) = match value {
        "" => ("Not answered", t.text_tertiary),
        value => (value, t.text_secondary),
    };
    let (written, marked) = prose.standing(Line::written(shown, prose.ids));
    row()
        .key(key)
        .role("group")
        .label(label.to_owned())
        .a11y_value(shown.to_owned())
        .w_full()
        .child(marked(
            words(written, Type::Body, ink).selectable(true).wrap(),
        ))
}

fn written_field(
    at: &At,
    edit: Option<&LongText>,
    key: &str,
    label: &str,
    placeholder: &str,
    lens: impl for<'a> Fn(&'a mut State) -> &'a mut LongText + 'static,
    changed: impl Fn(&mut State, &mut Tx) + 'static,
    t: &Tokens,
) -> El {
    let edit = at.typed(edit);
    let area = attn_ui::system::resizable_text_area(&edit, at.edits(lens))
        .key(key.to_owned())
        .label(label.to_owned())
        .placeholder(placeholder.to_owned())
        .on_change(changed)
        .on_key(at.keys())
        .on_input_paste(at.pastes());
    area_box(area, FieldState::Ready, t).into()
}

enum Files<'a> {
    Drafted(Vec<&'a File>, bool),
    Sent(Vec<&'a attn_protocol::Attachment>),
}

fn sent_on<'a>(
    reply: &'a attn_protocol::AskReply,
    question: Option<&str>,
) -> Vec<&'a attn_protocol::Attachment> {
    let on = |id: &str| {
        reply
            .answers
            .iter()
            .find(|a| a.attachments.iter().flatten().any(|f| f == id))
            .map(|a| a.key.as_str())
    };
    reply
        .attachments
        .iter()
        .flatten()
        .filter(|f| on(&f.id) == question)
        .collect()
}

fn drop_said(state: &State) -> String {
    let question =
        super::shown_open(state).and_then(|ask| match super::attach_target(state, &ask) {
            Stop::Question(key) => {
                let draft = state.window.asks.drafts.get(&ask.id);
                let active = super::active_questions(&ask, super::AnswerSource::Draft(draft));
                questions(&ask)
                    .filter(|q| active.contains(q.key.as_str()))
                    .position(|q| q.key == key)
            }
            Stop::Note => None,
        });
    match question {
        Some(at) => format!("Drop to attach to question {}", at + 1),
        None => "Drop to attach to your answer".to_owned(),
    }
}

fn drop_zone(at: &At, question: &str, files: &[&File], dropping: bool, t: &Tokens) -> El {
    let (ask_id, key) = (at.ask.clone(), question.to_owned());
    let pick = El::from(
        Button::new("Attach file")
            .size(Size::Compact)
            .look(Look::Plain)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                super::activate(state, &ask_id, Stop::Question(key.clone()));
                attach::pick(&ask_id, Stop::Question(key.clone()), tx)
            })
            .build(t)
            .key(at.key(drop_key(question))),
    );
    let paste = if attn_ui::platform() == rune::KeyPlatform::Mac {
        "Drop a file here, or ⌘V pastes a screenshot"
    } else {
        "Drop a file here, or Ctrl+V pastes a screenshot"
    };
    let (ask_id, key) = (at.ask.clone(), question.to_owned());
    let hovered = (at.ask.to_string(), question.to_owned());
    Inline::loose()
        .key(format!("asks.q.{question}.files"))
        .role("list")
        .label("Attached files")
        .w_full()
        .children(file_tray(at, files, t))
        .child(pick)
        .children((at.in_panel()).then(|| words(paste, Type::Small, t.text_tertiary)))
        .children(dropping.then(|| {
            drop_overlay(
                format!("asks.q.{question}.dropping"),
                "Drop to attach to this question",
                t,
            )
        }))
        .on_drop_files(
            move |state: &mut State, paths: &[std::path::PathBuf], _: &mut Tx| {
                state.window.asks.dropping_on = None;
                let to = Stop::Question(key.clone());
                super::activate(state, &ask_id, to.clone());
                attach::dropped(state, &ask_id, &to, paths);
            },
        )
        .on_drop_hover(move |state: &mut State, over: bool, _: &mut Tx| {
            state.window.asks.dropping_on = over.then(|| hovered.clone());
        })
}

fn note_closed(at: &At, t: &Tokens) -> El {
    let add = Button::new("Add a note")
        .size(Size::Compact)
        .look(Look::Quiet);
    let add = match at.in_panel() {
        true => El::from(
            add.trailing(keycaps(["n"], t))
                .help("Add a note to your answer (n)")
                .on_press(|state: &mut State, tx: &mut Tx| {
                    super::open_note(state, tx);
                })
                .build(t),
        )
        .label("Add a note n"),
        false => {
            let (ask, field) = (at.ask.clone(), at.key(NOTE));
            El::from(
                add.on_press(move |state: &mut State, tx: &mut Tx| {
                    super::press_note(state, &ask);
                    tx.focus_when_shown_and_reveal(
                        field.clone(),
                        tx.by_keys() || tx.focus_visible(),
                    );
                })
                .build(t),
            )
        }
    }
    .key(at.key(ADD_NOTE));
    Inline::loose()
        .key("asks.files")
        .w_full()
        .child(add)
        .child(attach_button(at, t))
}

fn attach_button(at: &At, t: &Tokens) -> El {
    let id = at.ask.clone();
    El::from(
        Button::new("Attach file")
            .size(Size::Compact)
            .look(Look::Plain)
            .on_press(move |_: &mut State, tx: &mut Tx| attach::pick(&id, Stop::Note, tx))
            .build(t)
            .key(at.key(ATTACH)),
    )
}

fn drafted_files(at: &At, files: &[&File], t: &Tokens) -> El {
    let pick = attach_button(at, t);
    let paste = if attn_ui::platform() == rune::KeyPlatform::Mac {
        "⌘V pastes a screenshot"
    } else {
        "Ctrl+V pastes a screenshot"
    };
    Inline::loose()
        .key("asks.files")
        .role("list")
        .label("Attached files")
        .w_full()
        .children(file_tray(at, files, t))
        .child(pick)
        .child(words(paste, Type::Small, t.text_tertiary))
}

fn file_tray<'a>(
    at: &'a At,
    files: &'a [&'a File],
    t: &'a Tokens,
) -> impl Iterator<Item = El> + 'a {
    files.iter().map(move |file| {
        let (ask_id, file_id) = (at.ask.clone(), file.id.clone());
        let remove = icon_button(
            at.key(remove_file_key(&file.id)),
            format!("Remove {}", file.name),
            glyph::TIMES,
            IconSize::Small,
        )
        .on_press(move |state: &mut State, tx: &mut Tx| {
            attach::remove(state, &ask_id, &file_id, tx)
        })
        .build(t)
        .into();
        let status = match (file.failed(), file.uploading()) {
            (Some(_), _) => "failed",
            (None, true) => "uploading",
            (None, false) => "ready",
        };
        let key = format!("asks.file.{}", file.id);
        if let Some(picture) = file.picture.as_ref().filter(|p| p.is_ready()) {
            let frame = rune::el()
                .role("image")
                .size(TILE.0, TILE.1)
                .label(file.name.clone())
                .pixels_fit(picture.pixels(), SurfaceFit::Fill);
            return image_tile(key, &file.name, Some(frame), TILE, Some(remove), t)
                .a11y_value(status);
        }
        let detail = match status {
            "failed" => "Failed".to_owned(),
            "uploading" => "Attaching…".to_owned(),
            _ => file_size(file.size),
        };
        file_chip(
            key,
            &file.name,
            file_kind(&file.name, file.picture.is_some()),
            &detail,
            Some(remove),
            t,
        )
        .a11y_value(status)
    })
}

fn sent_files(key: &str, files: &[&attn_protocol::Attachment], t: &Tokens) -> El {
    Inline::loose()
        .key(key.to_owned())
        .role("list")
        .label("Attached files")
        .w_full()
        .children(files.iter().map(|file| {
            file_chip(
                format!("asks.file.{}", file.id),
                &file.name,
                file_kind(&file.name, file.media_type.starts_with("image/")),
                file_size(file.bytes.max(0) as u64),
                None,
                t,
            )
        }))
}

pub(super) fn field_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let m = ev.mods;
    match ev.key {
        Key::Enter if m.cmd || m.ctrl => super::send(state, tx),
        Key::Escape if super::is_open(state) => super::close(state, tx),
        Key::Escape => tx.focus_and_reveal(super::SHEET, false),
        Key::Tab if !(m.cmd || m.ctrl || m.alt) => {
            return super::tab(state, if m.shift { -1 } else { 1 }, tx);
        }
        _ => return false,
    }
    true
}

fn footer(state: &State, item: &Item<'_>, stands: Stands, has_commands: bool, t: &Tokens) -> Block {
    let ask = item.ask;
    let snoozable = item
        .holder
        .filter(|s| !crate::outpost::offline(s, &state.facts));
    let snoozed = snoozable
        .is_some_and(|s| queue::is_snoozed(s.turn_snoozed_until.as_deref(), state.window.now_ms));
    let mut hints: Vec<(&[&str], &str)> = Vec::new();
    match stands {
        Stands::Dialog { several } => {
            if several {
                hints.push((&["j", "k"], "next · previous"));
            }
            if item.holder.is_some() {
                hints.push((&["o"], "open agent"));
            }
        }
        Stands::Tile { .. } => {
            hints.push((&["]", "["], "next · previous"));
            hints.push((&["esc"], "open agent"));
        }
    }
    let draft = state.window.asks.drafts.get(&ask.id);
    let picks: Option<[String; 1]> = match (ask.reply.is_none(), super::active(state, ask)) {
        (true, Stop::Question(key)) => questions(ask)
            .find(|q| q.key == key && Kind::of(q).chooses() && !q.choices.is_empty())
            .map(|q| [format!("1–{}", q.choices.len().min(9))]),
        _ => None,
    };
    let picks_said: Vec<&str> = picks.iter().flatten().map(String::as_str).collect();
    if !picks_said.is_empty() {
        hints.push((&picks_said, "pick"));
        hints.push((&["↑", "↓", "space"], "move · pick"));
    }
    if ask.reply.is_none() && super::stops(ask, draft).len() > 2 {
        hints.push((&["⇥"], "next question"));
    }
    if ask.reply.is_none() {
        hints.push((&["q"], "quote"));
    }
    if ask.reply.is_none() && has_commands {
        hints.push((&["t"], "open command"));
    }
    if snoozable.is_some() {
        hints.push((&["s"], if snoozed { "unsnooze" } else { "snooze" }));
    }
    let tabs = state
        .window
        .asks
        .panels
        .of(&ask.id)
        .map(|panel| panel.tabs.len());
    let tab_keys = [
        scoped_label(crate::keymap::ScopedCommand::AsksNextTab),
        scoped_label(crate::keymap::ScopedCommand::AsksPrevTab),
    ];
    let tab_keys: Vec<&str> = tab_keys.iter().map(String::as_str).collect();
    let close_key = [scoped_label(crate::keymap::ScopedCommand::AsksCloseTab)];
    let close_key: Vec<&str> = close_key.iter().map(String::as_str).collect();
    if tabs.is_some_and(|n| n > 1) {
        hints.push((&tab_keys, "next · previous tab"));
    }
    if tabs.is_some() {
        hints.push((&close_key, "close tab"));
    }
    hints.push((&["c"], "copy"));
    if let Stands::Dialog { .. } = stands {
        hints.push((&["r"], "replied"));
        hints.push((&["esc"], "close"));
    }
    let more = match stands {
        Stands::Tile { more } if more > 0 => Some(more_waiting(more, t)),
        _ => None,
    };
    let on_the_ask: Vec<El> = match stands {
        Stands::Dialog { .. } => vec![],
        Stands::Tile { .. } => (std::iter::once(copy_ask(t)))
            .chain(snooze_asker(state, item, t))
            .chain(show_seed(ask, t))
            .collect(),
    };
    let accept = (ask.reply.is_none()
        && super::recommended_plan(ask, draft).len() > 1
        && state.window.asks.sending.is_none())
    .then(|| {
        let id = ask.id.clone();
        El::from(
            Button::new("Accept all recommended")
                .size(Size::Compact)
                .look(Look::Plain)
                .trailing(keycaps(["a"], t))
                .on_press(move |state: &mut State| super::accept_recommended(state, &id))
                .build(t)
                .key("asks.accept"),
        )
        .label("Accept all recommended a")
    });
    let action = match &ask.reply {
        Some(reply) => {
            let age = queue::turn_age(Some(&reply.answered_at), state.window.now_ms);
            let did = if super::dismissed(ask) {
                "Dismissed"
            } else {
                "Replied"
            };
            let said = if age == "now" {
                format!("{did} just now")
            } else {
                format!("{did} {age} ago")
            };
            let when = words(said.clone(), Type::Small, t.text_tertiary)
                .key("asks.replied-when")
                .label(said);
            Inline::loose()
                .key("asks.replied-actions")
                .child(when)
                .child(follow_up_button(state, item, t))
        }
        None => send_control(state, item, &At::panel(&ask.id), t),
    };
    let showing_keys = state.window.asks.keys_shown;
    let keys = El::from(
        Button::new("Keys")
            .size(Size::Compact)
            .look(Look::Quiet)
            .chosen(showing_keys)
            .trailing(keycaps(["?"], t))
            .help(if showing_keys {
                "Hide Asks keys (?)"
            } else {
                "Show Asks keys (?)"
            })
            .on_press(toggle_keys)
            .build(t)
            .key("asks.keys"),
    )
    .label("Keys ?");
    let hints_said = hints
        .iter()
        .map(|(keys, said)| format!("{} {said}", keys.join(" ")))
        .collect::<Vec<_>>()
        .join(" · ");
    let hints = showing_keys.then(|| {
        Inline::loose()
            .key("asks.hints")
            .label(hints_said)
            .min_w(0.0)
            .children(
                hints
                    .into_iter()
                    .map(|(keys, said)| keys_hint(keys.iter().copied(), said, t).a11y_hidden()),
            )
    });
    Block::custom(
        "asks.footer.block",
        Inline::loose()
            .key("asks.footer")
            .w_full()
            .child(
                Inline::loose()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(keys)
                    .children(on_the_ask)
                    .children(hints),
            )
            .children(more)
            .children(accept)
            .child(action),
    )
}

fn more_waiting(more: usize, t: &Tokens) -> El {
    let said = format!("{more} more waiting on this agent");
    Inline::tight()
        .key("asks.more")
        .role("note")
        .label(said.clone())
        .child(dot(t.accent, DotShape::Filled, DotSize::Small))
        .child(words(said, Type::Small, t.text_secondary).single_line())
}

/// What sends the answer to an open ask, or dismisses one that asks nothing.
fn send_control(state: &State, item: &Item<'_>, at: &At, t: &Tokens) -> El {
    let ask = item.ask;
    let draft = state.window.asks.drafts.get(&ask.id);
    let sending = state.window.asks.sending.is_some();
    let waiting = draft.is_some_and(|d| d.sends_after_upload.is_some());
    let stops = super::panel::runs_command(state, &ask.id);
    let (key, said, enabled) = if super::dismissible(ask, draft) {
        let said = match (sending, stops) {
            (true, _) => "Dismissing…",
            (false, true) => "Dismiss and stop",
            (false, false) => "Dismiss",
        };
        ("asks.dismiss", said, !sending)
    } else {
        let said = match (sending || waiting, item.to_chief, stops) {
            (true, ..) => "Sending…",
            (false, true, false) => "Send to Chief",
            (false, true, true) => "Send to Chief and stop",
            (false, false, false) => "Send",
            (false, false, true) => "Send and stop",
        };
        let sendable = draft.is_some_and(|d| d.sendable(ask));
        ("asks.send", said, sendable && !sending && !waiting)
    };
    if at.in_panel() {
        return primary_action(key, said, enabled, t);
    }
    let id = at.ask.clone();
    El::from(
        Button::new(said)
            .look(Look::Primary)
            .size(Size::Compact)
            .disabled(!enabled)
            .on_press(move |state: &mut State, tx: &mut Tx| super::send_shown(state, &id, tx))
            .build(t),
    )
    .key(at.key(key))
}

/// An ask drawn in a module screen, away from the Asks panel: open, or answered with its answer.
pub(super) fn part(state: &State, ask: &Ask, at: &At, t: &Tokens) -> El {
    let item = Item::of(ask, &state.facts);
    let (blocks, _) = article(state, &item, at, None, t);
    let sends = ask.reply.is_none() && !super::brief(state, ask);
    let send = sends.then(|| Block::custom("asks.send.block", send_control(state, &item, at, t)));
    Reader::new()
        .push_all(blocks)
        .push_all(send)
        .bare(t)
        .key(at.key(ASK_VIEW))
        .role("group")
        .label(Line::plain(&ask.subject))
}

fn primary_action(key: &'static str, said: &'static str, enabled: bool, t: &Tokens) -> El {
    El::from(
        Button::new(said)
            .look(Look::Primary)
            .disabled(!enabled)
            .trailing(keycaps([send_chord()], t))
            .on_press(super::send)
            .build(t)
            .key(key),
    )
    .label(format!("{said} {}", send_chord()))
}

fn keyed_path(path: &str) -> String {
    path.split('/')
        .filter(|part| !part.starts_with('#'))
        .collect::<Vec<_>>()
        .join("/")
}

/// How far above the selection's first line the Quote button floats, and the least room it
/// keeps from the sheet's edges.
const QUOTE_ABOVE: f32 = 6.0;
const QUOTE_EDGE: f32 = 8.0;

fn quote_button(text: &str, t: &Tokens) -> Option<El> {
    let first = rune::memo::window_layout(text)?;
    let sheet = rune::memo::window_layout(super::SHEET)?;
    let [w, h] = rune::memo::layout_size(QUOTE).unwrap_or([96.0, 28.0]);
    let left = (first[0] - sheet[0]).clamp(QUOTE_EDGE, (sheet[2] - w - QUOTE_EDGE).max(QUOTE_EDGE));
    let above = first[1] - sheet[1] - h - QUOTE_ABOVE;
    let top = if above >= QUOTE_EDGE {
        above
    } else {
        first[1] - sheet[1] + first[3] + QUOTE_ABOVE
    };
    if top + h > sheet[3] - QUOTE_EDGE {
        return None;
    }
    Some(
        El::from(
            Button::new("Quote")
                .size(Size::Compact)
                .look(Look::Primary)
                .trailing(keycaps(["q"], t))
                .help("Quote the selection in your note (q)")
                .on_press(|state: &mut State, tx: &mut Tx| {
                    super::quote(state, tx);
                })
                .build(t)
                .key(QUOTE),
        )
        .label("Quote q")
        .keeps_text_selection()
        .absolute(left, top),
    )
}

fn follow_up_button(state: &State, item: &Item<'_>, t: &Tokens) -> El {
    let ask = item.ask;
    let Some(draft) = state.window.asks.follow_ups.get(&ask.id) else {
        return El::from(
            Button::new("Follow up")
                .size(Size::Compact)
                .look(Look::Plain)
                .trailing(keycaps(["f"], t))
                .on_press(super::follow_up)
                .build(t)
                .key("asks.follow-up"),
        )
        .label("Follow up f");
    };
    let sending = state.window.asks.sending.is_some();
    let said = if sending {
        "Sending…"
    } else if item.to_chief {
        "Send to Chief"
    } else {
        "Send follow-up"
    };
    primary_action(
        "asks.follow-up.send",
        said,
        !sending && !draft.edit.text.trim().is_empty(),
        t,
    )
}

fn toggle_keys(state: &mut State, _: &mut Tx) {
    state.window.asks.keys_shown = !state.window.asks.keys_shown;
}

fn toggle_replied(state: &mut State, tx: &mut Tx) {
    state.window.asks.show_replied = !state.window.asks.show_replied;
    if state.window.asks.show_replied && state.shown_ask().is_none() {
        state.window.asks.selected = state.asks_items().first().map(|i| i.ask.id.clone());
    }
    state.tick(tx);
    super::follow(state, tx);
}

fn leave(state: &mut State, tx: &mut Tx) {
    if tx.by_keys() && super::panel::view_holds_keys(tx) {
        super::focus_active(state, tx);
    } else if super::is_open(state) {
        super::close(state, tx);
    } else {
        super::tile::leave(state, tx);
    }
}

fn sheet_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if tx.focused() == Some(super::panel::TERMINAL) {
        return false;
    }
    let m = ev.mods;
    if panel_key(state, ev, tx) {
        return true;
    }
    if ev.key == Key::Escape {
        leave(state, tx);
        return true;
    }
    if ev.key == Key::Tab && !(m.cmd || m.ctrl || m.alt) {
        return super::tab(state, if m.shift { -1 } else { 1 }, tx);
    }
    if tx.text_focused() || m.cmd || m.ctrl || m.alt {
        return false;
    }
    match ev.key {
        Key::Down if !m.shift => return super::arrow(state, 1, tx),
        Key::Up if !m.shift => return super::arrow(state, -1, tx),
        _ => {}
    }
    let Key::Text(typed) = &ev.key else {
        return false;
    };
    if let Ok(n) = typed.parse::<usize>() {
        return super::number(state, n, tx);
    }
    let shown = state.shown_ask();
    let ask = shown
        .as_ref()
        .and_then(|(id, _)| state.facts.asks.iter().find(|a| a.id == *id))
        .cloned();
    let holder = ask
        .as_ref()
        .and_then(|a| Item::of(a, &state.facts).holder)
        .map(|s| s.id.clone());
    match typed.as_str() {
        "j" => super::step(state, 1, tx),
        "k" => super::step(state, -1, tx),
        "]" if !super::is_open(state) => super::step(state, 1, tx),
        "[" if !super::is_open(state) => super::step(state, -1, tx),
        "r" if super::is_open(state) => toggle_replied(state, tx),
        "c" if ask.is_some() => super::copy(state, tx),
        "q" => return super::quote(state, tx),
        "n" => return super::open_note(state, tx),
        "?" => toggle_keys(state, tx),
        "f" if ask.as_ref().is_some_and(|a| a.reply.is_some()) => super::follow_up(state, tx),
        "a" => match &ask {
            Some(ask)
                if ask.reply.is_none()
                    && super::recommended_plan(ask, state.window.asks.drafts.get(&ask.id))
                        .len()
                        > 1 =>
            {
                super::accept_recommended(state, &ask.id)
            }
            _ => return false,
        },
        "o" => match holder {
            Some(session) => super::open_agent(state, &session, tx),
            None => return false,
        },
        "s" if holder.is_some() => super::toggle_snooze(state, tx),
        "g" => match ask
            .as_ref()
            .and_then(|a| Some((a.id.clone(), a.seed_id.clone()?)))
        {
            Some((ask, seed)) => place::show(state, Thing::Seed(seed), From::Ask(ask), tx),
            None => return false,
        },
        "t" => match &ask {
            Some(ask) if ask.reply.is_none() && !super::commands::of(ask).is_empty() => {
                super::panel::open_command(state, &ask.id, 0, tx)
            }
            _ => return false,
        },
        _ => return false,
    }
    true
}

pub(crate) fn run_scoped(
    state: &mut State,
    command: crate::keymap::ScopedCommand,
    tx: &mut Tx,
) -> bool {
    if crate::visibility::ask_is_filled_over(state) {
        let the_field_hears_it = tx.text_focused();
        return !the_field_hears_it;
    }
    match command {
        crate::keymap::ScopedCommand::AsksSend => {
            super::send(state, tx);
            true
        }
        crate::keymap::ScopedCommand::AsksNextTab => super::panel::step(state, 1, tx),
        crate::keymap::ScopedCommand::AsksPrevTab => super::panel::step(state, -1, tx),
        crate::keymap::ScopedCommand::AsksCloseTab => super::panel::close_tab(state, tx),
        _ => false,
    }
}

pub(crate) fn panel_surface_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if super::panel::shows_artifact(state) && artifact_key(state, ev, tx) {
        return true;
    }
    if ev.key == Key::Escape && crate::artifact::comments::on(state, &PageId::Asks) {
        crate::artifact::comments::leave(state, &PageId::Asks, tx);
        return true;
    }
    (super::panel::shown_surface(state).is_some() && surface_key(state, ev, tx))
        || ((super::panel::shown_text(state).is_some()
            || super::panel::shown_screen(state).is_some())
            && view_key(state, ev, tx))
}

pub(crate) fn panel_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if panel_surface_key(state, ev, tx) {
        return true;
    }
    state
        .keymap
        .scoped_command(crate::keymap::CommandScope::AsksPanel, ev, tx)
        .is_some_and(|command| run_scoped(state, command, tx))
}

fn artifact_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    use crate::action::Action;
    if crate::artifact::comments::send_key(state, &PageId::Asks, ev, tx) {
        return true;
    }
    let ctx = crate::keys::context(state, tx, false);
    let action = match state.keymap.resolve(ev, tx, &ctx) {
        Press::Action(action) | Press::Held(action) => action,
        _ => return false,
    };
    match action {
        Action::TerminalToggleMaximize => {
            if super::panel::toggle_wide(state) {
                crate::browser::asks_page_keys_beside(state, super::SHEET);
                tx.focus_and_reveal(super::SHEET, false);
            } else {
                crate::browser::asks_page_lets_go(state, tx);
                super::focus_active(state, tx);
            }
            true
        }
        Action::TerminalFocusRight => crate::browser::asks_page_takes_keys(state, tx),
        Action::TerminalFocusLeft => {
            crate::browser::asks_page_lets_go(state, tx);
            true
        }
        Action::NotebookComment => crate::artifact::comments::toggle(state, &PageId::Asks, tx),
        action if crate::keymap::page_key(&action) == Some(crate::keymap::PageKey::Reload) => {
            crate::artifact::load_offered(state, &PageId::Asks)
        }
        _ => false,
    }
}

fn view_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    use crate::action::Action;
    let ctx = crate::keys::context(state, tx, false);
    let is_covered = crate::visibility::ask_is_filled_over(state);
    match state.keymap.resolve(ev, tx, &ctx) {
        Press::Action(Action::TerminalFocusRight | Action::TerminalFocusLeft)
        | Press::Held(Action::TerminalFocusRight | Action::TerminalFocusLeft)
            if is_covered =>
        {
            true
        }
        Press::Action(Action::TerminalFocusRight) | Press::Held(Action::TerminalFocusRight) => {
            super::panel::give_view_keys(state, tx)
        }
        Press::Action(Action::TerminalFocusLeft) | Press::Held(Action::TerminalFocusLeft) => {
            super::focus_active(state, tx);
            true
        }
        _ => false,
    }
}

fn surface_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    use crate::action::Action;
    let ctx = crate::keys::context(state, tx, false);
    let action = match state.keymap.resolve(ev, tx, &ctx) {
        Press::Action(action) | Press::Held(action) => action,
        _ => return false,
    };
    match action {
        Action::TerminalToggleMaximize => {
            super::panel::toggle_wide(state);
            true
        }
        Action::TerminalFocusRight => super::panel::give_script_keys(state, tx),
        Action::TerminalFocusLeft => {
            super::panel::hand_back(state, tx);
            true
        }
        _ => false,
    }
}

pub(crate) fn chip(leaf: &str, session: &str, chip: &Chip, level: ChipLevel, t: &Tokens) -> El {
    let id = chip.ask.clone();
    let chat_of_a_bot = chip.of_a_bot.then(|| session.to_owned());
    let el = ask_chip(chip, level).build(t).key(chip_key(leaf)).on_press(
        move |state: &mut State, tx: &mut Tx| {
            header_pop::close(state);
            match &chat_of_a_bot {
                Some(chat) => crate::chat::question::go_to(state, chat, &id, tx),
                None => super::show(state, Some(&id), tx),
            }
        },
    );
    header_pop::hovers(el, leaf, session, What::Ask)
}

fn ask_chip(chip: &Chip, level: ChipLevel) -> AskChip {
    let label = if chip.more > 0 {
        format!("Open ask: {}, and {} more", chip.subject, chip.more)
    } else {
        format!("Open ask: {}", chip.subject)
    };
    let up_to = match level {
        ChipLevel::Full => None,
        ChipLevel::Short => Some(CHIP_SHORT),
        ChipLevel::Icon => return AskChip::new(label).of_a_bot(chip.of_a_bot),
    };
    AskChip::new(label)
        .subject(chip.subject.clone(), up_to)
        .more(chip.more)
        .of_a_bot(chip.of_a_bot)
}

pub(crate) fn chip_widths(chip: &Chip) -> crate::desktop::Widths {
    let full = ask_chip(chip, ChipLevel::Full).width();
    let short = ask_chip(chip, ChipLevel::Short).width();
    crate::desktop::Widths {
        full,
        short: (short < full).then_some(short),
        icon: Some(ask_chip(chip, ChipLevel::Icon).width()),
    }
}

pub(crate) fn chip_key(leaf: &str) -> String {
    header_pop::anchor(leaf, What::Ask)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ChipLevel {
    Full,
    Short,
    Icon,
}

pub(crate) const CHIP_SHORT: f32 = 120.0;

pub(crate) fn preview(state: &State, pop: &Pop, t: &Tokens) -> Option<El> {
    let session = state
        .facts
        .sessions
        .iter()
        .find(|s| s.id.as_str() == pop.session)?;
    let asks = super::in_header(&state.facts, session);
    if asks.is_empty() {
        return None;
    }
    let previews = asks.iter().map(|ask| {
        let key = format!("asks.preview.{}", ask.id);
        let draft = state.window.asks.drafts.get(&ask.id);
        Block::custom(format!("{key}.slot"), previewed(ask, draft, &key, t))
    });
    Some(
        Popover::new(pop.surface(), "Open asks from this agent")
            .push_all(previews)
            .shown_only()
            .build(t)
            .on_hover_change(|state: &mut State, inside, tx: &mut Tx| {
                header_pop::hover_popover(state, inside, tx)
            })
            .anchored_fit(pop.anchor(), Side::Bottom, rune::Align::End, 4.0),
    )
}

fn previewed(ask: &Ask, draft: Option<&super::Draft>, key: &str, t: &Tokens) -> El {
    let id = ask.id.clone();
    let active = super::active_questions(ask, super::AnswerSource::Draft(draft));
    let questions = questions(ask)
        .filter(|q| active.contains(q.key.as_str()))
        .enumerate()
        .map(|(n, q)| {
            let lines: Vec<El> = match Kind::of(q) {
                Kind::Text => vec![words("Written answer", Type::Small, t.text_tertiary)],
                Kind::File => vec![words("A file or screenshot", Type::Small, t.text_tertiary)],
                Kind::Number => vec![words(
                    super::number_preview(q),
                    Type::Small,
                    t.text_tertiary,
                )],
                Kind::Unknown => vec![words("Update attn to answer", Type::Small, t.text_tertiary)],
                _ => q
                    .choices
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        let recommended = q.recommended.as_deref() == Some(c.label.as_str());
                        let choice = format!("{key}.q.{n}.choice.{i}");
                        Inline::tight()
                            .child(
                                words(Line::plain(&c.label), Type::Small, t.text_secondary)
                                    .key(format!("{choice}.name"))
                                    .wrap()
                                    .min_w(0.0)
                                    .shrink(),
                            )
                            .children(c.description.as_deref().map(|d| {
                                words(Line::plain(d), Type::Small, t.text_tertiary)
                                    .wrap()
                                    .min_w(0.0)
                                    .shrink()
                            }))
                            .children(recommended.then(|| {
                                El::from(tag(
                                    format!("{choice}.recommended"),
                                    "Recommended",
                                    Tone::Accent,
                                    t,
                                ))
                            }))
                    })
                    .collect(),
            };
            Stack::tight()
                .child(words(Line::plain(&q.prompt), Type::Body, t.text_primary).wrap())
                .children(lines)
        });
    let answer = Button::new("Answer")
        .size(Size::Compact)
        .look(Look::Plain)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            header_pop::close(state);
            super::show(state, Some(&id), tx)
        })
        .build(t);
    Stack::tight()
        .key(key.to_owned())
        .role("group")
        .label(Line::plain(&ask.subject))
        .child(words(Line::plain(&ask.subject), Type::Name, t.text_primary).wrap())
        .children(questions)
        .child(El::from(answer).key(format!("{key}.answer")).self_start())
}

pub(crate) fn title_button(state: &State, t: &Tokens) -> Option<El> {
    if !super::available(&state.facts) {
        return None;
    }
    let in_queue = crate::sidebar::queue::holds_asks(&state.facts);
    let count = match in_queue {
        true => 0,
        false => super::open_count(&state.facts, state.window.now_ms),
    };
    let keys = state
        .keymap
        .binding(&crate::Action::DockAsks)
        .map(|b| format!(" ({})", state.keymap.label(b)))
        .unwrap_or_default();
    let label = match count {
        0 => format!("Asks{keys}"),
        1 => format!("1 open ask{keys}"),
        n => format!("{n} open asks{keys}"),
    };
    let open = super::is_open(state);
    let button = icon_button(
        "titlebar.asks",
        label,
        &attn_ui::icon::ASKS,
        IconSize::Regular,
    );
    let button = match count {
        0 => button.ink(crate::title_bar::tool_ink(open, t)),
        n => button.count(Some(n.to_string())),
    };
    let button = El::from(
        button
            .selected(open)
            .on_press(|state: &mut State, tx: &mut Tx| super::toggle(state, tx))
            .build(t),
    );
    let button = crate::title_bar::opens(button, open);
    let button = match in_queue {
        true => button,
        false => button.a11y_value(count.to_string()),
    };
    let pulse = match state.window.asks.motion.pulse {
        Some(pulse) if count > 0 && !open => Some((pulse.kind, pulse.played)),
        _ => None,
    };
    Some(attention::pop_bloom(
        "titlebar.asks.motion",
        pulse,
        button,
        t,
    ))
}
