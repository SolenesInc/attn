use crate::reads::Reads as _;
use std::cell::Cell;
use std::rc::Rc;

use attn_client::Row;
use attn_protocol::{
    ApprovalRule, ChatApprovalChoice, ChatApproveMessage, ChatCallApproval, ChatPermissionMode,
};
use attn_ui::Tokens;
use attn_ui::blocks::{DiffSign, approval_answers, approval_card, approval_kept, approval_pattern};
use attn_ui::system::{Button, FieldState, Look, Size, TextInput, line_box};
use rune::{El, Key, KeyEvent, TextEdit, Tx};
use serde::Deserialize;
use serde_json::Value;

use super::{Tile, rules};
use crate::State;
use crate::requests::Answer;

pub(super) const PLACEHOLDER: &str = "Write to refuse with a reason, or answer on the card";

/// The lasting answers a waiting call offers: the words of each command no rule covers yet, and
/// for each choice how many of them each command keeps, 0 for the command exact.
struct Lasting {
    commands: Vec<Vec<String>>,
    choices: Vec<Vec<usize>>,
    pick: usize,
}

impl Lasting {
    fn of(value: &Value) -> Option<Lasting> {
        let approval = ChatCallApproval::deserialize(value.get("approval")?).ok()?;
        let commands = approval.commands.filter(|commands| !commands.is_empty())?;
        let choices: Vec<Vec<usize>> = (approval.choices?.into_iter())
            .map(|choice| {
                if choice.len() != commands.len() {
                    return None;
                }
                (choice.into_iter().zip(&commands))
                    .map(|(keep, words)| usize::try_from(keep).ok().filter(|&k| k <= words.len()))
                    .collect()
            })
            .collect::<Option<_>>()?;
        if choices.is_empty() {
            return None;
        }
        let pick = (approval.pick.and_then(|pick| usize::try_from(pick).ok()))
            .filter(|&pick| pick < choices.len())
            .unwrap_or(0);
        Some(Lasting {
            commands,
            choices,
            pick,
        })
    }

    fn patterns(&self, choice: usize) -> Vec<String> {
        let mut patterns: Vec<String> = Vec::new();
        for (words, &keep) in self.commands.iter().zip(&self.choices[choice]) {
            let pattern = match keep {
                0 => words.join(" "),
                keep => format!("{} *", words[..keep].join(" ")),
            };
            if !patterns.contains(&pattern) {
                patterns.push(pattern);
            }
        }
        patterns
    }

    fn resolve(&self, moved: Option<usize>) -> usize {
        moved
            .filter(|&pick| pick < self.choices.len())
            .unwrap_or(self.pick)
    }
}

fn lasting_of(tile: &Tile, key: &str) -> Option<(Lasting, usize)> {
    let item = tile.items.iter().find(|item| item.key == key)?;
    let lasting = Lasting::of(item.row.value())?;
    let pick = lasting.resolve(pick_of(tile, key));
    Some((lasting, pick))
}

/// The choice the person moved the card keyed `key` to, if they moved it.
pub(super) fn pick_of(tile: &Tile, key: &str) -> Option<usize> {
    tile.picks.get(key).copied()
}

pub(super) fn waits(tile: &Tile) -> bool {
    !tile.waiting.is_empty()
}

/// The waiting call the keys answer: the one selected while it still waits, else
/// the oldest.
pub(super) fn selected(tile: &Tile) -> Option<&str> {
    let waiting = |key: &&str| tile.waiting.iter().any(|w| w == key);
    (tile.selected.as_deref().filter(waiting)).or_else(|| tile.waiting.first().map(String::as_str))
}

/// Whether the card keyed `key` shows it is selected: it is the selected one of two or more.
pub(super) fn shows_selection(tile: &Tile, key: &str) -> bool {
    tile.waiting.len() > 1 && selected(tile) == Some(key)
}

fn reason_key(pane: &str) -> String {
    format!("tile.{pane}.chat.reason")
}

