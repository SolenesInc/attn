use attn_ui::blocks::{Block, Card, Inline, Notice, Prose, Stack, Status};
use attn_ui::finder::{self, FinderSize, Hint};
use attn_ui::system::{
    Button, DotShape, DotSize, GroupHead, IconSize, ListRow, Part, Said, Size, TextInput, Tone,
    Type, dot, icon, icon_button, keycaps_width, tag, words,
};
use attn_ui::{Tokens, icon};
use rune::{El, KeyPlatform, Span, Tx, col, row};
use rune_kit::{ScrollBar, Spinner};

use super::board::{self, BoardRow, Boards};
use super::note::{Note, NoteRow};
use super::routed::{self, PlaceRow};
use super::{
    Address, Busy, Kind, Launcher, Listing, Memory, Other, Row, Showing, WhereRow, address_of,
    completion, machine_name, machine_of, machine_prefix, memory, offered, outpost, outposts,
    reachable, split_browse,
};
use crate::State;
use crate::picker::{TERMINAL, Which, desktop_label, paths, rail};

fn keycaps(spec: &str) -> Vec<String> {
    rune::Chord::parse(spec)
        .expect("a launcher chord parses")
        .keycaps_on(attn_ui::platform())
}

fn combo(spec: &str) -> String {
    let joint = if attn_ui::platform() == KeyPlatform::Mac {
        ""
    } else {
        "+"
    };
    keycaps(spec).join(joint)
}

fn accel(key: &str) -> String {
    let modifier = if attn_ui::platform() == KeyPlatform::Mac {
        "⌘"
    } else {
        "Ctrl+"
    };
    format!("{modifier}{key}")
}

pub(crate) fn framed(state: &State, launcher: &Launcher, t: &Tokens) -> El {
    finder::framed(t, frame(state, launcher, t), size(launcher))
}

pub(crate) fn size(launcher: &Launcher) -> FinderSize {
    match launcher.choosing {
        Some(_) => FinderSize::Wide,
        None => FinderSize::Panes,
    }
}

fn frame(state: &State, launcher: &Launcher, t: &Tokens) -> El {
    let which = launcher.which;
    let w = which.key();
    let terminal = launcher.agent(state) == TERMINAL;
    let listed = (launcher.showing() == Showing::Locations && launcher.other.is_none())
        .then(|| (launcher.rows(state), launcher.address(state)));
    let listed_ref = listed.as_ref().map(|(rows, addr)| (rows.as_slice(), addr));
    let body = match (&launcher.other, &launcher.place, listed_ref) {
        (Some(Other::Note(note)), _, _) => note_list(state, launcher, note, t),
        (Some(Other::Board(boards)), _, _) => board_list(state, launcher, boards, t),
        (None, Some(place), _) => where_list(state, launcher, place, t),
        (None, None, Some((rows, address))) => {
            locations(state, launcher, terminal, rows, address, t)
        }
        (None, None, None) => places_list(state, launcher, t),
    };
    let footer = match &launcher.other {
        Some(Other::Note(_)) => other_hints(launcher, Some(Hint::keys("", "Tab", " folder")), t),
        Some(Other::Board(_)) => other_hints(launcher, None, t),
        None => hints(state, launcher, terminal, listed_ref, t),
    };
    let only_unread = unread(launcher, listed_ref).is_some()
        && listed_ref.is_some_and(|(rows, _)| rows.is_empty());
    let mut notices = Vec::new();
    if let Some(problem) = &launcher.problem {
        notices.push(Notice::error(format!("{w}.error"), problem.message.clone()).build(t));
        if let Some(reason) = &problem.reason {
            notices.push(Prose::lead(format!("{w}.error.reason"), reason.clone()).build(t));
        }
    }
    if let Some(why) = unread(launcher, listed_ref) {
        notices.push(
            Notice::error(
                format!("{w}.unread"),
                format!(
                    "{}\nYou can still start in any folder. Type its path, or ~/ to browse.",
                    routed::unread(why)
                ),
            )
            .action(
                Button::new("Try again")
                    .size(Size::Compact)
                    .on_press(move |state: &mut State, tx: &mut Tx| {
                        routed::try_again(state, which, tx)
                    })
                    .build(t)
                    .key(format!("{w}.unread.again")),
            )
            .build(t),
        );
    }
    if let Some(busy) = &launcher.busy {
        notices.push(progress(state, launcher, busy, t));
    }
    let main = col()
        .children(
            (launcher.choosing.is_none() && super::tips_shown()).then(|| tips(state, launcher, t)),
        )
        .child(header(state, launcher, terminal, listed_ref, t))
        .children((!only_unread).then_some(body))
        .children((!notices.is_empty()).then(|| finder::notices(notices)));
    let body = match launcher.choosing {
        Some(_) => main.w_full().shrink().min_h(0.0),
        None => finder::panes(t, format!("{w}.panes"), rail(state, launcher, t), main),
    };
    col()
        .w_full()
        .on_key(move |state: &mut State, ev: &rune::KeyEvent, tx: &mut Tx| {
            super::on_key(state, which, ev, tx)
        })
        .child(body)
        .child(footer)
}

fn unread<'a>(launcher: &'a Launcher, listed: Option<(&[Row], &Address)>) -> Option<&'a str> {
    listed.filter(|(_, address)| matches!(address, Address::Search { .. }))?;
    launcher.unread_repositories()
}

