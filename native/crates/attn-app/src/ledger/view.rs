use attn_protocol::SessionLedgerEntry;
use attn_ui::blocks::inspector::{self, aside, lines, value};
use attn_ui::blocks::{
    Block, Facts, Hints, Inline, Inspector, List, PassageRoom, Sheet, Stack, key_hint,
};
use attn_ui::system::{
    Button, FieldState, IconSize, ListRow, Look, Menu, Part, Reveal, Said, Size, TextInput, Type,
    icon_button, line_box, press_area, words,
};
use attn_ui::{Tokens, glyph, keycap};
use rune::{El, Key, KeyEvent, Tx, el};
use rune_kit::MenuItem;

use super::mark::{Glyph, mark};
use super::query::{self, Scope, is_closed};
use super::{Chosen, LIST, Note, QUERY, Row, Tab, Verb, conversations, found, worktrees};
use crate::State;
use crate::desktop::usage;
use crate::said::Conversation;
use crate::sidebar::model::AgentState;
use attn_ui::system::DotSize;

pub(crate) fn row_menu(state: &State, t: &Tokens) -> Vec<El> {
    match state.window.ledger.tab {
        Tab::Sessions => {
            let Some(chosen) = state.window.ledger.menu.as_ref() else {
                return Vec::new();
            };
            let rows = super::shown(state);
            let Some(r) = rows.iter().find(|r| &r.chosen() == chosen) else {
                return Vec::new();
            };
            let verbs = r
                .verbs
                .iter()
                .map(|v| (verb_label(r, v), v.clone()))
                .collect();
            verb_menu(
                &chosen.key(),
                &r.title,
                verbs,
                super::run,
                |state| state.window.ledger.menu = None,
                t,
            )
        }
        Tab::Worktrees => worktrees::row_menu(state, t),
        Tab::Conversations => conversations::row_menu(state, t),
    }
}

pub(super) fn verb_menu<V: Clone + 'static>(
    row: &str,
    title: &str,
    verbs: Vec<(String, V)>,
    run: fn(&mut State, &str, V, &mut Tx),
    close: fn(&mut State),
    t: &Tokens,
) -> Vec<El> {
    let by_digit: Vec<V> = verbs.iter().map(|(_, verb)| verb.clone()).collect();
    let digit_row = row.to_owned();
    let menu = verbs.into_iter().enumerate().fold(
        Menu::new(format!("ledger.row.{row}"), t)
            .label(format!("More for {title}"))
            .anchor(format!("ledger.row.{row}.more"))
            .open(true)
            .on_close(close),
        |menu, (at, (label, verb))| {
            let row = row.to_owned();
            menu.item(
                MenuItem::new(label)
                    .key(format!("ledger.row.{row}.menu.{at}"))
                    .shortcut((at + 1).to_string())
                    .on_select_tx(move |state: &mut State, tx: &mut Tx| {
                        run(state, &row, verb.clone(), tx)
                    }),
            )
        },
    );
    let mut layer = Vec::new();
    menu.build(&mut layer);
    let surface = layer.pop().map(|surface| {
        surface.on_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            let Some(verb) = digit_index(ev).and_then(|at| by_digit.get(at)) else {
                return false;
            };
            run(state, &digit_row, verb.clone(), tx);
            true
        })
    });
    layer.extend(surface);
    layer
}

fn digit_index(ev: &KeyEvent) -> Option<usize> {
    let m = ev.mods;
    if m.cmd || m.ctrl || m.alt {
        return None;
    }
    let Key::Text(typed) = &ev.key else {
        return None;
    };
    match typed.as_bytes() {
        [digit @ b'1'..=b'9'] => Some(usize::from(digit - b'1')),
        _ => None,
    }
}

pub(crate) fn view(state: &State, t: &Tokens) -> El {
    let (toolbar, body, counts) = match state.window.ledger.tab {
        Tab::Sessions => {
            let rows = super::shown(state);
            let selected = super::selected(state, &rows);
            let beside = match selected {
                Some(r) if r.said.is_some() => {
                    let facts = facts_line(state, r.entry);
                    found::reader(state, r, (facts, why_closed(state, r.entry)), t)
                }
                _ => self::inspector(state, selected, t),
            };
            (
                toolbar(state, t),
                inspector::beside(list(state, &rows, selected, t), beside),
                session_counts(state, &super::rows(state), t),
            )
        }
        Tab::Worktrees => (
            worktrees::toolbar(state, t),
            inspector::beside(worktrees::list(state, t), worktrees::inspector(state, t)),
            worktrees::status(state, t),
        ),
        Tab::Conversations => {
            let rows = conversations::rows(state);
            let selected = conversations::selected(state, &rows);
            (
                conversations::toolbar(state, t),
                inspector::beside(
                    conversations::list(state, &rows, t),
                    conversations::inspector(state, selected, t),
                ),
                conversations::status(state, t),
            )
        }
    };
    let panel = Sheet::new("ledger.sheet", "Sessions, worktrees and conversations")
        .framed()
        .head(tabs(state, t))
        .close(
            keyed("ledger.close", "Close", "esc", Look::Quiet, t)
                .on_press(|state: &mut State, tx: &mut Tx| super::close(state, tx)),
        )
        .top(toolbar)
        .fill(body)
        .footer(Block::custom(
            "ledger.status.block",
            status(state, counts, t),
        ))
        .build(t)
        .key("ledger.panel")
        .role("dialog")
        .label("Sessions, worktrees and conversations")
        .modal_tx(true, |state: &mut State, tx: &mut Tx| {
            super::close(state, tx)
        })
        .on_key(panel_key);
    crate::shell::under_title_bar("ledger", panel, t)
}

