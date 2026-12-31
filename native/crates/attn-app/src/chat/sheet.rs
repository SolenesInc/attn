use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use attn_protocol::{ChatFileDiff, ChatPointFile, ChatPointFiles};
use attn_ui::Tokens;
use attn_ui::blocks::{
    Actions, Block, DiffSign, Sheet, chat_changed_line, chat_line_counts, chat_sheet_list,
    chat_sheet_top, chat_side_sheet, chat_summary_words,
};
use attn_ui::system::{
    FieldState, IconSize, ListRow, Look, TextInput, Type, icon_button, line_box, words,
};
use rune::{El, ScrollSpec, TextEdit, Tx, col};
use rune_kit::ScrollBar;
use serde_json::Value;

use super::place::{act, counted};
use super::restore::{self, Files, Of};
use super::summary::{self, Summary};
use super::talk::{self, composer_key, talk_of};
use crate::State;
use crate::focus::{FocusReturn, Overlay};
use crate::requests::Failure;

const KEY: &str = "chat.sheet";
/// How many files show without their folders folded and without a search, from D6 on s-t0xqm1.
const FILES_AT_A_GLANCE: usize = 20;

/// The sheet beside a chat for what is too long for the panel over its composer.
pub(super) struct Open {
    pub(super) session: String,
    pane: String,
    what: What,
    revision: u64,
}

enum What {
    Files(Listed),
    /// The summary that goes with the next message, to edit.
    Summary,
    /// The summary that went with a message.
    Sent(TextEdit),
}

struct Listed {
    of: Of,
    files: Read,
    query: TextEdit,
    /// The folders that the person folded, or opened where they start folded.
    turned: HashSet<String>,
    open: Option<(String, Change)>,
}

enum Read {
    Coming(String),
    Held(Arc<ChatPointFiles>),
    Failed(String),
}

enum Change {
    Coming(String),
    Lines(Rc<[String]>),
    /// Why there are no lines to show.
    Without(String),
}

impl Change {
    fn of(read: Result<ChatFileDiff, Failure>) -> Change {
        match read {
            Err(why) => Change::Without(why.into()),
            Ok(change) if change.binary == Some(true) => {
                Change::Without("This file is binary.".to_owned())
            }
            Ok(change) if change.too_long == Some(true) => {
                Change::Without("This change is too long to show here.".to_owned())
            }
            Ok(change) => Change::Lines(
                (change.patch.unwrap_or_default().lines())
                    .map(str::to_owned)
                    .collect(),
            ),
        }
    }
}

impl Listed {
    fn of(of: Of, files: Read) -> Listed {
        Listed {
            of,
            files,
            query: TextEdit::default(),
            turned: HashSet::new(),
            open: None,
        }
    }

    fn held(&self) -> Option<&Arc<ChatPointFiles>> {
        match &self.files {
            Read::Held(files) => Some(files),
            Read::Coming(_) | Read::Failed(_) => None,
        }
    }

    fn many(&self) -> bool {
        self.all().len() > FILES_AT_A_GLANCE
    }

    fn all(&self) -> &[ChatPointFile] {
        self.held().map_or(&[], |files| &files.files)
    }

    fn lines(&self) -> Vec<Line> {
        let query = self.query.text.trim().to_lowercase();
        let mut folders: BTreeMap<&str, Vec<&ChatPointFile>> = BTreeMap::new();
        for file in self.all() {
            if file.path.to_lowercase().contains(&query) {
                folders.entry(folder_of(&file.path)).or_default().push(file);
            }
        }
        let mut lines = Vec::new();
        for (folder, files) in folders {
            let open = !query.is_empty() || self.many() == self.turned.contains(folder);
            lines.push(Line::Folder {
                path: folder.to_owned(),
                files: files.len(),
                added: files.iter().map(|file| file.added).sum(),
                removed: files.iter().map(|file| file.removed).sum(),
                open,
            });
            for file in files.into_iter().filter(|_| open) {
                let change = (self.open.as_ref()).filter(|(path, _)| *path == file.path);
                lines.push(Line::File(file.clone(), change.is_some()));
                match change {
                    Some((_, Change::Lines(changed))) => lines
                        .extend((0..changed.len()).map(|at| Line::Changed(changed.clone(), at))),
                    Some((_, Change::Without(why))) => lines.push(Line::Told(why.clone())),
                    Some((_, Change::Coming(_))) | None => {}
                }
            }
        }
        lines
    }
}