fn progress(state: &State, launcher: &Launcher, busy: &Busy, t: &Tokens) -> Block {
    let host = busy.host();
    let verb = match busy {
        Busy::Starting(_) => "Starting",
        Busy::Deleting { .. } => "Deleting",
    };
    let mut message = match host {
        Some(_) => format!(
            "{verb} on {}…",
            machine_name(&offered(state, outposts(state)), host)
        ),
        None => format!("{verb}…"),
    };
    let stalled = launcher.stalled(state);
    if let Some(outpost) = stalled {
        let since = crate::calendar::seconds_of_rfc3339(&outpost.state_since)
            .map_or(0, |s| (s * 1000.0) as i64);
        let waited = (launcher.now_ms - busy.at_ms().max(since)).max(0);
        message.push_str(&format!(
            " no answer for {}s",
            (waited as f64 / 1000.0).round() as i64
        ));
    }
    let key = format!("{}.progress", launcher.which.key());
    if stalled.is_some() {
        Notice::warn(key, message).build(t)
    } else {
        Status::new(key, message, true).build(t)
    }
}

fn moves(state: &State) -> Vec<(Vec<String>, String)> {
    let outposts = outposts(state);
    let (starts, chooses, chords, keeps) = if outposts.is_empty() {
        (
            "starts the repository, and clones it first when it is not here.",
            "chooses a clone or a worktree.",
            vec![combo(routed::default_chord())],
            "after →, makes a clone the default.",
        )
    } else {
        (
            "starts on the pinned machine, a routed machine or group, or the least busy one. Clones if needed.",
            "chooses a machine, a clone or a worktree.",
            vec![combo(routed::pin_chord()), combo(routed::default_chord())],
            "after →, pin a machine or set its default clone.",
        )
    };
    let mut moves = vec![
        (
            vec!["type".to_owned()],
            "a repository's name, owner/name to clone one, or any path. ~/ browses folders."
                .to_owned(),
        ),
        (vec!["Enter".to_owned()], starts.to_owned()),
        (vec!["→".to_owned()], chooses.to_owned()),
        (chords, keeps.to_owned()),
    ];
    if let Some(outpost) = outposts.first() {
        let name = machine_name(&offered(state, outposts), Some(&outpost.id));
        moves.push((
            vec!["name:".to_owned()],
            format!("starts on that machine, such as {name}:attn."),
        ));
    }
    moves
}

