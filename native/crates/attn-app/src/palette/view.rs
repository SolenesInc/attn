use std::ops::Range;

use attn_protocol::SessionDelegationRole;
use attn_ui::Tokens;
use attn_ui::blocks::{Inline, PassageRoom, PictureOn, Stack, found_in};
use attn_ui::finder::{self, FinderSize, Hint};
use attn_ui::keycap;
use attn_ui::system::{
    DotShape, DotSize, IconSize, ListRow, TextInput, Tone, Type, dot, glyph, tag, tag_width,
    width_of, words,
};
use rune::{Color, El, Tx, col, row};

use super::{Look, Mode, Row, Status, chain};
use crate::desktop::agent_card::Link;
use crate::desktop::chain::role_slot;
use crate::sidebar::model::AgentRow;
use crate::sidebar::{AgentState, bar_peek, queue};
use crate::{Action, State};

pub(crate) fn view(state: &State, t: &Tokens) -> El {
    let search = &state.window.search;
    let listing = super::listing(state);
    let at = super::highlighted(state, &listing.rows);
    let one = queue::one_picker(&state.facts);
    let (label, placeholder) = match &listing.mode {
        Mode::Agents => (
            "Agents".to_owned(),
            match crate::said::is_on(state) {
                _ if one => search_words(state),
                true => "Agents, tiles, or what was said · type > for commands",
                false => "Jump to an agent or tile · type > for commands",
            }
            .to_owned(),
        ),
        Mode::Commands => (
            "Commands".to_owned(),
            match one {
                true => search_words(state),
                false => "Jump to an agent or tile · type > for commands",
            }
            .to_owned(),
        ),
        Mode::Snooze { name } => (format!("Snooze {name}"), format!("Snooze {name}")),
        Mode::MoveToDesktop { name, .. } => (
            format!("Move {name} to desktop"),
            format!("Move {name} to desktop…"),
        ),
        Mode::Route { name } => (
            format!("Route {name}'s delegations"),
            format!("Route {name}'s delegations…"),
        ),
        Mode::Ask(question) => (question.title.clone(), question.words.clone()),
    };
    let field = finder::field(
        TextInput::new(&search.query)
            .key(super::field_key())
            .plain()
            .width(None)
            .label(label.clone())
            .placeholder(placeholder)
            .active_descendant(at.map(|i| row_key(&listing.rows[i])))
            .on_edit(|state: &mut State| &mut state.window.search.query)
            .on_change(super::edited)
            .on_key(super::on_key),
    )
    .build(attn_ui::kit(t));
    let header = header(state, &listing.mode, field, listing.count.clone(), t);
    let empty = listing.rows.is_empty().then(|| {
        let message = match &listing.mode {
            Mode::Commands if listing.loading => "Loading command history…",
            Mode::Commands => "No matching commands",
            Mode::Ask(_) if search.query.text.trim().is_empty() => "Nothing here yet",
            _ => "No match",
        };
        finder::empty(t, "palette.empty", message)
    });
    let is_said = |r: &Row| matches!(r.look, Look::Conversation(_) | Look::AllConversations);
    let opens_sessions = at.is_some_and(|at| is_said(&listing.rows[at]));
    let named = listing.rows.iter().position(is_said);
    let mut options: Vec<El> = (listing.rows.iter().enumerate())
        .map(|(i, r)| option(state, r, at == Some(i), t))
        .collect();
    let said = named.map(|named| options.split_off(named));
    let said = said.map(|said| super::said::group(state, said, options.is_empty(), t));
    let list = finder::list(LIST, options.into_iter().chain(said).chain(empty).collect())
        .label(label.clone());
    let hints: Vec<Hint> = match &listing.mode {
        Mode::Agents if one => {
            one_picker_hints(state, at.map(|i| &listing.rows[i]), opens_sessions)
        }
        Mode::Agents => {
            let actions = super::row_actions(state, at.map(|i| &listing.rows[i]));
            let mut hints = vec![
                Hint::keys("", "↑↓", " move"),
                Hint::keys(
                    "",
                    "↵",
                    match opens_sessions {
                        true => " open in Sessions",
                        false => " jump",
                    },
                ),
                Hint::keys("type ", ">", " for commands"),
            ];
            if actions.settle {
                hints.push(super::action_hint(state, &Action::SessionSettle, "settle"));
            }
            if actions.snooze {
                hints.push(super::action_hint(state, &Action::SessionSnooze, "snooze"));
            }
            hints.push(Hint::keys("", "esc", " closes").at_end());
            hints
        }
        Mode::Commands => vec![
            Hint::keys("", "↑↓", " move"),
            Hint::keys("", "↵", " run"),
            Hint::keys("delete ", ">", " to search agents"),
            Hint::keys("", "esc", " closes").at_end(),
        ],
        Mode::Snooze { .. } => vec![
            Hint::keys("", "↑↓", " move"),
            Hint::keys("", "↵", " snooze"),
            Hint::keys("", "esc", " back to agents").at_end(),
        ],
        Mode::MoveToDesktop { from_commands, .. } => vec![
            Hint::keys("", "↑↓", " move"),
            Hint::keys("", "↵", " move here"),
            back_to_commands_or_closes(*from_commands),
        ],
        Mode::Route { .. } => vec![
            Hint::keys("", "↑↓", " move"),
            Hint::keys("", "↵", " route"),
            Hint::keys("", "esc", " back to commands").at_end(),
        ],
        Mode::Ask(question) => {
            let leaves = back_to_commands_or_closes(question.from_commands);
            match question.lists_items {
                true => vec![
                    Hint::keys("", "↑↓", " move"),
                    Hint::keys("", "↵", " choose"),
                    leaves,
                ],
                false => vec![Hint::keys("", "↵", " run"), leaves],
            }
        }
    };
    let panel = col()
        .key("palette.dialog")
        .role("dialog")
        .label(label)
        .modal_tx(true, super::close)
        .w_full()
        .shrink()
        .min_h(0.0);
    let footer = Some(finder::footer(t, "palette", hints));
    if !one {
        let panel = panel.max_h(FinderSize::Palette.max_height());
        let panel = finder::panel(t, panel, header, list, footer);
        return finder::layer(t, "palette", panel, FinderSize::Palette);
    }
    let under = bar_peek::waiting_count(state);
    let size = match under {
        Some(_) => FinderSize::Under,
        None => FinderSize::Palette,
    };
    let split = split(state, size, &listing.rows, true);
    let about = at.and_then(|at| chain::of(state, &listing.rows[at], size.width(), t));
    let panel = finder::panel_with(
        t,
        panel.max_h(split.box_height),
        header,
        list.max_h(split.list),
        about.map(|about| about.max_h(split.about)),
        footer,
    );
    match under {
        Some(anchor) => finder::layer_under(t, "palette", panel, anchor),
        None => finder::layer(t, "palette", panel, size),
    }
}