fn card_key(pane: &str, call: &str) -> String {
    format!("tile.{pane}.chat.card.{call}")
}

fn answers_key(pane: &str, call: &str) -> String {
    format!("tile.{pane}.chat.card.{call}.answers")
}

fn tile_of<'a>(state: &'a mut State, session: &str) -> Option<&'a mut Tile> {
    state.window.desk.chats.tiles.get_mut(session)
}

/// The keys of a chat with a waiting call, outside text fields: ⏎ allows the selected call now and
/// ⌥⏎ for this session, each only once the card is in sight, Esc refuses it, R opens its reason
/// line, ← and → move its pattern, and Tab selects the next waiting call. A card the row keys
/// stand on is the one they answer; while they stand on another row, the keys stay that row's.
pub(super) fn key(
    state: &mut State,
    (pane, session): (&str, &str),
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if ev.mods.cmd || ev.mods.ctrl {
        return false;
    }
    let Some(tile) = state.window.desk.chats.tiles.get(session) else {
        return false;
    };
    let on_card = tile
        .row()
        .filter(|on| tile.waiting.iter().any(|key| key == on));
    if tile.row().is_some() && on_card.is_none() {
        return false;
    }
    let Some(selected) = on_card.or_else(|| selected(tile)).map(str::to_owned) else {
        return false;
    };
    let lasting = lasting_of(tile, &selected).map(|(lasting, _)| lasting.choices.len());
    let plain = !ev.mods.shift && !ev.mods.alt;
    match (&ev.key, ev.mods.alt) {
        (Key::Enter, false) if plain => answer_in_sight(
            state,
            (pane, session),
            &selected,
            ChatApprovalChoice::Now,
            tx,
        ),
        (Key::Enter, true) if !ev.mods.shift && lasting.is_some() => answer_in_sight(
            state,
            (pane, session),
            &selected,
            ChatApprovalChoice::Session,
            tx,
        ),
        (Key::Escape, false) if plain => answer(
            state,
            session,
            &selected,
            ChatApprovalChoice::Refuse,
            None,
            tx,
        ),
        (Key::Text(typed), false) if typed.eq_ignore_ascii_case("r") => {
            open_reason(state, (pane, session), &selected, tx)
        }
        (Key::Tab, false) if plain => step_selection(state, (pane, session), tx),
        (Key::Left, false) if plain && lasting.is_some_and(|choices| choices > 1) => {
            step_pick(state, session, &selected, -1)
        }
        (Key::Right, false) if plain && lasting.is_some_and(|choices| choices > 1) => {
            step_pick(state, session, &selected, 1)
        }
        _ => return false,
    }
    true
}

fn step_pick(state: &mut State, session: &str, key: &str, by: isize) {
    let chats = &mut state.window.desk.chats;
    let Some(tile) = chats.tiles.get_mut(session) else {
        return;
    };
    let Some((lasting, pick)) = lasting_of(tile, key) else {
        return;
    };
    let next = pick
        .saturating_add_signed(by)
        .min(lasting.choices.len() - 1);
    tile.picks.insert(key.to_owned(), next);
    chats.revision += 1;
}

/// Answers the card keyed `key` when the whole of it is in sight (or, for a card taller than the
/// view, its buttons and the command above them), and otherwise brings it into sight, so a key
/// never allows a call the person cannot see.
fn answer_in_sight(
    state: &mut State,
    (pane, session): (&str, &str),
    key: &str,
    choice: ChatApprovalChoice,
    tx: &mut Tx,
) {
    let tile = state.window.desk.chats.tiles.get(session);
    let Some(call) = tile.and_then(|tile| tile.items.iter().find(|item| item.key == key)) else {
        return;
    };
    let card = card_key(pane, call.row.id());
    let answers = answers_key(pane, call.row.id());
    let (pane, session, key) = (pane.to_owned(), session.to_owned(), key.to_owned());
    let answers_rect = Rc::new(Cell::new(None));
    let capture = answers_rect.clone();
    tx.layout_of(answers, move |_: &mut State, laid: Option<[f32; 4]>, _| {
        capture.set(laid);
    });
    tx.layout_of(
        card.clone(),
        move |state: &mut State, laid: Option<[f32; 4]>, tx: &mut Tx| {
            let Some(tile) = state.window.desk.chats.tiles.get(&session) else {
                return;
            };
            if laid.is_some_and(|card_rect| in_sight(tile, card_rect, answers_rect.get())) {
                answer(state, &session, &key, choice, None, tx);
            } else {
                reveal_card(tile, (&pane, &session, &key, &card), laid, tx);
            }
        },
    );
}