fn tips(state: &State, launcher: &Launcher, t: &Tokens) -> El {
    let which = launcher.which;
    let w = which.key();
    let harnesses = (launcher.agents(state))
        .listed(state.facts.harnesses_loaded)
        .len()
        .min(9);
    let mut moves = moves(state);
    moves.push((
        (1..=harnesses)
            .map(|n| combo(&format!("alt+{n}")))
            .chain([combo("alt+t")])
            .collect(),
        format!(
            "choose the harness, or a plain terminal. {} opens a terminal at the selected place.",
            accel("Enter")
        ),
    ));
    if launcher.choice.shown(state).len() > 1 {
        moves.push((
            vec![combo("alt+c")],
            "switches between CLIs and chats.".to_owned(),
        ));
    }
    let caps_w = moves
        .iter()
        .map(|(caps, _)| keycaps_width(caps.iter().map(String::as_str)))
        .fold(0.0, f32::max);
    let listed = Stack::tight()
        .key(format!("{w}.tips.moves"))
        .role("list")
        .label("Launcher moves")
        .children(moves.into_iter().enumerate().map(|(i, (caps, said))| {
            Inline::top()
                .key(format!("{w}.tips.move.{i}"))
                .role("listitem")
                .label(format!("{} {said}", caps.join(" ")))
                .child(
                    row()
                        .w(caps_w)
                        .justify_end()
                        .child(attn_ui::system::keycaps(caps, t))
                        .a11y_hidden(),
                )
                .child(
                    words(said, Type::Small, t.text_secondary)
                        .wrap()
                        .grow(1.0)
                        .min_w(0.0)
                        .a11y_hidden(),
                )
        }));
    let close = icon_button(
        format!("{w}.tips.close"),
        "Hide the launcher tips",
        attn_ui::glyph::TIMES,
        IconSize::Regular,
    )
    .size(Size::Compact)
    .help("Hide the launcher tips")
    .on_press(super::dismiss_tips)
    .build(t);
    let got_it = Button::new("Got it")
        .size(Size::Compact)
        .on_press(super::dismiss_tips)
        .build(t)
        .key(format!("{w}.tips.got-it"));
    let card = Card::new(format!("{w}.tips"))
        .push(
            Inline::top()
                .child(
                    words("One box starts everything", Type::Name, t.text_primary)
                        .key(format!("{w}.tips.title"))
                        .role("heading")
                        .wrap()
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(El::from(close)),
        )
        .push(listed)
        .push(
            Inline::top()
                .items_center()
                .child(
                    words(
                        "? in an empty field shows or hides these tips",
                        Type::Small,
                        t.text_tertiary,
                    )
                    .wrap()
                    .grow(1.0)
                    .min_w(0.0),
                )
                .child(El::from(got_it)),
        )
        .build(t)
        .role("group")
        .label("Launcher tips");
    finder::notices(vec![Block::custom(format!("{w}.tips.slot"), card)])
}

fn header(
    state: &State,
    launcher: &Launcher,
    terminal: bool,
    listed: Option<(&[Row], &Address)>,
    t: &Tokens,
) -> El {
    let which = launcher.which;
    let w = which.key();
    let outposts = outposts(state);
    let title = match (terminal, which) {
        _ if launcher.note().is_some() => "New note".to_owned(),
        _ if launcher.board().is_some() => "Boards".to_owned(),
        _ if let Some(chooser) = &launcher.choosing => format!(
            "{} on {}",
            chooser.purpose.title(),
            machine_name(&offered(state, outposts), None)
        ),
        (true, _) => "New terminal".to_owned(),
        (false, Which::Dialog) => "New agent".to_owned(),
        (false, Which::Inline) => format!(
            "New agent on {}",
            desktop_label(state, launcher.desktop.as_ref())
        ),
    };
    let (edit, placeholder) = match (&launcher.place, &launcher.places) {
        _ if launcher.note().is_some() => (&launcher.query, "Title, or a note's name"),
        _ if launcher.board().is_some() => (&launcher.query, "Find a board, or name a new one"),
        (Some(place), _) => (&place.branch, "name a new worktree, or pick below"),
        (None, Some(places)) if outposts.is_empty() => (&places.filter, "clone or branch"),
        (None, Some(places)) => (&places.filter, "machine, clone or branch"),
        _ if launcher.choosing.is_some() => (&launcher.query, "Folder"),
        _ if outposts.is_empty() => (&launcher.query, "Project or path"),
        _ => (&launcher.query, "Project, path, or machine:path"),
    };
    let ghost = listed.and_then(|(rows, address)| ghost(state, launcher, rows, address));
    let chipped = match (&launcher.place, &launcher.places) {
        _ if launcher.board().is_some() => None,
        _ if let Some(note) = launcher.note() => Some(format!("{}/", note.folder)),
        (Some(place), _) => Some(paths::basename(&place.repo).to_owned()),
        (None, Some(places)) => Some(places.name.clone()),
        (None, None) => None,
    };
    let chip = chipped.map(|name| match launcher.note() {
        Some(_) => finder::chip(t, format!("{w}.note-folder"), name),
        None => finder::chip(t, format!("{w}.repo-chip"), format!("{name} ›")),
    });
    let prefix = match launcher.showing() {
        _ if launcher.other.is_some() => "",
        Showing::Where | Showing::Places => "",
        Showing::Locations => machine_prefix(&launcher.query.text, &offered(state, outposts)),
    };
    let accent = (!prefix.is_empty()).then(|| vec![Span::new(0, prefix.len()).color(t.accent)]);
    let mut input = finder::query_field(
        TextInput::new(edit)
            .key(launcher.field_key())
            .plain()
            .width(None)
            .label(match launcher.other {
                Some(Other::Note(_)) => "Note title",
                Some(Other::Board(_)) => "Board name",
                None => "Path",
            })
            .placeholder(placeholder)
            .active_descendant(match &launcher.other {
                Some(Other::Note(note)) => note_row_key(state, launcher, note),
                Some(Other::Board(boards)) => Some(board_row_key(state, launcher, boards)),
                None => launcher.active_row_key(state, listed.map(|(rows, _)| rows)),
            })
            .on_edit(move |state: &mut State| super::field_mut(state, which))
            .on_change(move |state: &mut State, tx: &mut Tx| super::edited(state, which, tx))
            .on_key(move |state: &mut State, ev: &rune::KeyEvent, tx: &mut Tx| {
                super::on_key(state, which, ev, tx)
            }),
    );
    if let Some(spans) = accent {
        input = input.spans(spans);
    }
    let field = finder::query_box(
        t,
        chip,
        input.build(attn_ui::kit(t)),
        ghost.map(|g| finder::ghost(format!("{w}.ghost"), &launcher.query.text, g, t.text_muted)),
    );
    let listing = listed
        .filter(|(_, address)| matches!(address, Address::Search { .. }))
        .and_then(|_| launcher.still_listing());
    let status = listed.and_then(|(_, address)| status_line(state, launcher, address));
    let said = |line: String, bad: bool, key: String| {
        words(
            line.clone(),
            Type::Mono,
            if bad { t.error } else { t.text_tertiary },
        )
        .key(key)
        .role("status")
        .label(line)
        .wrap()
    };
    let listing = listing.map(|line| {
        Inline::top()
            .child(
                Spinner::new()
                    .size(12.0)
                    .build(attn_ui::kit(t))
                    .key(format!("{w}.listing.spinner")),
            )
            .child(
                said(line, false, format!("{w}.listing"))
                    .grow(1.0)
                    .min_w(0.0),
            )
    });
    let status = status.map(|(line, bad)| said(line, bad, format!("{w}.status")));
    finder::query(
        t,
        finder::title(t, format!("{w}.title"), &title).label(title.clone()),
        field,
        match (listing, status) {
            (Some(listing), Some(status)) => Some(col().child(listing).child(status)),
            (listing, status) => listing.or(status),
        },
    )
}

fn section(key: String, title: &str, t: &Tokens) -> El {
    finder::heading(
        GroupHead::new(key, title.to_owned())
            .section(title.to_owned())
            .heading()
            .build(t),
    )
}

fn section_of(key: String, parts: &[(String, bool)], t: &Tokens) -> El {
    let label = parts
        .iter()
        .map(|(said, _)| said.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let line = parts.iter().fold(Inline::joined(), |line, (said, gives)| {
        let part = words(said.clone(), Type::Label, t.text_tertiary).single_line();
        line.child(if *gives {
            part.truncate().shrink().min_w(0.0)
        } else {
            part.truncate()
        })
    });
    finder::heading(GroupHead::new(key, label).name_el(line).heading().build(t))
}

fn quiet_section(key: String, title: &str, pinned: bool, t: &Tokens) -> El {
    let said = Inline::joined()
        .child(
            words(title.to_owned(), Type::Small, t.text_tertiary)
                .single_line()
                .truncate()
                .shrink(),
        )
        .children(pinned.then(|| pin(format!("{key}.pin"), t)));
    let label = if pinned {
        format!("{title}, pinned")
    } else {
        title.to_owned()
    };
    finder::heading(GroupHead::new(key, label).name_el(said).heading().build(t))
}

fn pin(key: String, t: &Tokens) -> El {
    icon(&icon::PIN, IconSize::Small, t.accent)
        .key(key)
        .label("pinned")
}

fn chevron(opens: bool, t: &Tokens) -> El {
    row()
        .w(CHEVRON_W)
        .justify_end()
        .children(opens.then(|| words("›", Type::Small, t.text_dimmed).single_line()))
        .a11y_hidden()
}

/// The chevron column: one `›` in `Small`.
const CHEVRON_W: f32 = 10.0;

/// How tall the list under the field gets before it scrolls: seven rows of two lines.
const LIST_H: f32 = 340.0;

/// The age column: "12mo", the longest age, in `Mono`.
const AGE_W: f32 = 36.0;

fn glyph(glyph: &'static rune::Icon, highlighted: bool, t: &Tokens) -> El {
    icon(
        glyph,
        IconSize::Regular,
        if highlighted {
            t.accent
        } else {
            t.text_tertiary
        },
    )
}

fn list_row(key: String, name: &str, highlighted: bool) -> ListRow {
    ListRow::new(key, name.to_owned())
        .role("option")
        .unfocusable()
        .cursor(highlighted)
        .selected(highlighted)
        .cut_middle()
        .title(name.to_owned())
}

pub(crate) fn quiet(word: String, t: &Tokens) -> El {
    words(word.clone(), Type::Small, t.text_tertiary)
        .label(word)
        .single_line()
}

pub(crate) fn age_column(age: String, t: &Tokens) -> El {
    row()
        .w(AGE_W)
        .justify_end()
        .child(words(age, Type::Mono, t.text_tertiary).single_line())
}

fn locations(
    state: &State,
    launcher: &Launcher,
    terminal: bool,
    rows: &[Row],
    address: &Address,
    t: &Tokens,
) -> El {
    let w = launcher.which.key();
    let outposts = outposts(state);
    let selected = launcher.selected(rows);
    let browsed = match address {
        Address::Browse { path, machine, .. } => {
            let host = machine.host.as_deref();
            Some((launcher.listing(state, host, &split_browse(path).0), host))
        }
        _ => None,
    };
    let folder_parts = match browsed {
        Some((Some(Listing::Listed { directory, .. }), host)) => vec![
            ("Folders in".to_owned(), false),
            (
                format!(
                    "{}/",
                    launcher
                        .display(state, directory, host)
                        .trim_end_matches('/')
                ),
                true,
            ),
        ]
        .into_iter()
        .chain(offered(state, outposts).several().then(|| {
            (
                format!("on {}", machine_name(&offered(state, outposts), host)),
                false,
            )
        }))
        .collect(),
        _ => vec![("Folders".to_owned(), false)],
    };
    let grouped = |kind: Kind| match kind {
        Kind::Repository => Kind::Recent,
        kind => kind,
    };
    let mut children = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        if i == 0 || grouped(rows[i - 1].kind) != grouped(r.kind) {
            let key = format!("{w}.section.{i}");
            let named = |parts: &[(String, bool)]| Some(section_of(key.clone(), parts, t));
            children.extend(match r.kind {
                Kind::Recent | Kind::Repository => (launcher.query.text.is_empty())
                    .then(|| quiet_section(key.clone(), "Recent", false, t)),
                Kind::Machine => named(&[("Browse a machine".to_owned(), false)]),
                Kind::Elsewhere => named(&[("Found elsewhere".to_owned(), false)]),
                Kind::Folder => named(&folder_parts),
            });
        }
        children.push(location_row(
            state,
            launcher,
            i,
            r,
            selected == Some(i),
            terminal,
            t,
        ));
    }
    if rows.is_empty() {
        let empty = match browsed {
            None if launcher.choosing.is_some() => {
                Some("No recent project matches. Type ~/ to browse folders.")
            }
            None => (!launcher.repositories().is_empty())
                .then_some("Nothing matches. Type owner/name to clone, or ~/ to browse."),
            Some((listing, host)) => (matches!(listing, Some(Listing::Listed { .. }))
                || !reachable(outposts, host))
            .then_some("No folders match. Enter uses the path as typed."),
        };
        children.extend(empty.map(|message| finder::empty(t, format!("{w}.empty"), message)));
    }
    finder::grouped(launcher.list_key(), "Locations", children, LIST_H)
        .drawn_rect_into(&launcher.drawn.list)
        .scroll_bar_styled(attn_ui::scroll_bar(t))
}

fn note_list(state: &State, launcher: &Launcher, note: &Note, t: &Tokens) -> El {
    let which = launcher.which;
    let w = which.key();
    let rows = note.rows(
        &launcher.query.text,
        crate::attndoc::is_enabled(&state.facts),
    );
    let highlighted = note.highlighted(&rows);
    let mut children = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let on = highlighted == Some(i);
        let (name, detail, mark) = match row {
            NoteRow::New { path, title } => (
                format!("New note “{title}”"),
                format!("creates {path}"),
                &icon::PLUS,
            ),
            NoteRow::Existing { path } => (
                paths::basename(path).to_owned(),
                format!("opens {path}"),
                &icon::NOTEBOOK,
            ),
        };
        if i == 1 || (i == 0 && matches!(row, NoteRow::Existing { .. })) {
            children.push(section(format!("{w}.note.section.{i}"), "Notes", t));
        }
        let picked = row.clone();
        let line = list_row(format!("{w}.note.{i}"), &name, on)
            .lead(glyph(mark, on, t))
            .subtitle(Said::parts([Part::Code(detail.clone())]), t)
            .build(t)
            .description(detail)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                super::note::pick(state, which, picked.clone(), tx)
            });
        children.push(line);
    }
    if rows.is_empty() {
        children.push(finder::empty(
            t,
            format!("{w}.empty"),
            "Type a title. Enter creates the note, or opens the note of that name.",
        ));
    }
    finder::grouped(format!("{w}.notes"), "Notes", children, LIST_H)
        .drawn_rect_into(&launcher.drawn.list)
        .scroll_bar_styled(attn_ui::scroll_bar(t))
}