/// What the waiting count's list shows while the pointer is there: the one picker, before the
/// person types. It never takes the keyboard.
pub(crate) fn peek(state: &State, t: &Tokens) -> El {
    let rows = super::all_rows(state);
    let pointed = state.window.bar_peek.pointed();
    let at = pointed.and_then(|key| super::row_at(&rows, key));
    let listed = rows.iter().filter(|row| row.selectable()).count();
    let search = finder::field_at_rest(search_words(state), t);
    let header = header(
        state,
        &Mode::Agents,
        search,
        Some(format!("{listed} of {listed}")),
        t,
    )
    .role("button")
    .label(search_words(state))
    .on_press(|state: &mut State, tx: &mut Tx| bar_peek::Peek::Waiting.press(state, tx));
    let options = (rows.iter()).map(|row| peeked(state, row, t)).collect();
    let size = FinderSize::Under;
    let split = split(state, size, &rows, false);
    let about = at.and_then(|at| chain::of(state, &rows[at], size.width(), t));
    finder::panel_with(
        t,
        col()
            .key("palette.peek")
            .w(size.width())
            .max_h(split.box_height)
            .shrink()
            .min_h(0.0),
        header,
        (finder::list(LIST, options).role("list").label("Agents")).max_h(split.list),
        about.map(|about| about.max_h(split.about)),
        None,
    )
}

fn peeked(state: &State, row: &Row, t: &Tokens) -> El {
    let face = row_face(state, row, row_key(row), Place::Peek, t);
    if !row.selectable() {
        return face;
    }
    let (pointing, picked) = (row.key.clone(), row.key.clone());
    face.role("button")
        .on_pointer_move(move |state: &mut State, _| bar_peek::point_at(state, &pointing))
        .on_press(move |state: &mut State, tx: &mut Tx| {
            bar_peek::dismiss(state);
            super::open_peeked(state, &picked, tx);
        })
}