fn reveal_card(
    tile: &Tile,
    (pane, session, key, card): (&str, &str, &str, &str),
    laid: Option<[f32; 4]>,
    tx: &mut Tx,
) {
    let view = super::view_key(pane);
    if let Some([_, _, _, h]) = laid
        && h > tile.viewport_h
    {
        tx.scroll_key_to(card, tile.viewport_h - h);
        return;
    }
    if laid.is_some() {
        crate::scroll::row_into_view(view, key.to_owned(), tx);
    } else {
        tx.scroll_into_view_in(view, key.to_owned());
        let (session, card) = (session.to_owned(), card.to_owned());
        tx.layout_of(
            card.clone(),
            move |state: &mut State, laid: Option<[f32; 4]>, tx: &mut Tx| {
                let Some(tile) = state.window.desk.chats.tiles.get(&session) else {
                    return;
                };
                let Some([_, y, _, h]) = laid else {
                    return;
                };
                let bottom = tile.viewport_top_y + tile.viewport_h;
                if h > tile.viewport_h && y + h > bottom + LAYOUT_SLACK {
                    tx.scroll_key_to(card, tile.viewport_h - h);
                }
            },
        );
    }
}

/// Whether a card laid out at `[_, y, _, h]` stands whole inside the chat's view, or, taller than
/// the view, shows its answer buttons (and pattern line) together with the command above them.
fn in_sight(tile: &Tile, [_, y, _, h]: [f32; 4], answers: Option<[f32; 4]>) -> bool {
    if tile.viewport_h <= 0.0 {
        return false;
    }
    let (top, bottom) = (tile.viewport_top_y, tile.viewport_top_y + tile.viewport_h);
    if h <= tile.viewport_h {
        return y >= top - LAYOUT_SLACK && y + h <= bottom + LAYOUT_SLACK;
    }
    if y + h > bottom + LAYOUT_SLACK {
        return false;
    }
    let Some([_, ay, _, ah]) = answers else {
        return y <= top + LAYOUT_SLACK && y + h >= bottom - LAYOUT_SLACK;
    };
    let foot_h = (y + h - ay).max(ah);
    if foot_h > tile.viewport_h {
        return y + h >= top + tile.viewport_h * 0.5;
    }
    if ay < top - LAYOUT_SLACK || ay + ah > bottom + LAYOUT_SLACK {
        return false;
    }
    let body_room = (tile.viewport_h - foot_h).max(0.0);
    let shown_body = (ay - top).max(0.0);
    let need = (body_room * 0.5).min((ay - y).max(0.0));
    shown_body + LAYOUT_SLACK >= need
}

/// Rune reports a move only past half a point, so a rect can sit that far from where it is.
const LAYOUT_SLACK: f32 = 0.5;

fn step_selection(state: &mut State, (pane, session): (&str, &str), tx: &mut Tx) {
    let chats = &mut state.window.desk.chats;
    let Some(tile) = chats.tiles.get_mut(session) else {
        return;
    };
    let keys = &tile.waiting;
    let at = selected(tile).and_then(|selected| keys.iter().position(|key| key == selected));
    let Some(next) = at.map(|at| keys[(at + 1) % keys.len()].clone()) else {
        return;
    };
    tile.selected = Some(next.clone());
    chats.revision += 1;
    crate::scroll::row_into_view(super::view_key(pane), next, tx);
}