fn note_row_key(state: &State, launcher: &Launcher, note: &Note) -> Option<String> {
    let rows = note.rows(
        &launcher.query.text,
        crate::attndoc::is_enabled(&state.facts),
    );
    note.highlighted(&rows)
        .map(|i| format!("{}.note.{i}", launcher.which.key()))
}

fn board_list(state: &State, launcher: &Launcher, boards: &Boards, t: &Tokens) -> El {
    let which = launcher.which;
    let w = which.key();
    let rows = board::rows(&state.facts, &launcher.query.text);
    let highlighted = boards.highlighted(&rows);
    let now_ms = state.wall_ms();
    let mut children = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let on = highlighted == i;
        if i == 1 {
            children.push(section(format!("{w}.board.section"), "Recent", t));
        }
        let key = format!("{w}.board.{i}");
        let line = match row {
            BoardRow::New { name } => {
                let said = match name.as_str() {
                    "" => "New board".to_owned(),
                    name => format!("New board “{name}”"),
                };
                list_row(key, &said, on).lead(glyph(&icon::PLUS, on, t))
            }
            BoardRow::Existing(board) => list_row(key, &board.name, on)
                .lead(glyph(&icon::PENCIL, on, t))
                .aside(age_column(age(&board.used, now_ms), t)),
        };
        let picked = row.clone();
        children.push(
            line.build(t)
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    board::pick(state, which, picked.clone(), tx)
                }),
        );
    }
    finder::grouped(format!("{w}.boards"), "Boards", children, LIST_H)
        .drawn_rect_into(&launcher.drawn.list)
        .scroll_bar_styled(attn_ui::scroll_bar(t))
}