/// A row of the list of files.
enum Line {
    Folder {
        path: String,
        files: usize,
        added: i64,
        removed: i64,
        open: bool,
    },
    File(ChatPointFile, bool),
    Changed(Rc<[String]>, usize),
    Told(String),
}

impl Line {
    fn key(&self, at: usize) -> String {
        match self {
            Line::Folder { path, .. } => format!("{KEY}.folder.{path}"),
            Line::File(file, _) => format!("{KEY}.file.{}", file.path),
            Line::Changed(..) | Line::Told(_) => format!("{KEY}.line.{at}"),
        }
    }

    fn draw(&self, at: usize, t: &Tokens) -> El {
        let key = self.key(at);
        match self {
            Line::Folder {
                path,
                files,
                added,
                removed,
                open,
            } => {
                let label = match path.as_str() {
                    "" => "the folder itself",
                    path => path,
                };
                let turned = path.clone();
                let count = words(files.to_string(), Type::Small, t.text_tertiary).single_line();
                asides(ListRow::new(key, label), Some(count), (*added, *removed), t)
                    .lead(ListRow::lead_slot(ListRow::caret(*open, t)))
                    .title(label.to_owned())
                    .expanded(*open)
                    .on_press(move |state: &mut State| turn_folder(state, &turned))
                    .build(t)
            }
            Line::File(file, open) => {
                let how = match file.how {
                    Some(attn_protocol::ChatPointFileChange::GoesAway) => Some("goes away"),
                    Some(attn_protocol::ChatPointFileChange::ComesBack) => Some("comes back"),
                    None | Some(attn_protocol::ChatPointFileChange::Unrecognized(_)) => None,
                };
                let how = how.map(|how| words(how, Type::Small, t.text_tertiary).single_line());
                let name = file.path.rsplit('/').next().unwrap_or(&file.path);
                let path = file.path.clone();
                asides(ListRow::new(key, name), how, (file.added, file.removed), t)
                    .lead(ListRow::lead_slot(rune::el()))
                    .depth(1)
                    .quiet_title(name.to_owned())
                    .expanded(*open)
                    .on_press(move |state: &mut State, tx: &mut Tx| {
                        turn_file(state, path.clone(), tx)
                    })
                    .build(t)
            }
            Line::Changed(lines, at) => {
                let line = &lines[*at];
                chat_changed_line(super::rows::sign(line), line.clone(), t).key(key)
            }
            Line::Told(why) => chat_changed_line(DiffSign::Hunk, why.clone(), t).key(key),
        }
    }
}

fn asides(row: ListRow, said: Option<El>, (added, removed): (i64, i64), t: &Tokens) -> ListRow {
    let row = match said {
        Some(said) => row.compact().aside(said),
        None => row.compact(),
    };
    match chat_line_counts(added, removed, t) {
        Some(counts) => row.aside(counts),
        None => row,
    }
}

fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

fn open(state: &mut State, (pane, session): (&str, &str), what: What, tx: &mut Tx) {
    let chats = &mut state.window.desk.chats;
    chats.sheet = Some(Open {
        session: session.to_owned(),
        pane: pane.to_owned(),
        what,
        revision: 0,
    });
    chats.revision += 1;
    let first = match &chats.sheet.as_ref().expect("opened above").what {
        What::Files(listed) if listed.many() => format!("{KEY}.find"),
        What::Files(_) | What::Sent(_) => format!("{KEY}.close"),
        What::Summary => format!("{KEY}.words"),
    };
    let back = FocusReturn::Control {
        key: composer_key(pane),
        ring: false,
    };
    (state.window).open_overlay_focus(Overlay::ChatSheet, first, false, back, tx);
    state.tick(tx);
}