fn tabs(state: &State, t: &Tokens) -> El {
    let shown = state.window.ledger.tab;
    Inline::tight()
        .role("navigation")
        .label("Which list")
        .children(Tab::ALL.map(|tab| {
            chosen(
                format!("ledger.tab.{}", tab.label().to_lowercase()),
                tab.label(),
                tab == shown,
                Size::Compact,
                t,
            )
            .on_press(move |state: &mut State, tx: &mut Tx| {
                tx.instant();
                super::show_tab(state, tab, tx)
            })
        }))
}

pub(super) fn chosen(key: String, said: &'static str, on: bool, size: Size, t: &Tokens) -> El {
    El::from(
        Button::new(said)
            .size(size)
            .look(if on { Look::Plain } else { Look::Quiet })
            .build(t)
            .key(key),
    )
    .a11y_value(if on { "pressed" } else { "" })
}

pub(super) fn query_field(
    edit: &rune::TextEdit,
    placeholder: &str,
    on_edit: fn(&mut State) -> &mut rune::TextEdit,
    on_change: fn(&mut State, &mut Tx),
    on_key: fn(&mut State, &KeyEvent, &mut Tx) -> bool,
    t: &Tokens,
) -> El {
    let input = TextInput::new(edit)
        .key(QUERY)
        .label("Filter")
        .placeholder(placeholder)
        .spellcheck(false)
        .on_edit(on_edit)
        .on_change(on_change)
        .on_key(on_key);
    El::from(line_box(input, FieldState::Ready, t))
        .grow(1.0)
        .min_w(0.0)
}

fn toolbar(state: &State, t: &Tokens) -> El {
    let ledger = &state.window.ledger;
    let phrases = found::is_on(state);
    let scopes = Inline::tight()
        .key("ledger.scope")
        .role("group")
        .label("Which sessions")
        .children(Scope::ALL.map(|scope| {
            chosen(
                format!("ledger.scope.{}", scope.label().to_lowercase()),
                scope.label(),
                ledger.filters.scope == scope,
                Size::Compact,
                t,
            )
            .on_press(move |state: &mut State, tx: &mut Tx| super::set_scope(state, scope, tx))
        }));
    let unresolved = {
        let facets = ledger.read_facets();
        let profiles =
            query::profile_choices(&ledger.named_with, facets, ledger.chosen_profile.as_ref());
        query::parse(
            &ledger.query.text,
            facets,
            &profiles,
            &ledger.filters.repository,
            phrases,
        )
        .unresolved
    };
    let chips = query::tokens(&ledger.query.text, phrases)
        .filter(|token| query::is_chip(token, phrases))
        .enumerate()
        .map(|(at, token)| {
            let token = token.to_owned();
            let lost = unresolved.contains(&token);
            let removed = token.clone();
            let chip = El::from(
                Button::new(format!("{token} ×"))
                    .size(Size::Compact)
                    .look(if lost { Look::Danger } else { Look::Quiet })
                    .help(format!("Remove {token}"))
                    .build(t)
                    .key(format!("ledger.chip.{at}"))
                    .label(token.clone()),
            )
            .a11y_value(if lost { "unresolved" } else { "" })
            .on_press(move |state: &mut State, tx: &mut Tx| {
                let text = query::remove_token(&state.window.ledger.query.text, &removed, phrases);
                state.window.ledger.query = rune::TextEdit::new(text);
                super::query_edited(state, tx);
            });
            if token.chars().count() > SHORT_TOKEN {
                chip.shrink()
            } else {
                chip
            }
        });
    let field = query_field(
        &ledger.query,
        if phrases {
            "Sessions or what was said   repo:attn  7d  dir:~/x"
        } else {
            "repo:attn  profile:name  7d  from:2026-09-01  dir:~/x  words"
        },
        |state: &mut State| &mut state.window.ledger.query,
        |state: &mut State, tx: &mut Tx| super::query_edited(state, tx),
        query_key,
        t,
    );
    toolbar_line(vec![scopes, field], chips.collect(), t)
}

pub(super) fn toolbar_line(controls: Vec<El>, chips: Vec<El>, _t: &Tokens) -> El {
    Stack::tight()
        .w_full()
        .child(Inline::loose().w_full().children(controls))
        .children((!chips.is_empty()).then(|| Inline::tight().children(chips)))
}