fn board_row_key(state: &State, launcher: &Launcher, boards: &Boards) -> String {
    let rows = board::rows(&state.facts, &launcher.query.text);
    format!(
        "{}.board.{}",
        launcher.which.key(),
        boards.highlighted(&rows)
    )
}

fn other_hints(launcher: &Launcher, more: Option<Hint>, t: &Tokens) -> El {
    let mut hints = vec![
        Hint::keys("", "↑↓", " move"),
        Hint::keys("", "Enter", " open"),
    ];
    hints.extend(more);
    if launcher.which == Which::Dialog {
        hints.push(Hint::keys("", "Esc", " close").at_end());
    }
    let w = launcher.which.key();
    finder::footer(t, w, hints)
        .key(format!("{w}.hints"))
        .border_sides([1.0, 0.0, 0.0, 0.0], t.border_subtle)
}

pub(crate) fn machine_tag(
    key: String,
    machines: &crate::machine::Machines,
    host: Option<&str>,
    t: &Tokens,
) -> El {
    let outposts = machines.outposts;
    let reach_word = match host {
        None if machines.on_app_machine(None) => "local".to_owned(),
        None => "reachable".to_owned(),
        Some(h) => {
            outpost(outposts, h).map_or_else(|| "unreachable".to_owned(), |o| o.reach.clone())
        }
    };
    let name = machine_name(machines, host);
    let shown = host.map(|h| outpost(outposts, h).map_or("lost", |o| o.state.as_str()));
    Inline::joined()
        .key(key)
        .label(name.clone())
        .description(reach_word)
        .shrink()
        .child(machine_dot(shown, t))
        .child(quiet(name, t).truncate().shrink().min_w(0.0))
}

fn machine_dot(state: Option<&str>, t: &Tokens) -> El {
    match state {
        Some("connected") => dot(t.success, DotShape::Filled, DotSize::Small),
        Some("stalled") => dot(t.warning, DotShape::Filled, DotSize::Small),
        Some("lost" | "refused") => dot(t.error, DotShape::Filled, DotSize::Small),
        _ => dot(t.text_tertiary, DotShape::Hollow, DotSize::Small),
    }
}

#[allow(clippy::too_many_arguments)]
fn location_row(
    state: &State,
    launcher: &Launcher,
    i: usize,
    r: &Row,
    highlighted: bool,
    terminal: bool,
    t: &Tokens,
) -> El {
    let which = launcher.which;
    let w = which.key();
    let outposts = outposts(state);
    let host = r.host.as_deref();
    let identity = r.identity.as_deref().unwrap_or_default();
    let cold = r.kind == Kind::Repository && routed::cold(launcher, identity);
    let name = match r.kind {
        Kind::Folder => format!("{}/", r.name),
        _ => r.name.clone(),
    };
    let detail = match r.kind {
        Kind::Recent => Some(Said::from(launcher.display(state, &r.path, host))),
        Kind::Machine => Some(Said::parts([
            Part::Text(format!(
                "{}Tab browses ",
                host.and_then(|h| outpost(outposts, h))
                    .map(|o| format!("{} · ", o.state))
                    .unwrap_or_default()
            )),
            Part::Code(completion(launcher, state, r)),
        ])),
        Kind::Elsewhere => Some(Said::parts([
            Part::Text("Enter browses ".to_owned()),
            Part::Code(address_of(
                &machine_of(&offered(state, outposts), host),
                &format!("{}/", r.path),
            )),
        ])),
        Kind::Folder => None,
        Kind::Repository => Some(Said::from(routed::short(identity))),
    };
    let badge_key = format!("{w}.row.{i}.badge");
    let lacks = r.kind == Kind::Repository
        && (cold
            || matches!(launcher.address(state), Address::Search { machine: Some(m), .. }
                if routed::lacks(launcher, identity, m.host.as_deref(), state)));
    let pinned = (r.kind == Kind::Repository && launcher.pinned_to(identity).is_some())
        .then(|| pin(format!("{w}.row.{i}.pin"), t));
    let clone = lacks.then(|| {
        words("clone", Type::Small, t.accent)
            .key(badge_key.clone())
            .label("clone")
            .single_line()
    });
    let badge = r.repo_root.as_ref().and_then(|root| {
        if !terminal && (r.kind == Kind::Recent || highlighted) {
            Some(match memory(state, root, host) {
                Memory::NewWorktree => tag(badge_key.clone(), "new worktree", Tone::Good, t).into(),
                Memory::MainRepo => quiet("main checkout".to_owned(), t).key(badge_key.clone()),
            })
        } else {
            (r.kind == Kind::Folder).then(|| quiet("repo".to_owned(), t).key(badge_key.clone()))
        }
    });
    let reach = host.map(|h| outpost(outposts, h).map(|o| o.reach.clone()));
    let unreachable = r.kind != Kind::Machine
        && reach
            .as_ref()
            .is_some_and(|reach| reach.as_deref().is_none_or(|r| r == "unreachable"));
    let age = r
        .last_seen
        .as_deref()
        .map(|seen| age(seen, state.window.now_ms))
        .filter(|a| !a.is_empty());
    let mark = match r.kind {
        _ if r.repo_root.as_ref() == Some(&r.path) => &icon::REPOSITORY,
        Kind::Recent | Kind::Folder => &icon::FOLDER,
        Kind::Machine => &icon::MACHINE,
        Kind::Elsewhere => &icon::ELSEWHERE,
        Kind::Repository if cold => &icon::DOWNLOAD,
        Kind::Repository => &icon::REPOSITORY,
    };
    let mut line = list_row(format!("{w}.row.{i}"), &name, highlighted)
        .lead(glyph(mark, highlighted, t))
        .dimmed(unreachable);
    if let Some(detail) = &detail {
        line = line.detail(detail.clone());
    }
    for aside in badge.into_iter().chain(clone).chain(pinned) {
        line = line.aside(aside);
    }
    line = line
        .aside(age_column(age.unwrap_or_default(), t))
        .aside(chevron(r.kind == Kind::Repository, t));
    let picked = r.clone();
    let row_el = line
        .build(t)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            super::pick(state, which, i, picked.clone(), tx)
        });
    let row_el = match detail {
        Some(detail) => row_el.description(detail.text()),
        None => row_el,
    };
    if highlighted {
        row_el.drawn_rect_into(&launcher.drawn.row)
    } else {
        row_el
    }
}