pub(super) fn close(state: &mut State, tx: &mut Tx) {
    let chats = &mut state.window.desk.chats;
    if chats.sheet.take().is_some() {
        chats.revision += 1;
        state.window.pop_overlay(Overlay::ChatSheet, tx);
        state.tick(tx);
    }
}

/// Shows how the files would change on the way to the place on the screen.
pub(super) fn show_files(state: &mut State, at: (&str, &str), tx: &mut Tx) {
    let away = talk_of(state, at.1).away.as_ref();
    let listed = away.and_then(|away| {
        let files = away.files.as_ref().and_then(Files::changes)?.clone();
        Some(Listed::of(Of::Place(away.place()), Read::Held(files)))
    });
    if let Some(listed) = listed {
        open(state, at, What::Files(listed), tx);
    }
}

/// Shows how the files changed with the message `entry`.
pub(super) fn show_restored(state: &mut State, at: (&str, &str), entry: i64, tx: &mut Tx) {
    let request = state.next_request_id();
    let of = Of::Restored(entry);
    let listed = Listed::of(of, Read::Coming(request.clone()));
    open(state, at, What::Files(listed), tx);
    let asked = request.clone();
    restore::read_files(
        state,
        at.1,
        (request, of),
        move |state, read, _| {
            change_files(state, |listed| {
                if matches!(&listed.files, Read::Coming(request) if *request == asked) {
                    listed.files = match read {
                        Ok(files) => Read::Held(Arc::new(files)),
                        Err(why) => Read::Failed(why.into()),
                    };
                }
            });
        },
        tx,
    );
}

pub(super) fn show_summary(state: &mut State, at: (&str, &str), tx: &mut Tx) {
    open(state, at, What::Summary, tx);
}

pub(super) fn show_sent_summary(state: &mut State, at: (&str, &str), entry: i64, tx: &mut Tx) {
    let summary = (state.facts.chats.get(at.1)).and_then(|chat| {
        let mut rows = chat.shown();
        let row =
            rows.find(|row| row.value().get("entry").and_then(Value::as_i64) == Some(entry))?;
        Some(row.value().get("note")?.as_str()?.to_owned())
    });
    if let Some(summary) = summary {
        open(state, at, What::Sent(TextEdit::new(summary)), tx);
    }
}

fn change_files(state: &mut State, change: impl FnOnce(&mut Listed)) {
    let chats = &mut state.window.desk.chats;
    let Some(open) = &mut chats.sheet else {
        return;
    };
    if let What::Files(listed) = &mut open.what {
        change(listed);
        open.revision += 1;
        chats.revision += 1;
    }
}

fn turn_folder(state: &mut State, folder: &str) {
    change_files(state, |listed| {
        if !listed.turned.remove(folder) {
            listed.turned.insert(folder.to_owned());
        }
    });
}

fn turn_file(state: &mut State, path: String, tx: &mut Tx) {
    let request = state.next_request_id();
    let Some(open) = &mut state.window.desk.chats.sheet else {
        return;
    };
    let session = open.session.clone();
    let What::Files(listed) = &open.what else {
        return;
    };
    let of = listed.of;
    if listed.open.as_ref().is_some_and(|(open, _)| *open == path) {
        change_files(state, |listed| listed.open = None);
        return;
    }
    change_files(state, |listed| {
        listed.open = Some((path.clone(), Change::Coming(request.clone())));
    });
    let asked = request.clone();
    restore::read_change(
        state,
        &session,
        (request, of, path),
        move |state, read, _| {
            change_files(state, |listed| {
                if let Some((_, change)) = &mut listed.open
                    && matches!(change, Change::Coming(request) if *request == asked)
                {
                    *change = Change::of(read);
                }
            });
        },
        tx,
    );
}