fn select(state: &mut State, session: &str, key: &str) {
    let chats = &mut state.window.desk.chats;
    if let Some(tile) = chats.tiles.get_mut(session) {
        tile.selected = Some(key.to_owned());
        chats.revision += 1;
    }
}

fn open_reason(state: &mut State, (pane, session): (&str, &str), key: &str, tx: &mut Tx) {
    let chats = &mut state.window.desk.chats;
    let Some(tile) = chats.tiles.get_mut(session) else {
        return;
    };
    tile.selected = Some(key.to_owned());
    tile.reason = Some((key.to_owned(), TextEdit::default()));
    chats.revision += 1;
    crate::scroll::row_into_view(super::view_key(pane), key.to_owned(), tx);
    tx.focus_and_reveal(reason_key(pane), true);
}

fn close_reason(state: &mut State, session: &str, tx: &mut Tx) {
    let chats = &mut state.window.desk.chats;
    if let Some(tile) = chats.tiles.get_mut(session)
        && tile.reason.take().is_some()
    {
        chats.revision += 1;
        tx.blur();
    }
}

fn refuse_with_reason(state: &mut State, session: &str, tx: &mut Tx) {
    let Some((key, edit)) = tile_of(state, session).and_then(|tile| tile.reason.take()) else {
        return;
    };
    state.window.desk.chats.revision += 1;
    tx.blur();
    let words = Some(edit.text.trim().to_owned()).filter(|words| !words.is_empty());
    answer(state, session, &key, ChatApprovalChoice::Refuse, words, tx);
}

pub(super) fn refuses_with_words(state: &State, session: &str) -> bool {
    (state.window.desk.chats.tiles.get(session))
        .and_then(selected)
        .is_some()
}

/// Sends the message the person wrote while a call waits as their reason for refusing the
/// selected call: true when one waits, and so the message went as the refusal.
pub(super) fn refuse_selected(state: &mut State, session: &str, words: &str, tx: &mut Tx) -> bool {
    let selected = state
        .window
        .desk
        .chats
        .tiles
        .get(session)
        .and_then(selected);
    let Some(key) = selected.map(str::to_owned) else {
        return false;
    };
    answer(
        state,
        session,
        &key,
        ChatApprovalChoice::Refuse,
        Some(words.to_owned()),
        tx,
    );
    true
}

fn answer(
    state: &mut State,
    session: &str,
    key: &str,
    choice: ChatApprovalChoice,
    words: Option<String>,
    tx: &mut Tx,
) {
    let Some(tile) = state.window.desk.chats.tiles.get(session) else {
        return;
    };
    let Some(call) = tile.items.iter().find(|item| item.key == key) else {
        return;
    };
    let patterns = match choice {
        ChatApprovalChoice::Session | ChatApprovalChoice::Always => match lasting_of(tile, key) {
            Some((lasting, pick)) => Some(lasting.patterns(pick)),
            None => return,
        },
        ChatApprovalChoice::Now
        | ChatApprovalChoice::Refuse
        | ChatApprovalChoice::Unrecognized(_) => None,
    };
    let makes_rules = patterns.is_some();
    let message = ChatApproveMessage {
        request_id: state.next_request_id(),
        session_id: attn_protocol::SessionID::new(session),
        call: call.row.id().to_owned(),
        choice,
        patterns,
        words: words.clone(),
        ..ChatApproveMessage::new()
    };
    super::talk::clear_refused(state, session);
    let owner = session.to_owned();
    let then = move |state: &mut State, answer: Answer, tx: &mut Tx| {
        let Err(why) = answer.outcome() else {
            if makes_rules {
                rules::read(state, tx);
            }
            return;
        };
        if let Some(words) = words {
            super::talk::give_back_words(state, &owner, words);
        }
        super::talk::refuse(state, &owner, "Could not send your answer", why);
        state.tick(tx);
    };
    state.ask_as(message.request_id.clone(), &message, then, tx);
}