fn list(state: &State, rows: &[Row<'_>], selected: Option<&Row<'_>>, t: &Tokens) -> El {
    let ledger = &state.window.ledger;
    let chosen = selected.map(Row::chosen);
    let searching = found::is_searching(state);
    let first_said = rows
        .iter()
        .position(|r| r.said.is_some())
        .unwrap_or(rows.len());
    let (names, said) = rows.split_at(first_said);
    let with_rows = |list: List, rows: &[Row<'_>]| {
        rows.iter().fold(list, |list, r| {
            let (row, under) = list_row(state, r, Some(r.chosen()) == chosen, t);
            list.row_with(row, under)
        })
    };
    let mut list = List::new(LIST, "Rows").chooser(
        chosen
            .as_ref()
            .map(|chosen| format!("ledger.row.{}", chosen.key())),
    );
    if searching && !names.is_empty() {
        list = list.row(found::names_head(t));
    }
    with_rows(
        with_rows(list, names)
            .rows(found::more_names(state, t))
            .rows(found::group(state, names.is_empty(), t)),
        said,
    )
    .rows(found::more_conversations(state, t))
    .failed(ledger.failed(state.window.now_ms))
    .empty(
        "ledger.empty",
        ledger.empty_message(state.window.now_ms),
        None,
    )
    .scrolling(t)
}

fn verb_label(r: &Row<'_>, verb: &Verb) -> String {
    match r.said {
        Some(_) => found::go_label(verb),
        None => verb.label(),
    }
}

fn list_row(state: &State, r: &Row<'_>, selected: bool, t: &Tokens) -> (ListRow, Vec<Block>) {
    let ledger = &state.window.ledger;
    let entry = r.entry;
    let note = ledger.note(entry);
    let busy = matches!(note, Some(Note::Busy(_)));
    let chosen = r.chosen();
    let key = format!("ledger.row.{}", chosen.key());
    let menu_open = ledger.menu.as_ref() == Some(&chosen);
    let primary = r.verbs.first().filter(|_| r.said.is_none()).map(|verb| {
        let (row, verb) = (chosen.key(), verb.clone());
        let said = match note {
            Some(Note::Busy(busy)) => busy.clone(),
            _ => verb.label(),
        };
        row_verb(format!("{key}.verb"), said, t).on_press(move |state: &mut State, tx: &mut Tx| {
            super::run(state, &row, verb.clone(), tx)
        })
    });
    let more = (r.verbs.len() > 1 && !busy).then(|| {
        let chosen = chosen.clone();
        icon_button(
            format!("{key}.more"),
            format!("More for {}", r.title),
            "···",
            IconSize::Small,
        )
        .expanded(menu_open)
        .on_press(move |state: &mut State, tx: &mut Tx| open_menu(state, &chosen, tx))
    });
    let row = face(state, &key, r, t)
        .controls(primary, Reveal::Quiet)
        .hover_controls(more)
        .in_view(selected)
        .role("option")
        .unfocusable()
        .value(if selected { "selected" } else { "" })
        .on_press(move |state: &mut State, tx: &mut Tx| {
            super::select(state, chosen.clone(), tx);
            tx.focus_and_reveal(LIST, false);
        });
    let under = match note {
        Some(Note::Refused(said)) => vec![Block::custom(
            format!("{key}.note.block"),
            words(said.clone(), Type::Small, t.warning)
                .key(format!("{key}.note"))
                .role("status")
                .label(said.clone())
                .wrap(),
        )],
        _ => Vec::new(),
    };
    (row, under)
}

/// A found conversation as Sessions lists it, for another list, keyed `key`.
pub(crate) fn said_row(
    state: &State,
    key: &str,
    of: &Conversation,
    room: PassageRoom,
    t: &Tokens,
) -> ListRow {
    said_face(state, key, &found::row_of(state, of), of, room, t)
}

/// A found conversation: its name and age, and under them who said the words and the part of the
/// message they stand in.
fn said_face(
    state: &State,
    key: &str,
    r: &Row<'_>,
    of: &Conversation,
    room: PassageRoom,
    t: &Tokens,
) -> ListRow {
    let slow = found::is_slow(state);
    let age = crate::sidebar::queue::turn_age(Some(&of.at), state.window.now_ms);
    let speaker = of.speaker.short();
    let passage = of.passage.build(
        format!("{key}.excerpt"),
        speaker,
        &crate::said::SHORT,
        room,
        t,
    );
    ListRow::new(key, r.title.clone())
        .lead(mark(glyph(r.entry, r.live, t), DotSize::Regular, t))
        .title(r.title.clone())
        .dimmed(slow)
        .aside(
            words(age, Type::Mono, t.text_tertiary)
                .key(format!("{key}.age"))
                .single_line(),
        )
        .body(match slow {
            true => passage.opacity(found::OLD),
            false => passage,
        })
}

/// The words of a row and its mark, without what a press does.
fn face(state: &State, key: &str, r: &Row<'_>, t: &Tokens) -> ListRow {
    if let Some(of) = r.said {
        return said_face(state, key, r, of, PassageRoom::Narrow, t);
    }
    let entry = r.entry;
    let at_ms = crate::sidebar::queue::epoch_ms(query::instant(entry)).unwrap_or_default();
    let stamp = (query::relative_stamp(at_ms, state.window.now_ms), false);
    let parts = std::iter::once(stamp).chain(meta(state, r)).collect();
    ListRow::new(key, r.title.clone())
        .lead(mark(glyph(entry, r.live, t), DotSize::Regular, t))
        .title(r.title.clone())
        .title_found(found::in_title(state, &r.title))
        .dimmed(is_closed(entry))
        .subtitle_keyed(format!("{key}.meta"), meta_line(parts), t)
}

/// What an open conversation says of its agent: whether it is live, what runs it and where.
fn facts_line(state: &State, entry: &SessionLedgerEntry) -> Said {
    let machine = crate::machine::Machines::of(&state.facts).away(entry.host.as_deref());
    let runs = match machine {
        Some(machine) => format!("{} on {machine}", entry.agent),
        None => entry.agent.clone(),
    };
    let folder = query::short_path(entry.directory.as_unverified_str());
    let branch = entry.branch.clone().filter(|branch| !branch.is_empty());
    let live = if is_closed(entry) { "closed" } else { "live" };
    let facts = [(live.to_owned(), false), (runs, false), (folder, true)];
    let branch = branch.map(|branch| (branch, false));
    joined_by(" · ", facts.into_iter().chain(branch).collect())
}

/// Why a closed agent cannot be resumed.
fn why_closed(state: &State, entry: &SessionLedgerEntry) -> Option<String> {
    let verdict = state.window.ledger.verdict(entry)?;
    (is_closed(entry) && verdict.actions.is_empty())
        .then(|| name_ids(state, &query::compact_paths(&verdict.summary)))
}

pub(super) fn row_verb(key: String, said: impl Into<attn_ui::system::Said>, t: &Tokens) -> El {
    Button::new(said)
        .size(Size::Compact)
        .look(Look::Quiet)
        .build(t)
        .key(key)
        .into()
}

fn meta_line(parts: Vec<(String, bool)>) -> Said {
    joined_by("  ·  ", parts)
}

fn joined_by(gap: &'static str, parts: Vec<(String, bool)>) -> Said {
    Said::parts(parts.into_iter().enumerate().flat_map(|(i, (part, path))| {
        let gap = (i > 0).then(|| Part::Text(gap.to_owned()));
        let part = if path {
            Part::Code(part)
        } else {
            Part::Text(part)
        };
        gap.into_iter().chain(std::iter::once(part))
    }))
}

fn meta(state: &State, r: &Row<'_>) -> Vec<(String, bool)> {
    let entry = r.entry;
    let mut meta = Vec::new();
    if entry.priority.unwrap_or_default() {
        meta.push(("priority".into(), false));
    }
    meta.push((entry.agent.clone(), false));
    if let Some(machine) = crate::machine::Machines::of(&state.facts).away(entry.host.as_deref()) {
        meta.push((machine, false));
    }
    let profile = profile_text(entry);
    if !profile.is_empty() {
        meta.push((profile, false));
    }
    meta.push((query::short_path(entry.directory.as_unverified_str()), true));
    if let Some(branch) = entry.branch.as_deref().filter(|b| !b.is_empty()) {
        meta.push((branch.to_owned(), false));
    }
    if r.live && entry.hidden.unwrap_or_default() {
        meta.push(("hidden".into(), false));
    }
    if is_closed(entry) {
        meta.push((closed_line(state, entry), false));
    }
    meta.extend(why_closed(state, entry).map(|why| (why, false)));
    meta
}

fn closed_line(state: &State, entry: &SessionLedgerEntry) -> String {
    let by = query::closed_by(entry, |id| label_of(state, id));
    match entry.close_reason.as_deref().filter(|r| !r.is_empty()) {
        Some(reason) => format!("closed by {by}: {}", name_ids(state, reason)),
        None => format!("closed by {by}"),
    }
}

fn label_of(state: &State, id: &str) -> Option<String> {
    let named = state.window.ledger.entries().iter();
    named
        .chain(found::entries(state))
        .find(|e| e.id.as_str() == id)
        .map(|e| e.label.clone())
        .filter(|l| !l.is_empty())
}

pub(super) fn name_ids(state: &State, words: &str) -> String {
    query::name_ids(words, |id| label_of(state, id))
}

pub(crate) fn refused(state: &State, entry: &SessionLedgerEntry) -> Option<String> {
    let ledger = &state.window.ledger;
    let Some(Note::Refused(said)) = ledger.note(entry) else {
        return None;
    };
    Some(match ledger.verdict(entry) {
        Some(verdict) => name_ids(state, &query::compact_paths(&verdict.summary)),
        None => said.clone(),
    })
}

fn profile_text(entry: &SessionLedgerEntry) -> String {
    if entry.profile_name.is_empty() {
        String::new()
    } else if entry.profile_deleted.unwrap_or_default() {
        format!("{} (deleted)", entry.profile_name)
    } else {
        entry.profile_name.clone()
    }
}

fn glyph(entry: &SessionLedgerEntry, live: bool, t: &Tokens) -> Glyph {
    if is_closed(entry) || !live {
        return Glyph::Closed;
    }
    let state = AgentState::parse(entry.state.as_str());
    let ink = state.ink(t);
    if state == AgentState::Working {
        Glyph::Working(ink)
    } else {
        Glyph::Live(ink)
    }
}

fn inspector(state: &State, selected: Option<&Row<'_>>, t: &Tokens) -> El {
    let Some(r) = selected else {
        return Inspector::new("ledger.inspector", "Nothing selected")
            .wide(found::is_on(state))
            .push(aside("Pick a row to read it here.", t))
            .build(t);
    };
    let entry = r.entry;
    let ledger = &state.window.ledger;
    let verdict = ledger.verdict(entry);
    let closed = is_closed(entry);
    let mut kicker = vec![if closed {
        "closed".to_owned()
    } else {
        entry.state.as_str().to_owned()
    }];
    if r.live && entry.hidden.unwrap_or_default() {
        kicker.push("hidden".into());
    }
    kicker.push(entry.agent.clone());
    if let Some(machine) = crate::machine::Machines::of(&state.facts).away(entry.host.as_deref()) {
        kicker.push(machine);
    }
    let profile = profile_text(entry);
    let at_ms = crate::sidebar::queue::epoch_ms(query::instant(entry)).unwrap_or_default();
    let mut facts = Facts::new("ledger.inspector.facts").fact(
        "ledger.inspector.profile",
        "Profile",
        if profile.is_empty() {
            "—".to_owned()
        } else {
            profile.clone()
        },
    );
    facts = directory_field(facts, entry, verdict, ledger.copied.as_deref(), t);
    let branch_state = verdict
        .and_then(|v| v.branch_state.as_deref())
        .map(query::branch_state_label);
    if entry.branch.as_deref().is_some_and(|b| !b.is_empty()) || branch_state.is_some() {
        let branch = entry
            .branch
            .as_deref()
            .filter(|b| !b.is_empty())
            .unwrap_or("—");
        facts = facts.item(
            "ledger.inspector.branch",
            "Branch",
            lines(
                std::iter::once(value(branch.to_owned(), t))
                    .chain(branch_state.map(|s| aside(s.to_owned(), t))),
            ),
        );
    }
    let instant = if closed { "Closed" } else { "Last seen" };
    facts = facts.item(
        format!(
            "ledger.inspector.{}",
            instant.to_lowercase().replace(' ', "-")
        ),
        instant,
        lines(
            std::iter::once(value_with(
                &query::full_stamp(at_ms),
                &format!("({})", query::relative_stamp(at_ms, state.window.now_ms)),
                t,
            ))
            .chain(
                closed.then(|| aside(closed_line(state, entry)["closed ".len()..].to_owned(), t)),
            ),
        ),
    );
    let usage = (!closed)
        .then(|| state.facts.sessions.iter().find(|s| s.id == entry.id))
        .flatten()
        .and_then(|s| s.usage.as_ref())
        .or(entry.usage.as_ref());
    if let Some(usage) = usage {
        facts = facts.item(
            "ledger.inspector.usage",
            "Usage",
            lines(usage_field(usage, t)),
        );
    }
    if let Some((seed, title)) = r.verbs.iter().find_map(|v| match v {
        Verb::Seed { title, .. } => Some((v.clone(), title.clone())),
        _ => None,
    }) {
        let id = entry.id.clone();
        facts = facts.control(
            "ledger.inspector.seed",
            "Seed",
            link(
                "ledger.inspector.seed.open",
                &title,
                t,
                move |state: &mut State, tx: &mut Tx| {
                    super::run(state, id.as_str(), seed.clone(), tx)
                },
            ),
        );
    }
    let mut shown = Inspector::new("ledger.inspector", r.title.clone())
        .wide(found::is_on(state))
        .kicker(kicker_line(glyph(entry, r.live, t), &kicker.join(" · "), t))
        .block(facts.build(t));
    if closed {
        shown = shown.push(reopen_verdict(state, r, t));
    }
    if super::keeps_conversation(&state.facts.harnesses, entry) {
        let keep = entry.conversation_pinned_at.is_none();
        let verb = Verb::Keep(keep);
        let id = entry.id.clone();
        let busy = matches!(state.window.ledger.note(entry), Some(Note::Busy(_)));
        let pin = if keep {
            "Keep attn’s copy forever"
        } else {
            "Kept forever"
        };
        let refused = match state.window.ledger.note(entry) {
            Some(Note::Refused(said)) if !closed => Some(
                words(said.clone(), Type::Small, t.warning)
                    .key("ledger.inspector.keep-note")
                    .role("status")
                    .wrap(),
            ),
            _ => None,
        };
        let keep_button = El::from(press_area(
            "ledger.inspector.keep",
            &verb.label(),
            false,
            false,
            words(verb.label(), Type::Control, t.text_secondary),
            t,
            move |state: &mut State, tx: &mut Tx| {
                super::run(state, id.as_str(), Verb::Keep(keep), tx)
            },
        ))
        .a11y_value(if busy { "busy" } else { "" });
        shown = shown.block(
            Facts::new("ledger.inspector.keeping")
                .item(
                    "ledger.inspector.conversation",
                    "Conversation",
                    lines(
                        std::iter::once(aside(pin, t))
                            .chain(refused)
                            .chain(std::iter::once(keep_button)),
                    ),
                )
                .build(t),
        );
    }
    if r.live {
        let id = entry.id.clone();
        shown = shown.push(
            keyed("ledger.inspector.focus", "Focus", "↵", Look::Primary, t).on_press(
                move |state: &mut State, tx: &mut Tx| {
                    super::run(state, id.as_str(), Verb::Focus, tx)
                },
            ),
        );
    }
    shown.build(t)
}

pub(super) fn nothing_selected(hint: &str, t: &Tokens) -> El {
    Inspector::new("ledger.inspector", "Nothing selected")
        .push(aside(hint.to_owned(), t))
        .build(t)
}

pub(super) fn kicker_line(g: Glyph, said: &str, t: &Tokens) -> El {
    Inline::tight()
        .key("ledger.inspector.kicker")
        .child(mark(g, DotSize::Small, t))
        .child(words(said.to_owned(), Type::Small, t.text_tertiary).wrap())
}

pub(super) fn value_with(said: &str, after: &str, t: &Tokens) -> El {
    Inline::loose()
        .child(value(said.to_owned(), t))
        .child(aside(after.to_owned(), t))
}

pub(super) fn link(
    key: &str,
    said: &str,
    t: &Tokens,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    press_area(
        key,
        said,
        false,
        false,
        words(said.to_owned(), Type::Body, t.accent).wrap_anywhere(),
        t,
        press,
    )
    .into()
}

pub(super) fn verb_button(
    key: &str,
    said: impl Into<attn_ui::system::Said>,
    look: Look,
    t: &Tokens,
) -> El {
    El::from(
        Button::new(said)
            .size(Size::Compact)
            .look(look)
            .build(t)
            .key(key.to_owned()),
    )
    .self_start()
}

fn usage_field(u: &attn_protocol::SessionUsage, t: &Tokens) -> Vec<El> {
    let tokens = format!("{} tokens", usage::grouped(u.total_tokens));
    if !usage::measured(u) {
        return std::iter::once(value(&tokens, t))
            .chain(
                u.measurement_incomplete
                    .unwrap_or_default()
                    .then(|| aside("Measurement incomplete; some usage may be missing.", t)),
            )
            .collect();
    }
    let badge = usage::badge_of(u);
    vec![
        Inline::loose()
            .child(words(badge.text, Type::Body, t.text_primary).label(badge.label))
            .children(
                u.cost_usd
                    .is_some()
                    .then(|| aside(format!("· {tokens}"), t)),
            ),
    ]
}

fn directory_field(
    facts: Facts,
    entry: &SessionLedgerEntry,
    verdict: Option<&query::Verdict>,
    copied: Option<&str>,
    t: &Tokens,
) -> Facts {
    let directory = entry.directory.as_unverified_str().to_owned();
    let copied = copied == Some(entry.directory.as_unverified_str());
    facts.control(
        "ledger.inspector.directory",
        "Directory",
        lines(
            std::iter::once(copy_path(
                "ledger.inspector.directory.copy",
                &query::tilde_path(entry.directory.as_unverified_str()),
                copied,
                t,
                move |state: &mut State, tx: &mut Tx| super::copy(state, directory.clone(), tx),
            ))
            .chain(verdict.map(|v| {
                aside(
                    query::directory_state_label(&v.directory_state).to_owned(),
                    t,
                )
            })),
        ),
    )
}

fn reopen_verdict(state: &State, r: &Row<'_>, t: &Tokens) -> El {
    let entry = r.entry;
    let ledger = &state.window.ledger;
    let verdict = ledger.verdict(entry);
    let note = ledger.note(entry);
    let busy = matches!(note, Some(Note::Busy(_)));
    let deleted = entry.profile_deleted.unwrap_or_default();
    let mut parts = vec![words("Reopen", Type::Label, t.text_tertiary)];
    if deleted {
        parts.push(value(
            "Its profile was deleted. This session cannot be reopened.",
            t,
        ));
    } else if let Some(v) = verdict {
        parts.push(value(
            name_ids(
                state,
                &query::compact_paths(
                    v.reason
                        .as_deref()
                        .unwrap_or("It can be reopened where it ran."),
                ),
            ),
            t,
        ));
        parts.extend(
            v.warning
                .as_deref()
                .map(|w| aside(name_ids(state, &query::compact_paths(w)), t)),
        );
        parts.push(aside(v.placement(), t));
    }
    if let Some(Note::Refused(said)) = note {
        parts.push(
            words(said.clone(), Type::Small, t.warning)
                .key("ledger.inspector.note")
                .role("status")
                .label(said.clone())
                .wrap(),
        );
    }
    let actions: Vec<Verb> = r
        .verbs
        .iter()
        .filter(|v| matches!(v, Verb::Reopen(_)))
        .cloned()
        .collect();
    let buttons = actions.iter().enumerate().map(|(at, verb)| {
        let (id, verb) = (entry.id.clone(), verb.clone());
        let hint = if at == 0 {
            "↵".to_owned()
        } else {
            (at + 1).to_string()
        };
        let said = match note {
            Some(Note::Busy(busy)) if at == 0 => busy.clone(),
            _ => verb.label(),
        };
        El::from(
            Button::new(said)
                .size(Size::Compact)
                .look(if at == 0 { Look::Primary } else { Look::Quiet })
                .trailing(keycap::Keys::ledged(&[hint.as_str()]).build(t))
                .build(t)
                .key(format!("ledger.inspector.action.{at}"))
                .label(verb.label()),
        )
        .a11y_value(if busy { "busy" } else { "" })
        .on_press(move |state: &mut State, tx: &mut Tx| {
            super::run(state, id.as_str(), verb.clone(), tx)
        })
    });
    let none = actions
        .is_empty()
        .then(|| aside("Nothing here brings it back.", t));
    parts.push(Inline::tight().children(buttons).children(none));
    Stack::tight()
        .key("ledger.inspector.reopen")
        .w_full()
        .children(parts)
}

fn session_counts(state: &State, rows: &[Row<'_>], t: &Tokens) -> Vec<El> {
    let ledger = &state.window.ledger;
    let shown = rows.len();
    let live = rows.iter().filter(|r| r.live).count();
    let closed = rows.iter().filter(|r| is_closed(r.entry)).count();
    let searching = found::is_searching(state);
    let counted = match shown {
        _ if searching => "by name",
        1 => "session",
        _ => "sessions",
    };
    let mut counts = vec![format!("{shown} {counted}")];
    if live > 0 {
        counts.push(format!("{live} live"));
    }
    if closed > 0 {
        counts.push(format!("{closed} closed"));
    }
    let hidden = ledger.entries().len() - shown;
    if hidden > 0 && !searching {
        counts.push(format!("{hidden} hidden by the query"));
    }
    let older = (ledger.omitted() > 0).then(|| {
        let said = if ledger.loading_more() {
            "loading…".to_owned()
        } else {
            format!("{} older ↓", ledger.omitted())
        };
        status_link("ledger.older", said, t)
            .on_press(|state: &mut State, tx: &mut Tx| super::load_more(state, tx))
    });
    std::iter::once(status_text(counts.join("  ·  "), t.text_tertiary).key("ledger.counts"))
        .chain(older)
        .collect()
}

pub(super) fn status_text(said: String, ink: rune::Color) -> El {
    words(said, Type::Mono, ink).single_line()
}

pub(super) fn status_link(key: &str, said: String, t: &Tokens) -> El {
    Button::new(said)
        .size(Size::Compact)
        .look(Look::Quiet)
        .build(t)
        .key(key.to_owned())
        .into()
}

fn status(state: &State, counts: Vec<El>, t: &Tokens) -> El {
    let ledger = &state.window.ledger;
    let copied = ledger
        .copied
        .as_ref()
        .map(|_| status_text("copied".into(), t.success).key("ledger.copied"));
    let told = ledger.told.as_ref().map(|told| {
        words(told.clone(), Type::Small, t.text_secondary)
            .key("ledger.told")
            .wrap()
            .shrink()
    });
    let legend = ledger.legend.then(|| legend(state, t));
    let searches = ledger.tab == Tab::Sessions && found::is_searching(state);
    let keys = if searches && !ledger.legend {
        let rows = super::shown(state);
        found::footer(super::selected(state, &rows))
    } else {
        Vec::new()
    };
    let keys = keys
        .into_iter()
        .map(|(keys, does)| key_hint(&keys, &does, Hints::Words, t));
    Inline::loose()
        .key("ledger.status")
        .role("status")
        .w_full()
        .children(counts)
        .children(copied)
        .children(told)
        .child(el().grow(1.0))
        .children(keys)
        .children(legend)
        .child(
            keyed("ledger.keys", "keys", "?", Look::Quiet, t)
                .label("Keys")
                .a11y_value(if ledger.legend { "expanded" } else { "" })
                .on_press(|state: &mut State, _: &mut Tx| {
                    state.window.ledger.legend = !state.window.ledger.legend
                }),
        )
}

fn legend(state: &State, t: &Tokens) -> El {
    const KEYS: [(&str, &str); 6] = [
        (".", "more verbs"),
        ("1–9", "nth verb"),
        ("/", "filter"),
        ("[ ]", "switch list"),
        ("y", "copy path"),
        ("esc", "back out"),
    ];
    let searches = state.window.ledger.tab == Tab::Sessions && found::is_on(state);
    let enter = match searches {
        true => "primary verb or next match",
        false => "primary verb",
    };
    let first = [("↑ ↓", "move"), ("↵", enter)];
    let of_matches = searches.then_some(("⇧ ↵", "previous match"));
    Inline::loose()
        .key("ledger.legend")
        .role("dialog")
        .label("Keys")
        .children(
            first
                .into_iter()
                .chain(KEYS)
                .chain(of_matches)
                .map(|(keys, does)| {
                    let caps: Vec<&str> = keys.split(' ').collect();
                    Inline::tight()
                        .label(format!("{keys} {does}"))
                        .child(keycap::Keys::ledged(&caps).build(t).a11y_hidden())
                        .child(words(does, Type::Small, t.text_tertiary).a11y_hidden())
                }),
        )
}

fn open_menu(state: &mut State, chosen: &Chosen, tx: &mut Tx) {
    super::select(state, chosen.clone(), tx);
    state.window.ledger.menu = Some(chosen.clone());
}

/// The keys of a list that is searched, which work from the field too.
fn search_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let m = ev.mods;
    let sessions = state.window.ledger.tab == Tab::Sessions;
    if !sessions || !found::is_on(state) || m.alt {
        return false;
    }
    let go = m.cmd || m.ctrl;
    match ev.key {
        Key::Down if !go && !m.shift => super::step(state, 1, tx),
        Key::Up if !go && !m.shift => super::step(state, -1, tx),
        Key::Enter => {
            let rows = super::shown(state);
            let Some(chosen) = super::selected(state, &rows).map(Row::chosen) else {
                return false;
            };
            drop(rows);
            match chosen {
                Chosen::Said(_) if m.shift => found::previous_match(state, tx),
                Chosen::Said(_) if !go => found::next_match(state, tx),
                chosen => super::run_nth(state, &chosen, 0, tx),
            }
        }
        _ => return false,
    }
    true
}

fn panel_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let m = ev.mods;
    if ev.key == Key::Escape {
        escape(state, tx);
        return true;
    }
    if search_key(state, ev, tx) {
        return true;
    }
    if tx.focused() == Some(QUERY) || m.cmd || m.ctrl || m.alt {
        return false;
    }
    state.window.ledger.copied = None;
    state.window.ledger.told = None;
    if let Key::Text(typed) = &ev.key {
        match typed.as_str() {
            "/" => tx.focus_and_reveal(QUERY, true),
            "?" => state.window.ledger.legend = !state.window.ledger.legend,
            "[" => super::step_tab(state, -1, tx),
            "]" => super::step_tab(state, 1, tx),
            _ => return tab_key(state, ev, tx),
        }
        return true;
    }
    tab_key(state, ev, tx)
}