/// Whether what the open sheet shows is gone from its chat.
pub(super) fn is_stale(state: &State) -> bool {
    let chats = &state.window.desk.chats;
    let Some(open) = &chats.sheet else {
        return false;
    };
    let away = || chats.talks.get(&open.session)?.away.as_ref();
    let gone = match &open.what {
        What::Files(Listed {
            of: Of::Place(place),
            ..
        }) => away().is_none_or(|away| away.place() != *place),
        What::Summary => {
            away().is_none_or(|away| !matches!(away.summary, Some(Summary::Written(_))))
        }
        What::Files(_) | What::Sent(_) => false,
    };
    gone || !chats.tiles.contains_key(&open.session)
}

pub(super) fn overlay(state: &State, open: &Open, t: &Tokens, layers: &mut Vec<El>) {
    let sheet = match &open.what {
        What::Files(listed) => files(state, open, listed, t),
        What::Summary => to_edit(state, open, t),
        What::Sent(edit) => Some(
            headed(
                "The agent got this summary",
                "Of the branch that you left",
                t,
            )
            .push(Block::custom(
                format!("{KEY}.sent"),
                chat_summary_words(edit, t).read_only(true),
            )),
        ),
    };
    let Some(sheet) = sheet else {
        return;
    };
    let sheet = sheet
        .build(t)
        .role("dialog")
        .modal_tx(true, |state: &mut State, tx: &mut Tx| close(state, tx))
        .modal_click_outside(true);
    layers.extend(chat_side_sheet(KEY, sheet, t));
}

fn headed(title: impl Into<String>, about: impl Into<String>, t: &Tokens) -> Sheet {
    let close = icon_button(
        format!("{KEY}.close"),
        "Close",
        attn_ui::glyph::TIMES,
        IconSize::Small,
    )
    .on_press(|state: &mut State, tx: &mut Tx| close(state, tx))
    .build(t);
    Sheet::new(KEY, title.into())
        .close(close)
        .top(chat_sheet_top(about.into(), [], t))
}

fn done(first: El, t: &Tokens) -> Block {
    let done = act(format!("{KEY}.done"), "Done", Look::Primary, t, close);
    Actions::new(format!("{KEY}.actions"))
        .then_end()
        .push(first)
        .push(done)
        .build()
}

fn to_edit(state: &State, open: &Open, t: &Tokens) -> Option<Sheet> {
    let session = &open.session;
    let chats = &state.window.desk.chats;
    let away = chats.talks.get(session)?.away.as_ref()?;
    let Some(Summary::Written(edit)) = &away.summary else {
        return None;
    };
    let left = (chats.tiles.get(session).and_then(super::Tile::tree))
        .zip(
            state
                .facts
                .chats
                .get(session)
                .and_then(|chat| super::place::latest(chat)),
        )
        .map_or(0, |(tree, latest)| tree.left_behind(latest, away.place()));
    let edited = session.clone();
    let words = chat_summary_words(edit, t)
        .key(format!("{KEY}.words"))
        .label("Summary")
        .return_inserts_newline(true)
        .on_edit(move |state: &mut State| {
            let away = talk_of(state, &edited).away.as_mut();
            match away.and_then(|away| away.summary.as_mut()) {
                Some(Summary::Written(edit)) => edit,
                _ => unreachable!("the field shows only a written summary"),
            }
        })
        .on_input_change(|state: &mut State, _: &mut Tx| talk::changed(state));
    let at = (open.pane.clone(), session.clone());
    let remove = act(
        format!("{KEY}.remove"),
        "Remove",
        Look::Plain,
        t,
        move |state, tx| {
            summary::remove(state, (&at.0, &at.1), tx);
            close(state, tx);
        },
    );
    Some(
        headed(
            format!("Summary of {}", counted(left, "message")),
            "The agent reads it with your message. You can edit it.",
            t,
        )
        .push(Block::custom(format!("{KEY}.summary"), words))
        .footer(done(remove, t)),
    )
}