/// How the one picker shares its height between `rows` and the chain of the highlighted one.
fn split(state: &State, size: FinderSize, rows: &[Row], footer: bool) -> finder::Split {
    let [_, window] = state.pictures.window;
    let above = match size {
        FinderSize::Under => crate::shell::TITLE_BAR_HEIGHT + finder::UNDER_GAP,
        _ => finder::PALETTE_DROP,
    };
    let room = window - above - WINDOW_EDGE;
    finder::split(size, room, chain::longest(state, rows), footer)
}

/// The room a finder leaves under it at the window's edge.
const WINDOW_EDGE: f32 = 16.0;

fn header(state: &State, mode: &Mode, field: El, count: Option<String>, t: &Tokens) -> El {
    finder::input_row(
        super::badge(state, mode)
            .map(|b| keycap::Keys::outlined(&[b]).build(t).key("palette.badge")),
        field,
        count.map(|c| words(c, Type::Mono, t.text_tertiary).key("palette.count")),
    )
    .key("palette.header")
}

fn search_words(state: &State) -> &'static str {
    match crate::said::is_on(state) {
        true => "Search agents, tiles, and what was said",
        false => "Search agents and tiles",
    }
}

fn one_picker_hints(state: &State, at: Option<&Row>, opens_sessions: bool) -> Vec<Hint> {
    let allowed = super::row_actions(state, at);
    let does = match opens_sessions {
        true => " open in Sessions",
        false => " jump",
    };
    let settle =
        (allowed.settle).then(|| super::action_hint(state, &Action::SessionSettle, "settle"));
    let snooze =
        (allowed.snooze).then(|| super::action_hint(state, &Action::SessionSnooze, "snooze"));
    [Hint::keys("", "↑↓", " move"), Hint::keys("", "↵", does)]
        .into_iter()
        .chain(settle)
        .chain(snooze)
        .chain([
            Hint::keys("", "esc", " close"),
            Hint::keys("", ">", " commands").at_end(),
        ])
        .collect()
}

fn back_to_commands_or_closes(from_commands: bool) -> Hint {
    let does = match from_commands {
        true => " back to commands",
        false => " closes",
    };
    Hint::keys("", "esc", does).at_end()
}

pub(super) const LIST: &str = "palette.list";

fn option(state: &State, r: &Row, highlighted: bool, t: &Tokens) -> El {
    let (pointing, pressing) = (r.key.clone(), r.key.clone());
    let face = row_face(state, r, row_key(r), Place::Palette { highlighted }, t);
    if let Look::Divider = r.look {
        return face;
    }
    face.on_pointer_move(move |state: &mut State, p| super::pointed(state, &pointing, (p.x, p.y)))
        .on_press(move |state: &mut State, tx: &mut Tx| super::pick_key(state, &pressing, tx))
}

pub(super) fn row_key(r: &Row) -> String {
    row_key_of(&r.key)
}

pub(super) fn row_key_of(key: &str) -> String {
    format!("palette.row.{key}")
}

#[derive(Clone, Copy)]
pub(crate) enum Place {
    Palette { highlighted: bool },
    Peek,
}

/// The longest age an agent row shows.
const LONGEST_AGE: &str = "12d";
/// What a crew member is, in the state column, and what pressing its row does, in the age
/// column: not set up, then set up; between sessions, then start.
const MEMBER_UNSET: (&str, &str) = ("not set up", "set up");
const MEMBER_RESTING: (&str, &str) = ("between sessions", "start");

fn state_w() -> f32 {
    [
        Status::Unreachable,
        Status::Chief,
        Status::Snoozed,
        Status::Approval,
        Status::Waiting,
        Status::Working,
        Status::Idle,
    ]
    .map(Status::word)
    .into_iter()
    .chain([MEMBER_UNSET.0, MEMBER_RESTING.0])
    .map(tag_width)
    .fold(0.0, f32::max)
}

fn age_w() -> f32 {
    [LONGEST_AGE, MEMBER_UNSET.1, MEMBER_RESTING.1]
        .map(|said| width_of(said, Type::Mono))
        .into_iter()
        .fold(0.0, f32::max)
}
/// The kind column of a tile: "NOTE", the longest kind, in `Tag` with its insets.
const KIND_W: f32 = 56.0;