fn tab_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match state.window.ledger.tab {
        Tab::Conversations => return conversations::panel_key(state, ev, tx),
        Tab::Worktrees => return worktrees::panel_key(state, ev, tx),
        Tab::Sessions => {}
    }
    let chosen = {
        let rows = super::shown(state);
        super::selected(state, &rows).map(|r| {
            (
                r.chosen(),
                r.verbs.len(),
                r.entry.directory.as_unverified_str().to_owned(),
            )
        })
    };
    match &ev.key {
        Key::Down => super::step(state, 1, tx),
        Key::Up => super::step(state, -1, tx),
        Key::Home => super::step(state, isize::MIN / 2, tx),
        Key::End => super::step(state, isize::MAX / 2, tx),
        Key::Enter => match chosen {
            Some((row, ..)) => super::run_nth(state, &row, 0, tx),
            None => return false,
        },
        Key::Right => match chosen {
            Some((row, verbs, _)) if verbs > 1 => open_menu(state, &row, tx),
            _ => return false,
        },
        Key::Text(typed) => match (typed.as_str(), chosen) {
            ("j", _) => super::step(state, 1, tx),
            ("k", _) => super::step(state, -1, tx),
            (".", Some((row, verbs, _))) if verbs > 1 => open_menu(state, &row, tx),
            ("y", Some((_, _, directory))) => super::copy(state, directory, tx),
            (digit, Some((row, ..))) if digit.len() == 1 && ("1"..="9").contains(&digit) => {
                let index = usize::from(digit.as_bytes()[0] - b'1');
                super::run_nth(state, &row, index, tx);
            }
            _ => return false,
        },
        _ => return false,
    }
    true
}