fn files(state: &State, open: &Open, listed: &Listed, t: &Tokens) -> Option<Sheet> {
    let files = match &listed.files {
        Read::Held(files) => files,
        Read::Coming(_) => return Some(headed("Reading the files…", "", t)),
        Read::Failed(why) => return Some(headed("The files could not be read", why, t)),
    };
    let named = restore::named(files);
    let talk = state.window.desk.chats.talks.get(&open.session)?;
    let restores = talk.away.as_ref().is_some_and(|away| away.restores);
    let (title, about) = match listed.of {
        Of::Restored(_) => (
            format!("{named} went back"),
            "The branch that you left keeps its files.".to_owned(),
        ),
        Of::Place(_) => {
            let about = match restores {
                true => "The branch you leave keeps its files. You can restore them there.",
                false => "This is what restoring would change.",
            };
            let commits = match files.commits.unwrap_or(0) {
                0 => String::new(),
                1 => " Your 1 commit since then stays in git.".to_owned(),
                commits => format!(" Your {commits} commits since then stay in git."),
            };
            let left_out = match files.left_out {
                0 => String::new(),
                1 => " 1 file or folder has no copy, so it stays.".to_owned(),
                left => format!(" {left} files and folders have no copy, so they stay."),
            };
            (
                format!("{named} {}", restore::told(files, restores)),
                format!("{about}{commits}{left_out}"),
            )
        }
    };
    let counts = chat_line_counts(files.added, files.removed, t);
    let find = listed.many().then(|| {
        let input = TextInput::new(&listed.query)
            .key(format!("{KEY}.find"))
            .label("Find a file")
            .placeholder("Find a file")
            .spellcheck(false)
            .on_edit(|state: &mut State| {
                match state
                    .window
                    .desk
                    .chats
                    .sheet
                    .as_mut()
                    .map(|open| &mut open.what)
                {
                    Some(What::Files(listed)) => &mut listed.query,
                    _ => unreachable!("the field shows only over a list of files"),
                }
            })
            .on_change(|state: &mut State, _: &mut Tx| change_files(state, |_| {}));
        El::from(line_box(input, FieldState::Ready, t)).w_full()
    });
    let top = chat_sheet_top(about, counts.into_iter().chain(find), t);
    let lines = Rc::new(listed.lines());
    let list = match lines.is_empty() {
        true => chat_sheet_top("No file has that name.".to_owned(), [], t),
        false => {
            let (drawn, t) = (lines.clone(), *t);
            let rows = col()
                .w_full()
                .growth(rune::GrowthSpec::default())
                .virtual_rows(
                    lines.len(),
                    ListRow::compact_height(),
                    move |_: &State, i| {
                        Cow::Owned(lines.get(i).map_or(String::new(), |line| line.key(i)))
                    },
                    move |_: &State, i| drawn.get(i).map_or_else(rune::el, |line| line.draw(i, &t)),
                )
                .virtual_rows_version(open.revision);
            chat_sheet_list(
                col()
                    .key(format!("{KEY}.files"))
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(rows),
            )
            .scroll_bar_styled(attn_ui::scroll_bar(&t))
        }
    };
    let sheet = headed(title, "", t).top(top).fill(list);
    Some(match listed.of {
        Of::Restored(_) => sheet,
        Of::Place(_) => {
            let label = match restores {
                true => "Keep current files".to_owned(),
                false => format!("Restore {named}"),
            };
            let session = open.session.clone();
            let turn = act(
                format!("{KEY}.restore"),
                label,
                Look::Plain,
                t,
                move |state, tx| {
                    restore::toggle(state, &session, tx);
                    close(state, tx);
                },
            );
            sheet.footer(done(turn, t))
        }
    })
}