pub(crate) fn row_face(state: &State, r: &Row, key: String, place: Place, t: &Tokens) -> El {
    if let Look::Divider = r.look {
        return Stack::tight()
            .key(key)
            .w_full()
            .child(rune::el().w_full().h(1.0).fill(t.border_subtle))
            .a11y_hidden();
    }
    let (highlighted, details) = match place {
        Place::Palette { highlighted } => (highlighted, true),
        Place::Peek => (false, false),
    };
    let column = |width: f32, e: Option<El>| row().w(width).justify_end().children(e);
    let age = |s: String, part: &str| {
        column(
            age_w(),
            Some(
                words(s, Type::Mono, t.text_tertiary)
                    .key(format!("{key}.{part}"))
                    .single_line(),
            ),
        )
    };
    let chip = |s: String, part: &str| {
        keycap::Keys::outlined(&[s])
            .build(t)
            .key(format!("{key}.{part}"))
    };
    let found = |name: &str| match details {
        true => super::said::in_name(state, name),
        false => Vec::new(),
    };
    let row = match &r.look {
        Look::Conversation(of) => crate::ledger::said_row(state, &key, of, PassageRoom::Wide, t),
        _ => ListRow::new(key.clone(), r.label.clone()),
    };
    let mut row = row
        .role("option")
        .unfocusable()
        .cursor(highlighted)
        .selected(highlighted);
    match &r.look {
        Look::Command {
            icon,
            description,
            aside,
            shortcut,
        } => {
            row = row.title(r.label.clone());
            if let Some(icon) = icon {
                let lead = Stack::tight().key(format!("{key}.icon")).child(glyph(
                    icon.glyph(),
                    IconSize::Small,
                    t.text_tertiary,
                ));
                row = row.lead(match icon.word() {
                    Some(word) => lead.role("img").label(word),
                    None => lead.a11y_hidden(),
                });
            }
            if let Some(description) = description {
                row = row.tag(
                    words(description.clone(), Type::Small, t.text_tertiary)
                        .single_line()
                        .truncate()
                        .shrink(),
                );
            }
            if let Some(aside) = aside {
                row = row.aside(
                    words(aside.clone(), Type::Small, t.text_tertiary)
                        .key(format!("{key}.aside"))
                        .single_line(),
                );
            }
            if let Some(caps) = shortcut {
                row = row.aside(
                    keycap::Keys::raised(caps)
                        .build(t)
                        .key(format!("{key}.shortcut")),
                );
            }
            let built = row.build(t);
            match description {
                Some(d) => built.description(d.clone()),
                None => built,
            }
        }
        Look::Agent {
            agent,
            role,
            crew,
            status,
            bot,
            slot,
            age: owed,
            tag,
        } if queue::one_picker(&state.facts) => {
            let ground = row.ground(t);
            let lead = match bot {
                Some(bot) => bot.leading(true, PictureOn::Row(ground), t),
                None => what_it_is(state, &key, agent, t),
            };
            let name = match highlighted {
                true => Type::Name,
                false => Type::Body,
            };
            let title = Inline::tight()
                .children((agent.priority).then(|| attn_ui::blocks::priority_flag(&key, t)))
                .child(row_name_in(&agent.name, found(&agent.name), name, t));
            let said = match bot {
                Some(bot) => bot.signs.spoken(),
                None => status.word().to_owned(),
            };
            let calls = bot.as_ref().and_then(|bot| bot.signs.calls());
            let mark = match calls {
                Some(calls) => calls.mark(t),
                None => picker_mark(&key, *status, agent.state, t),
            };
            let approval = (*status == Status::Approval).then(|| {
                words("Approval", Type::Small, t.state_approval)
                    .key(format!("{key}.approval"))
                    .single_line()
                    .a11y_hidden()
            });
            row.title_el(title)
                .lead(lead)
                .aside(
                    keycap::giving_way(tag.clone().map(|keys| chip(keys, "tag")))
                        .key(format!("{key}.keys")),
                )
                .aside(
                    Inline::tight()
                        .children(approval)
                        .child(in_mark_column(mark)),
                )
                .aside(age(owed.clone(), "age"))
                .build(t)
                .a11y_value(said)
        }
        Look::Agent {
            agent,
            role,
            crew,
            status,
            bot,
            slot,
            age: owed,
            tag,
        } => {
            let ground = row.ground(t);
            let title = Inline::tight()
                .children(details.then(|| role_mark(&key, role.as_ref(), t)))
                .children(
                    agent
                        .priority
                        .then(|| attn_ui::blocks::priority_flag(&key, t)),
                )
                .child(row_name(&agent.name, found(&agent.name), t));
            row = row.title_el(title).lead(match bot {
                Some(bot) => bot.leading(details, PictureOn::Row(ground), t),
                None => status_dot(&key, *status, t),
            });
            let (calls, said) = match bot {
                Some(bot) => (
                    bot.signs.calls().map(|calls| calls.mark(t)).or_else(|| {
                        (bot.signs.has_state_mark() && *status != Status::Idle)
                            .then(|| state_tag(&key, status.word(), status_tone(*status), t))
                    }),
                    bot.signs.spoken(),
                ),
                None => (
                    Some(state_tag(&key, status.word(), status_tone(*status), t)),
                    status.word().to_owned(),
                ),
            };
            if *crew && details {
                row = row
                    .tag(words("· crew", Type::Body, t.text_tertiary).key(format!("{key}.crew")));
            }
            row.aside(
                keycap::giving_way(
                    std::iter::once(chip(slot.clone(), "slot"))
                        .chain(tag.clone().map(|keys| chip(keys, "tag"))),
                )
                .key(format!("{key}.keys")),
            )
            .aside(column(state_w(), calls))
            .aside(age(owed.clone(), "age"))
            .build(t)
            .a11y_value(said)
        }
        Look::Member {
            chief,
            unconfigured,
            desk,
        } => {
            let (word, hint) = if *unconfigured {
                MEMBER_UNSET
            } else {
                MEMBER_RESTING
            };
            let role = match (chief, details, desk) {
                (true, _, _) => Some("· chief".to_owned()),
                (false, false, _) => None,
                (false, true, None) => Some("· crew".to_owned()),
                (false, true, Some(desk)) => Some(format!("· crew · {desk}")),
            };
            let title = Inline::tight()
                .children(details.then(|| role_mark(&key, None, t)))
                .child(row_name(&r.label, found(&r.label), t));
            row =
                row.title_el(title)
                    .lead(state_mark(&key, word, t.text_tertiary, DotShape::Hollow));
            if let Some(role) = role {
                row = row.tag(words(role, Type::Body, t.text_tertiary).key(format!("{key}.crew")));
            }
            row.aside(column(
                state_w(),
                Some(state_tag(&key, word, Tone::Neutral, t)),
            ))
            .aside(age(hint.into(), "age"))
            .build(t)
            .a11y_value(word)
        }
        Look::Tile {
            icon,
            word,
            detail,
            slot,
        } => {
            row = row.title(r.label.clone()).lead(
                Stack::tight()
                    .key(format!("{key}.icon"))
                    .a11y_hidden()
                    .child(glyph(*icon, IconSize::Small, t.text_tertiary)),
            );
            if let Some(detail) = detail {
                row = row.tag(
                    words(detail.clone(), Type::Small, t.text_tertiary)
                        .key(format!("{key}.detail"))
                        .single_line()
                        .truncate()
                        .shrink(),
                );
            }
            let built = row
                .tag(column(
                    KIND_W,
                    Some(tag(format!("{key}.kind"), *word, Tone::Neutral, t).into()),
                ))
                .aside(chip(slot.clone(), "slot"))
                .build(t);
            match detail {
                Some(detail) => built.description(detail.clone()),
                None => built,
            }
        }
        Look::Ask {
            left,
            age: waited,
            tag,
        } => row
            .title(r.label.clone())
            .lead(glyph("?", IconSize::Small, t.accent))
            .tag(
                words(left.clone(), Type::Small, t.text_tertiary)
                    .key(format!("{key}.left"))
                    .single_line()
                    .truncate()
                    .shrink(),
            )
            .aside(Inline::tight().children(tag.clone().map(|keys| chip(keys, "tag"))))
            .aside(age(waited.clone(), "age"))
            .build(t)
            .description(left.clone()),
        Look::Choice { detail, chosen } => {
            let row = match chosen {
                Some(true) => row.checked(true).lead(
                    glyph(&attn_ui::icon::CHECK, IconSize::Small, t.accent)
                        .key(format!("{key}.chosen"))
                        .a11y_hidden(),
                ),
                Some(false) => row.lead(
                    glyph(&attn_ui::icon::CHECK, IconSize::Small, Color::TRANSPARENT).a11y_hidden(),
                ),
                None => row,
            };
            row.title(r.label.clone())
                .aside(
                    words(detail.clone(), Type::Mono, t.text_tertiary)
                        .key(format!("{key}.detail"))
                        .single_line(),
                )
                .build(t)
        }
        Look::Conversation(_) => row.build(t),
        Look::AllConversations => super::said::all_row(row, &r.label, t).build(t),
        Look::Divider => unreachable!("a divider returned above"),
    }
}