fn escape(state: &mut State, tx: &mut Tx) {
    let backed_out = match state.window.ledger.tab {
        Tab::Conversations => conversations::back_out(state),
        Tab::Worktrees => worktrees::back_out(state),
        Tab::Sessions => found::keep_after_all(state),
    };
    if backed_out {
        return;
    }
    let ledger = &mut state.window.ledger;
    if ledger.legend {
        ledger.legend = false;
        return;
    }
    super::close(state, tx);
}

fn query_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.key != Key::Escape {
        state.window.ledger.told = None;
        return search_key(state, ev, tx);
    }
    if found::keep_after_all(state) {
        return true;
    }
    if state.window.ledger.query.text.is_empty() {
        tx.focus_and_reveal(LIST, false);
    } else {
        state.window.ledger.query = rune::TextEdit::default();
        super::query_edited(state, tx);
        tx.focus_and_reveal(QUERY, false);
    }
    true
}

fn keyed(key: &str, said: &'static str, cap: &'static str, look: Look, t: &Tokens) -> El {
    El::from(
        Button::new(said)
            .size(Size::Compact)
            .look(look)
            .trailing(keycap::Keys::ledged(&[cap]).build(t))
            .build(t)
            .key(key.to_owned()),
    )
    .self_start()
}

/// The longest token that keeps its whole chip: a date bound such as `from:2026-09-01` is 15.
const SHORT_TOKEN: usize = 16;

pub(super) fn copy_path(
    key: &str,
    path: &str,
    copied: bool,
    t: &Tokens,
    copy: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    Inline::tight()
        .w_full()
        .child(
            words(
                format!("{path}{}", if copied { "  copied" } else { "" }),
                Type::Mono,
                t.text_primary,
            )
            .key(format!("{key}.text"))
            .wrap()
            .grow(1.0)
            .min_w(0.0),
        )
        .child(
            icon_button(key, "Copy the path (y)", glyph::COPY, IconSize::Small)
                .on_press(copy)
                .build(t)
                .into(),
        )
}