fn places_list(state: &State, launcher: &Launcher, t: &Tokens) -> El {
    let which = launcher.which;
    let w = which.key();
    let Some(places) = &launcher.places else {
        return col();
    };
    let rows = launcher.place_rows(state);
    let highlighted = launcher.place_highlighted_at(state);
    let pinned = launcher.pinned_to(&places.identity);
    let recents = &state.window.launching.recents;
    let mut children = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        let spot = r.spot();
        if let Some(spot) = spot
            && (i == 0 || rows[i - 1].spot().map(|s| &s.id) != Some(&spot.id))
        {
            children.push(quiet_section(
                format!("{w}.places.machine.{i}"),
                &spot.name,
                pinned == Some(spot.id.as_str()),
                t,
            ));
        }
        let on = highlighted == Some(i);
        let key = format!("{w}.places.row.{i}");
        let line = match r {
            PlaceRow::Auto => {
                let line = list_row(key.clone(), "Auto", on).lead(glyph(&icon::ROUTE, on, t));
                let line = match pinned.and_then(|id| {
                    launcher
                        .repositories()
                        .iter()
                        .flat_map(|r| &r.places)
                        .find(|p| p.machine == id)
                }) {
                    Some(place) => line.aside(
                        Inline::joined()
                            .key(format!("{key}.pinned"))
                            .label(format!("pinned to {}", place.name))
                            .child(pin(format!("{key}.pin"), t))
                            .child(quiet(place.name.clone(), t)),
                    ),
                    None => line,
                };
                line.aside(chevron(false, t))
            }
            PlaceRow::Clone { spot, path, branch } => {
                let shown = launcher.display(state, path, spot.host.as_deref());
                let detail = match branch.as_str() {
                    "" => shown,
                    branch => format!("{shown} · {branch}"),
                };
                let mut line = list_row(key.clone(), paths::basename(path), on)
                    .lead(glyph(&icon::CLONE, on, t))
                    .detail(detail);
                if launcher.default_clone(&places.identity, &spot.id) == Some(path.as_str()) {
                    line = line.aside(
                        words("★", Type::Small, t.accent)
                            .key(format!("{key}.default"))
                            .label("default clone")
                            .single_line(),
                    );
                }
                let seen = recents
                    .iter()
                    .filter(|l| {
                        super::host_of(l) == spot.host
                            && (l.path == *path || l.repo_root.as_deref() == Some(path.as_str()))
                    })
                    .map(|l| l.last_seen.as_str())
                    .max()
                    .map(|seen| age(seen, state.window.now_ms))
                    .unwrap_or_default();
                line.aside(age_column(seen, t)).aside(chevron(true, t))
            }
            PlaceRow::CloneHere { .. } => list_row(key.clone(), "clone here", on)
                .title_el(words("clone here", Type::Body, t.text_muted).single_line())
                .lead(glyph(&icon::DOWNLOAD, on, t)),
            PlaceRow::Away { why, .. } => list_row(key.clone(), why, on)
                .title_el(words(why.clone(), Type::Body, t.text_dimmed).single_line())
                .lead(icon(
                    &icon::MACHINE,
                    IconSize::Regular,
                    if on { t.accent } else { t.text_dimmed },
                ))
                .dimmed(true),
        };
        let picked = r.clone();
        let row_el = line
            .build(t)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                super::pick_place(state, which, i, picked.clone(), tx)
            });
        children.push(if on {
            row_el.drawn_rect_into(&launcher.drawn.row)
        } else {
            row_el
        });
    }
    if rows.is_empty() {
        children.push(finder::empty(t, format!("{w}.empty"), "Nothing matches."));
    }
    finder::grouped(launcher.list_key(), "Places", children, LIST_H)
        .drawn_rect_into(&launcher.drawn.list)
        .scroll_bar_styled(attn_ui::scroll_bar(t))
}