fn state_tag(row_key: &str, word: &'static str, tone: Tone, t: &Tokens) -> El {
    tag(format!("{row_key}.status"), word, tone, t).into()
}

fn status_dot(row_key: &str, status: Status, t: &Tokens) -> El {
    let (ink, shape) = match status {
        Status::Waiting | Status::Approval => (t.warning, DotShape::Filled),
        Status::Working | Status::Chief => (t.success, DotShape::Filled),
        Status::Snoozed => (t.text_tertiary, DotShape::Hollow),
        Status::Unreachable => (t.error, DotShape::Hollow),
        Status::Idle => (t.text_dimmed, DotShape::Filled),
    };
    state_mark(row_key, status.word(), ink, shape)
}

fn state_mark(row_key: &str, said: &str, ink: rune::Color, shape: DotShape) -> El {
    Stack::tight()
        .key(format!("{row_key}.state"))
        .role("img")
        .label(said.to_owned())
        .a11y_value(said.to_owned())
        .child(dot(ink, shape, DotSize::Regular))
}

/// The column of the marks that say how an agent is doing, a moon or a dot.
const MARK_W: f32 = 16.0;

fn in_mark_column(mark: El) -> El {
    row().w(MARK_W).justify_center().child(mark)
}

/// What the agent is, by its icon.
fn what_it_is(state: &State, row_key: &str, agent: &AgentRow, t: &Tokens) -> El {
    let session = state.facts.sessions.iter().find(|s| s.id == agent.id);
    let role = session.and_then(|s| s.delegation_role.as_ref());
    let Some(session) = session else {
        return Stack::tight();
    };
    let (mark, ink) = chain::mark(state, Link::Live(session), t);
    let icon = Stack::tight().key(format!("{row_key}.role"));
    let icon = icon.child(glyph(mark, IconSize::Small, ink));
    match role {
        Some(role) => icon.role("img").label(role.name.clone()),
        None => icon.a11y_hidden(),
    }
}