/// What the call it waits on asks the person: the server whose tool it is, or what its kind says.
fn asks(call: &Value) -> String {
    let server = text(call, "server");
    if !server.is_empty() {
        return format!("Use {server}");
    }
    match text(call, "kind") {
        "read" => "Read a file",
        "edit" => "Edit a file",
        "execute" => "Run a command",
        "search" => "Search",
        "fetch" => "Read a web page",
        "agent" => "Start an agent",
        "plan" => "Make a plan",
        _ => return format!("Use {}", text(call, "name")),
    }
    .to_owned()
}

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value.get(field).and_then(Value::as_str).unwrap_or_default()
}

/// A waiting call's card, keyed by its row, with the reason line in place of its buttons while
/// `reason` holds what the person writes there, and the lasting answers on `pick`, the choice the
/// person moved it to, when the call offers them. `can_go_yolo` adds the button that switches the
/// chat to YOLO, which allows this call and every later one.
pub(super) fn card(
    (pane, session, key): (&str, &str, &str),
    row: &Row,
    (selected, pick, can_go_yolo): (bool, Option<usize>, bool),
    reason: Option<&TextEdit>,
    t: &Tokens,
) -> El {
    let value = row.value();
    let head = format!("Needs your OK · {}", asks(value));
    let question = value
        .get("summary")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let whole = (value.pointer("/approval/command"))
        .or_else(|| value.get("subject"))
        .and_then(Value::as_str);
    let shown = (whole.into_iter())
        .flat_map(str::lines)
        .map(|line| (DiffSign::Kept, line.to_owned()))
        .chain(
            value
                .pointer("/diff/patch")
                .and_then(Value::as_str)
                .into_iter()
                .flat_map(str::lines)
                .map(|line| (super::rows::sign(line), line.to_owned())),
        )
        .collect();
    let button = |label: &'static str, cap: &'static str, look: Look, part: &str| {
        Button::new(label)
            .look(look)
            .size(Size::Compact)
            .keycap(cap)
            .build(t)
            .key(format!("tile.{pane}.chat.card.{part}"))
    };
    let (s, k) = (session.to_owned(), key.to_owned());
    let pressed = |label: &'static str,
                   cap: Option<String>,
                   look: Look,
                   part: &str,
                   choice: ChatApprovalChoice| {
        let (s, k) = (s.clone(), k.clone());
        let built = Button::new(label).look(look).size(Size::Compact);
        let built = match cap {
            Some(cap) => built.keycap(cap),
            None => built,
        };
        El::from(built.build(t))
            .key(format!("tile.{pane}.chat.card.{part}"))
            .on_press(move |state: &mut State, tx: &mut Tx| {
                super::stop_reading(state);
                answer(state, &s, &k, choice.clone(), None, tx)
            })
    };
    let lasting = Lasting::of(value);
    let foot = match reason {
        None => {
            let why = (pane.to_owned(), s.clone(), k.clone());
            let mut answers = vec![pressed(
                "Now",
                Some("↩".into()),
                Look::Primary,
                "now",
                ChatApprovalChoice::Now,
            )];
            if lasting.is_some() {
                answers.push(pressed(
                    "This session",
                    Some(super::talk::chord_label("alt+enter")),
                    Look::Plain,
                    "session",
                    ChatApprovalChoice::Session,
                ));
                answers.push(pressed(
                    "Always",
                    None,
                    Look::Plain,
                    "always",
                    ChatApprovalChoice::Always,
                ));
            }
            answers.push(pressed(
                "Refuse",
                Some("Esc".into()),
                Look::Plain,
                "refuse",
                ChatApprovalChoice::Refuse,
            ));
            answers.push(
                El::from(button("Refuse with a reason…", "R", Look::Plain, "reason")).on_press(
                    move |state: &mut State, tx: &mut Tx| {
                        open_reason(state, (&why.0, &why.1), &why.2, tx)
                    },
                ),
            );
            if can_go_yolo {
                let session = s.clone();
                answers.push(
                    El::from(
                        Button::new("YOLO from now on")
                            .look(Look::Plain)
                            .size(Size::Compact)
                            .build(t),
                    )
                    .key(format!("tile.{pane}.chat.card.yolo"))
                    .on_press(move |state: &mut State, tx: &mut Tx| {
                        super::permission::choose(state, &session, ChatPermissionMode::Yolo, tx)
                    }),
                );
            }
            let pattern = lasting.map(|lasting| {
                let pick = lasting.resolve(pick);
                let said = (lasting.patterns(pick).iter())
                    .map(|pattern| rules::pattern_words(text(value, "name"), pattern))
                    .collect::<Vec<_>>()
                    .join(", ");
                let label = format!("This session or Always allows {said}");
                approval_pattern(said, lasting.choices.len() > 1, t)
                    .key(format!("tile.{pane}.chat.card.{}.pattern", row.id()))
                    .role("group")
                    .label(label)
            });
            std::iter::once(approval_answers(answers).key(answers_key(pane, row.id())))
                .chain(pattern)
                .collect()
        }
        Some(edit) => {
            let (edit_s, submit_s, key_s, refuse_s, back_s) =
                (s.clone(), s.clone(), s.clone(), s.clone(), s.clone());
            let input = TextInput::new(edit)
                .key(reason_key(pane))
                .label("Why you refuse")
                .placeholder("Why? The agent reads this. ↩ refuses, Esc goes back")
                .on_edit(move |state: &mut State| {
                    &mut tile_of(state, &edit_s)
                        .and_then(|tile| tile.reason.as_mut())
                        .expect("the reason line is open")
                        .1
                })
                .on_change(|state: &mut State, _: &mut Tx| state.window.desk.chats.revision += 1)
                .on_submit(move |state: &mut State, tx: &mut Tx| {
                    refuse_with_reason(state, &submit_s, tx)
                })
                .on_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                    let plain = !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift);
                    if plain && ev.key == Key::Escape {
                        close_reason(state, &key_s, tx);
                        return true;
                    }
                    false
                });
            vec![
                El::from(line_box(input, FieldState::Ready, t)).w_full(),
                approval_answers(vec![
                    El::from(button("Refuse", "↩", Look::Primary, "refuse")).on_press(
                        move |state: &mut State, tx: &mut Tx| {
                            super::stop_reading(state);
                            refuse_with_reason(state, &refuse_s, tx)
                        },
                    ),
                    El::from(button("Back", "Esc", Look::Plain, "back")).on_press(
                        move |state: &mut State, tx: &mut Tx| close_reason(state, &back_s, tx),
                    ),
                ]),
            ]
        }
    };
    let (select_s, select_k) = (s, k);
    let why = (value.pointer("/approval/reason").and_then(Value::as_str))
        .filter(|why| !why.is_empty())
        .map(str::to_owned);
    approval_card(head, question, (shown, why), foot, selected, t)
        .key(card_key(pane, row.id()))
        .role("group")
        .label("Needs your OK")
        .on_press(move |state: &mut State| select(state, &select_s, &select_k))
}