fn where_list(state: &State, launcher: &Launcher, place: &super::Where, t: &Tokens) -> El {
    let which = launcher.which;
    let w = which.key();
    let host = place.host.as_deref();
    if place.info.is_none() {
        let reading = format!("Reading {}…", paths::basename(&place.repo));
        return col()
            .key(format!("{w}.where"))
            .children(launcher.problem.is_none().then(|| {
                finder::notices(vec![
                    Status::new(format!("{w}.reading"), reading, true).build(t),
                ])
            }));
    }
    let rows = place.rows();
    let name = launcher.worktree_name();
    let typed = !place.branch.text.trim().is_empty();
    let memory = memory(state, &place.repo, host);
    let shown = |path: &str| launcher.display(state, path, host);
    let highlighted = place.highlighted();
    let mut children = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        let after_new = i > 0 && matches!(rows[i - 1], WhereRow::New { .. });
        if i == 0 {
            children.push(new_worktree_section(
                format!("{w}.where.new"),
                &name,
                typed,
                t,
            ));
        } else if after_new && !matches!(r, WhereRow::New { .. }) {
            children.push(section(format!("{w}.where.existing"), "Open existing", t));
        }
        children.push(where_row(
            launcher,
            i,
            r,
            highlighted.as_ref() == Some(r),
            memory,
            &shown(&place.repo),
            &shown,
            state.window.now_ms,
            t,
        ));
    }
    finder::grouped(launcher.list_key(), "Where", children, LIST_H)
        .drawn_rect_into(&launcher.drawn.list)
        .scroll_bar_styled(attn_ui::scroll_bar(t))
}

fn new_worktree_section(key: String, name: &str, typed: bool, t: &Tokens) -> El {
    let label = if typed {
        format!("New worktree · {name}")
    } else {
        format!("New worktree · {name} · type to rename")
    };
    let said = Inline::joined()
        .child(words("New worktree", Type::Label, t.text_tertiary).single_line())
        .child(words("·", Type::Small, t.text_tertiary))
        .child(
            words(name.to_owned(), Type::Mono, t.success)
                .single_line()
                .truncate()
                .shrink()
                .min_w(0.0),
        )
        .children((!typed).then(|| {
            words("· type to rename", Type::Small, t.text_tertiary)
                .single_line()
                .truncate()
        }));
    GroupHead::new(key, label).name_el(said).heading().build(t)
}

#[allow(clippy::too_many_arguments)]
fn where_row(
    launcher: &Launcher,
    i: usize,
    r: &WhereRow,
    highlighted: bool,
    memory: Memory,
    repo: &str,
    shown: &dyn Fn(&str) -> String,
    now_ms: i64,
    t: &Tokens,
) -> El {
    let which = launcher.which;
    let (name, detail) = match r {
        WhereRow::New { current, branch } => (
            format!("from {branch}"),
            if *current {
                "the branch the main checkout is on".to_owned()
            } else {
                "the default branch".to_owned()
            },
        ),
        WhereRow::Main { branch } => ("main checkout".to_owned(), format!("{repo} · on {branch}")),
        WhereRow::Existing { branch, path, .. } => (branch.clone(), shown(path)),
    };
    let trailing = match r {
        WhereRow::Main { .. } if memory == Memory::MainRepo => {
            Some(quiet("last used".to_owned(), t))
        }
        WhereRow::New { current: false, .. } if memory == Memory::NewWorktree => {
            Some(quiet("last used".to_owned(), t))
        }
        WhereRow::Existing { created_at, .. } => created_at
            .as_deref()
            .map(|at| age(at, now_ms))
            .filter(|a| !a.is_empty())
            .map(|a| age_column(a, t)),
        _ => None,
    };
    let mark = match r {
        WhereRow::New { .. } => &icon::PLUS,
        WhereRow::Main { .. } => &icon::MAIN_BRANCH,
        WhereRow::Existing { .. } => &icon::BRANCH,
    };
    let mut line = list_row(format!("{}.where.row.{i}", which.key()), &name, highlighted)
        .lead(glyph(mark, highlighted, t))
        .subtitle(detail.clone(), t);
    if let Some(trailing) = trailing {
        line = line.aside(trailing);
    }
    let picked = r.clone();
    let row = line
        .build(t)
        .description(detail)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            super::pick_destination(state, which, i, picked.clone(), tx)
        });
    if highlighted {
        row.drawn_rect_into(&launcher.drawn.row)
    } else {
        row
    }
}