fn picker_mark(row_key: &str, status: Status, state: AgentState, t: &Tokens) -> El {
    let (ink, shape) = match status {
        Status::Snoozed => {
            return Stack::tight()
                .key(format!("{row_key}.state"))
                .role("img")
                .label(status.word())
                .child(glyph(
                    &attn_ui::icon::MOON,
                    IconSize::Small,
                    t.text_tertiary,
                ));
        }
        Status::Unreachable => (t.error, DotShape::Hollow),
        Status::Approval => (t.state_approval, DotShape::Square),
        Status::Waiting => (t.state_waiting, DotShape::Filled),
        Status::Working | Status::Chief | Status::Idle => (state.ink(t), DotShape::Filled),
    };
    state_mark(row_key, status.word(), ink, shape)
}

fn row_name(name: &str, found: Vec<Range<usize>>, t: &Tokens) -> El {
    row_name_in(name, found, Type::Body, t)
}

fn row_name_in(name: &str, found: Vec<Range<usize>>, kind: Type, t: &Tokens) -> El {
    let name = match found.is_empty() {
        true => words(name.to_owned(), kind, t.text_primary),
        false => found_in(name, found, kind, t.text_primary, t),
    };
    name.single_line().truncate().shrink()
}

fn role_mark(row_key: &str, role: Option<&SessionDelegationRole>, t: &Tokens) -> El {
    let mark = Stack::tight().child(role_slot(role, t));
    match role {
        Some(role) => mark
            .key(format!("{row_key}.role"))
            .role("img")
            .label(role.name.clone()),
        None => mark.a11y_hidden(),
    }
}

fn status_tone(status: Status) -> Tone {
    match status {
        Status::Waiting => Tone::Warn,
        Status::Approval | Status::Unreachable => Tone::Bad,
        Status::Working | Status::Chief => Tone::Good,
        Status::Snoozed | Status::Idle => Tone::Neutral,
    }
}