/// How the person answered a call that asked first, or the rule that allowed it without asking,
/// as its row says it.
pub(super) fn answered(value: &Value) -> Option<&'static str> {
    let approval = value.get("approval")?;
    Some(match (text(approval, "state"), text(approval, "choice")) {
        ("allowed", "session") => "you allowed it for this session",
        ("allowed", "always") => "you allowed it always",
        ("allowed", "") if approval.get("rule").is_some() => "allowed by your rule",
        ("allowed", _) => "you allowed it once",
        ("refused", _) => "you refused it",
        ("cancelled", _) => "not answered: the run stopped",
        _ => return None,
    })
}

/// The rules a This session or Always answer made: their patterns and scope, and whether they
/// are still in force once the profile's rules are read.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Made {
    patterns: Vec<String>,
    scope: attn_protocol::ApprovalRuleScope,
    ids: Vec<String>,
    in_force: Option<bool>,
}

pub(super) fn made(state: &State, value: &Value) -> Option<Made> {
    let approval = value.get("approval")?;
    if !matches!(text(approval, "choice"), "session" | "always") {
        return None;
    }
    let first = ApprovalRule::deserialize(approval.get("rule")?).ok()?;
    let words = |rule: &ApprovalRule| rules::pattern_words(&rule.tool, &rule.pattern);
    let (patterns, ids, in_force) = match rules::settled(state) {
        Some(held) => {
            let made: Vec<&ApprovalRule> = rules::made_with(held, &first).collect();
            match made.is_empty() {
                true => (vec![words(&first)], Vec::new(), Some(false)),
                false => (
                    made.iter().map(|rule| words(rule)).collect(),
                    made.iter().map(|rule| rule.id.clone()).collect(),
                    Some(true),
                ),
            }
        }
        None => (vec![words(&first)], vec![first.id.clone()], None),
    };
    Some(Made {
        patterns,
        scope: first.scope,
        ids,
        in_force,
    })
}