fn hints(
    state: &State,
    launcher: &Launcher,
    terminal: bool,
    listed: Option<(&[Row], &Address)>,
    t: &Tokens,
) -> El {
    let mut hints: Vec<Hint> = Vec::new();
    if launcher.stalled(state).is_some() {
        hints.push(Hint::keys("", "Esc", " keep waiting in the background").at_end());
    } else if launcher.is_busy() {
    } else if launcher.choosing.is_some() {
        hints.push(Hint::keys("", "↑↓", " move"));
        hints.push(Hint::keys("", "Enter", " choose"));
        hints.push(Hint::keys("", "Tab", " open"));
        hints.push(Hint::keys("", "Esc", " close").at_end());
    } else if launcher.showing() == Showing::Places {
        let highlighted = launcher.place_highlighted(state);
        let on_clone = matches!(highlighted, Some(PlaceRow::Clone { .. }));
        let on_machine = highlighted.is_some_and(|r| r.spot().is_some());
        hints.push(Hint::keys("", "↑↓", " move"));
        hints.push(Hint::keys("", "Enter", " start"));
        if on_clone {
            hints.push(Hint::keys("", "→", " worktrees"));
        }
        if on_machine && !outposts(state).is_empty() {
            hints.push(Hint::keys("", &combo(routed::pin_chord()), " pin machine"));
        }
        if on_clone {
            hints.push(Hint::keys(
                "",
                &combo(routed::default_chord()),
                " default clone",
            ));
        }
        hints.push(Hint::keys("", &accel("Enter"), " terminal"));
        hints.push(Hint::keys("", "Esc", " back").at_end());
    } else {
        let place = launcher.place.as_ref();
        let reads_again = unread(launcher, listed).is_some()
            && listed.is_some_and(|(rows, _)| launcher.selected(rows).is_none());
        if place.is_some() {
            hints.push(Hint::plain("type to name it"));
        }
        hints.push(Hint::keys(
            "",
            "↑↓",
            if place.is_some() { " choose" } else { " move" },
        ));
        hints.push(Hint::keys(
            "",
            "Enter",
            if reads_again {
                " try again"
            } else if place.is_none() && terminal {
                " open terminal"
            } else {
                " start"
            },
        ));
        if let Some((rows, address)) = listed {
            let selected = launcher.selected(rows).and_then(|i| rows.get(i));
            let typed_repo = selected.is_none()
                && match address {
                    Address::Browse { path, machine, .. } => {
                        launcher.known_repo(state, machine.host.as_deref(), path) == Some(true)
                    }
                    _ => false,
                };
            if selected.is_some_and(|r| r.kind == Kind::Repository) {
                hints.push(Hint::keys("", "→", " choose where"));
            } else {
                let worktrees_next =
                    !terminal && (selected.is_some_and(|r| r.repo_root.is_some()) || typed_repo);
                hints.push(Hint::keys(
                    "",
                    "Tab",
                    if worktrees_next {
                        " worktrees"
                    } else {
                        " complete"
                    },
                ));
            }
        }
        if !reads_again && (place.is_some() || !terminal) {
            let which = launcher.which;
            hints.push(Hint::keys("", &accel("Enter"), " terminal here").on_press(
                move |state: &mut State, tx: &mut Tx| super::enter(state, which, true, tx),
            ));
        }
        if place.is_none() && !outposts(state).is_empty() {
            hints.push(Hint::keys("", "name:", " machine"));
        }
        if let Some(place) = place
            && matches!(place.highlighted(), Some(WhereRow::Existing { .. }))
        {
            hints.push(Hint::keys("", &accel("⌫"), " delete"));
        }
        if !super::tips_shown() {
            hints.push(Hint::keys("", "?", " tips"));
        }
        let escape = match (place, launcher.which) {
            (Some(_), _) => Some(" back"),
            (None, Which::Dialog) => Some(" close"),
            (None, Which::Inline) => None,
        };
        hints.extend(escape.map(|does| Hint::keys("", "Esc", does).at_end()));
    }
    let w = launcher.which.key();
    finder::footer(t, w, hints)
        .key(format!("{w}.hints"))
        .border_sides([1.0, 0.0, 0.0, 0.0], t.border_subtle)
}

fn status_line(state: &State, launcher: &Launcher, address: &Address) -> Option<(String, bool)> {
    let outposts = outposts(state);
    if matches!(address, Address::Search { .. }) {
        return match launcher.repositories().is_empty() && launcher.unanswered().is_none() {
            true if launcher.asking_repositories() => Some((
                "asking the machines for their repositories".to_owned(),
                false,
            )),
            _ => launcher.unanswered().map(|note| (note, false)),
        };
    }
    match address {
        Address::Ambiguous { prefix, machines } => Some((
            format!(
                "{} names {} machines · pick one below",
                prefix.trim_end_matches(':'),
                machines.len()
            ),
            true,
        )),
        Address::Browse { path, machine, .. } if machine.host.is_some() => {
            let host = machine.host.as_deref();
            let (dir, _) = split_browse(path);
            let name = &machine.name;
            let listing = launcher.listing(state, host, &dir);
            if !reachable(outposts, host) {
                return Some((
                    match listing {
                        Some(Listing::Listed { at_ms, .. }) => format!(
                            "{name} unreachable · folders as of {}",
                            listed_age(*at_ms, state.window.now_ms.max(launcher.now_ms))
                        ),
                        _ => format!("{name} unreachable · no folders cached for {dir}"),
                    },
                    true,
                ));
            }
            match listing? {
                Listing::Pending { started_ms } => Some((
                    format!(
                        "asking {name} for {dir}/ · {} ms",
                        (launcher.now_ms - started_ms).max(0)
                    ),
                    false,
                )),
                Listing::Missing => Some((format!("{dir} is not on {name}"), true)),
                Listing::Failed(error) => {
                    Some((format!("{name} could not list {dir}: {error}"), true))
                }
                Listing::Refused(why) => Some((why.clone(), true)),
                Listing::Listed { .. } => None,
            }
        }
        Address::Browse { path, .. } => {
            match launcher.listing(state, None, &split_browse(path).0)? {
                Listing::Refused(why) => Some((why.clone(), true)),
                _ => None,
            }
        }
        _ => None,
    }
}

fn listed_age(at_ms: i64, now_ms: i64) -> String {
    let minutes = (now_ms - at_ms).max(0) / 60_000;
    match minutes {
        0 => "just now".into(),
        m if m < 60 => format!("{m}m ago"),
        m if m < 60 * 24 => format!("{}h ago", m / 60),
        m => format!("{}d ago", m / 60 / 24),
    }
}

fn ghost(state: &State, launcher: &Launcher, rows: &[Row], address: &Address) -> Option<String> {
    let selected = launcher.selected(rows).and_then(|i| rows.get(i));
    let row = match address {
        Address::Browse { .. } => match selected {
            Some(row) => Some(row).filter(|r| r.kind == Kind::Folder),
            None => rows.iter().find(|r| r.kind == Kind::Folder),
        },
        _ => selected.filter(|r| r.kind == Kind::Machine),
    }?;
    let full = completion(launcher, state, row);
    let typed = &launcher.query.text;
    paths::starts_with_ignoring_case(&full, typed)
        .then(|| full.get(typed.len()..).map(str::to_owned))
        .flatten()
        .filter(|rest| !rest.is_empty())
}

pub(crate) fn age(time: &str, now_ms: i64) -> String {
    let Some(then) = crate::calendar::seconds_of_rfc3339(time) else {
        return String::new();
    };
    let minutes = ((now_ms as f64 / 1000.0 - then) / 60.0).floor().max(0.0) as i64;
    match minutes {
        0 => "now".into(),
        m if m < 60 => format!("{m}m"),
        m if m < 60 * 24 => format!("{}h", m / 60),
        m => format!("{}d", m / 60 / 24),
    }
}