/// The line under an answered call whose answer made rules: what they allow and where, and
/// "In force · Revoke" while they hold.
pub(super) fn kept((pane, session, call): (&str, &str, &str), made: &Made, t: &Tokens) -> El {
    let place = match made.scope {
        attn_protocol::ApprovalRuleScope::Always => "in every chat",
        attn_protocol::ApprovalRuleScope::Session
        | attn_protocol::ApprovalRuleScope::Unrecognized(_) => "in this session",
    };
    let patterns = made.patterns.join(", ");
    let label = format!("Allows {patterns} {place}");
    let said = (patterns, place);
    let (standing, revoke) = match made.in_force {
        Some(true) => {
            let ids = made.ids.clone();
            let owner = session.to_owned();
            let revoke = Button::new("Revoke")
                .look(Look::Quiet)
                .size(Size::Compact)
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    rules::revoke(state, Some(owner.clone()), ids.clone(), tx)
                })
                .build(t);
            (
                Some("In force"),
                Some(El::from(revoke).key(format!("tile.{pane}.chat.revoke.{call}"))),
            )
        }
        Some(false) => (Some("No longer in force"), None),
        None => (None, None),
    };
    let label = match standing {
        Some(standing) => format!("{label} · {standing}"),
        None => label,
    };
    approval_kept(said, standing, revoke, t)
        .key(format!("tile.{pane}.chat.kept.{call}"))
        .role("group")
        .label(label)
}

/// Whether a call's answer made rules: This session or Always.
pub(super) fn made_rules(value: &Value) -> bool {
    matches!(
        value.pointer("/approval/choice").and_then(Value::as_str),
        Some("session" | "always")
    )
}

/// Reads the profile's rules each time a tile opens on a chat holding an answer that made some,
/// so rules kept or revoked elsewhere show.
pub(super) fn follow(state: &mut State, tx: &mut Tx) {
    let mut opened = false;
    for tile in state.window.desk.chats.tiles.values_mut() {
        if tile.holds_answers_that_made_rules && !tile.read_rules {
            tile.read_rules = true;
            opened = true;
        }
    }
    if opened {
        rules::read(state, tx);
    }
}

/// What a call that never ran because no one allowed it says it did not do.
pub(super) fn held_back(value: &Value) -> Option<String> {
    if !matches!(
        value.pointer("/approval/state").and_then(Value::as_str),
        Some("refused" | "cancelled")
    ) {
        return None;
    }
    Some(match text(value, "kind") {
        "read" => "Did not read".to_owned(),
        "edit" => "Did not edit".to_owned(),
        "execute" => "Did not run".to_owned(),
        "search" => "Did not search".to_owned(),
        "fetch" => "Did not fetch".to_owned(),
        "agent" => "Did not start an agent".to_owned(),
        "plan" => "Did not plan".to_owned(),
        _ => format!("Did not use {}", text(value, "name")),
    })
}

/// The words the person refused a call with.
pub(super) fn refused_with(value: &Value) -> Option<&str> {
    value
        .pointer("/approval/words")
        .and_then(Value::as_str)
        .filter(|words| !words.is_empty())
}
