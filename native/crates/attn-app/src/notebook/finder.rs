use std::collections::HashMap;

use attn_client::Facts;
use attn_protocol::{
    FsIndexMessage, FsIndexResultMessage, RecentFilesMessage, RecentFilesResultMessage,
};
use attn_ui::finder;
use attn_ui::system::{IconSize, ListRow, Part, Said, TextInput, icon};
use attn_ui::{Tokens, icon as icons};
use rune::{El, Key, KeyEvent, TextEdit, Tx, col};

use super::io;
use super::model::SurfaceId;
use crate::State;
use crate::launcher::other::Kept;
use crate::launcher::{age, age_column, board};

const LABEL: &str = "Find a note";
const FIELD: &str = "notebook.finder.field";
pub(crate) const LIMIT: usize = 50;
const RECENT_LIMIT: i64 = crate::opener::RECENTS;

#[derive(Clone)]
pub(crate) struct Touch {
    edited: bool,
    at: Option<String>,
    /// When the note was last used, in this window too.
    pub(crate) used_ms: Option<i64>,
}

pub(crate) struct Finder {
    pub(crate) surface: SurfaceId,
    pub(crate) query: TextEdit,
    pub(crate) files: Option<Result<Vec<String>, String>>,
    pub(crate) recents: Vec<(String, Touch)>,
    pub(crate) current: Option<String>,
    pub(crate) highlighted: usize,
}

/// A row of the finder.
#[derive(Clone)]
enum Found {
    Note(String, Option<Touch>),
    Board(Kept),
}

impl Found {
    fn row_key(&self) -> String {
        match self {
            Found::Note(path, _) => row_key(path),
            Found::Board(board) => format!("notebook.finder.board.{}", board.id),
        }
    }

    fn score(&self, query: &str) -> f64 {
        let (Found::Note(name, _) | Found::Board(Kept { name, .. })) = self;
        crate::opener::rank::score(name, query)
    }
}

/// The notes and boards that the finder finds, the best match first. A board goes before a note that matches as well.
fn rows(finder: &Finder, boards: Option<&Facts>) -> Vec<Found> {
    let query = finder.query.text.trim();
    let boards = (boards.filter(|_| !query.is_empty()))
        .map(|facts| board::found(facts, query))
        .unwrap_or_default();
    let notes = ranked(finder).into_iter();
    let mut rows: Vec<Found> = (boards.into_iter().map(Found::Board))
        .chain(notes.map(|(path, touch)| Found::Note(path, touch)))
        .collect();
    if !query.is_empty() {
        rows.sort_by(|a, b| b.score(query).total_cmp(&a.score(query)));
    }
    rows
}

fn shows_boards(notebook: &super::Notebook, id: &SurfaceId, facts: &Facts) -> bool {
    (notebook.surface(id)).is_some_and(|surface| super::boards::are_shown(facts, surface))
}

fn resolved_root(state: &State, id: &SurfaceId) -> Option<String> {
    let surface = state.notebook.surface(id)?;
    io::root(state, surface).or_else(|| super::notebook_root(state))
}

fn relative_to(root: &str, path: &str) -> Option<String> {
    let base = root.trim_end_matches('/');
    let rel = path.strip_prefix(base)?.strip_prefix('/')?;
    (!rel.is_empty()).then(|| rel.to_owned())
}

fn merge_recents(
    daemon: Vec<(String, Touch)>,
    visited: &[(String, i64)],
    base_root: Option<&str>,
) -> Vec<(String, Touch)> {
    let mut entries: Vec<(String, Touch, i64, usize)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for (order, (rel, touch)) in daemon.into_iter().enumerate() {
        let daemon_ms = touch
            .at
            .as_deref()
            .and_then(crate::calendar::seconds_of_rfc3339)
            .map_or(i64::MIN, |s| (s * 1000.0) as i64);
        let idx = entries.len();
        index.insert(rel.clone(), idx);
        entries.push((rel, touch, daemon_ms, visited.len() + order));
    }
    if let Some(base) = base_root {
        for (order, (abs, at_ms)) in visited.iter().enumerate() {
            let Some(rel) = relative_to(base, abs) else {
                continue;
            };
            if let Some(&idx) = index.get(&rel) {
                if *at_ms >= entries[idx].2 {
                    entries[idx].2 = *at_ms;
                    entries[idx].3 = order;
                }
            } else {
                let idx = entries.len();
                index.insert(rel.clone(), idx);
                entries.push((
                    rel,
                    Touch {
                        edited: false,
                        at: None,
                        used_ms: None,
                    },
                    *at_ms,
                    order,
                ));
            }
        }
    }
    entries.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.3.cmp(&b.3)));
    entries
        .into_iter()
        .map(|(rel, touch, used_ms, _)| {
            let used_ms = (used_ms != i64::MIN).then_some(used_ms);
            (rel, Touch { used_ms, ..touch })
        })
        .collect()
}

/// The notes under `root` that this window showed, the last one first.
pub(crate) fn visited(state: &State, root: Option<&str>) -> Vec<(String, Touch)> {
    let visited = state.notebook.visited_for(&state.facts.profiles.selected);
    merge_recents(Vec::new(), visited, root)
}

/// Asks for the files used last and gives `then` those under `root`, with what this window showed.
pub(crate) fn ask_recents(
    state: &mut State,
    root: Option<String>,
    then: impl FnOnce(&mut State, Vec<(String, Touch)>, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    state.ask(
        move |request_id| RecentFilesMessage {
            request_id: Some(request_id),
            limit: Some(RECENT_LIMIT),
            ..RecentFilesMessage::new()
        },
        move |state, answer, tx| {
            let files = answer
                .parse::<RecentFilesResultMessage>()
                .map(|result| result.files)
                .unwrap_or_default();
            let mut daemon: Vec<(String, Touch)> = Vec::new();
            for entry in files {
                if entry.host.as_deref().is_some_and(|h| !h.is_empty()) {
                    continue;
                }
                let Some(rel) = (root.as_deref()).and_then(|r| relative_to(r, &entry.path)) else {
                    continue;
                };
                if daemon.iter().any(|(p, _)| p == &rel) {
                    continue;
                }
                daemon.push((
                    rel,
                    Touch {
                        edited: entry.source == "edited",
                        at: (!entry.last_at.is_empty()).then_some(entry.last_at),
                        used_ms: None,
                    },
                ));
            }
            let visited = state.notebook.visited_for(&state.facts.profiles.selected);
            let merged = merge_recents(daemon, visited, root.as_deref());
            then(state, merged, tx);
        },
        tx,
    );
}

pub(crate) fn open(state: &mut State, id: SurfaceId, tx: &mut Tx) {
    let root = state.notebook.surface(&id).and_then(|s| io::root(state, s));
    let base_root = resolved_root(state, &id);
    let current = state
        .notebook
        .surface(&id)
        .and_then(|s| s.path().map(str::to_owned));
    let initial_recents = visited(state, base_root.as_deref());
    let mut query = TextEdit::new("");
    query.focused = true;
    state.notebook.revision += 1;
    state.notebook.finder = Some(Finder {
        surface: id.clone(),
        query,
        files: None,
        recents: initial_recents,
        current,
        highlighted: 0,
    });
    tx.focus_when_shown_and_reveal(FIELD, false);
    let index_id = id.clone();
    state.ask(
        move |request_id| FsIndexMessage {
            root,
            request_id: Some(request_id),
            ..FsIndexMessage::new()
        },
        move |state, answer, _| {
            let files = answer.outcome().map(|reply| {
                let mut files = reply
                    .parse::<FsIndexResultMessage>()
                    .map(|r| r.files)
                    .unwrap_or_default();
                files.sort();
                files
            });
            if let Some(finder) = state
                .notebook
                .finder
                .as_mut()
                .filter(|f| f.surface == index_id)
            {
                finder.files = Some(files);
                state.notebook.revision += 1;
            }
        },
        tx,
    );
    if base_root.is_some() {
        ask_recents(
            state,
            base_root,
            move |state, recents, _| {
                if let Some(finder) = state.notebook.finder.as_mut().filter(|f| f.surface == id) {
                    finder.recents = recents;
                    state.notebook.revision += 1;
                }
            },
            tx,
        );
    }
}

pub(crate) fn take_keyboard(state: &State, tile: &str, tx: &mut Tx) {
    let over = |f: &Finder| matches!(&f.surface, SurfaceId::Tile(t) if t == tile);
    if state.notebook.finder.as_ref().is_some_and(over) {
        tx.focus_when_shown_and_reveal(FIELD, false);
    }
}

pub(crate) fn close(state: &mut State, _: &mut Tx) {
    state.notebook.finder = None;
    state.notebook.revision += 1;
}

fn ranked(finder: &Finder) -> Vec<(String, Option<Touch>)> {
    let indexed = finder
        .files
        .as_ref()
        .map(|files| files.as_deref().unwrap_or_default());
    let files = indexed.unwrap_or_default();
    let query = finder.query.text.trim();
    if query.is_empty() {
        let mut out: Vec<(String, Option<Touch>)> = Vec::new();
        let exists = |path: &str| {
            indexed.is_none_or(|files| files.binary_search_by(|f| f.as_str().cmp(path)).is_ok())
        };
        let mut current_row: Option<(String, Option<Touch>)> = None;
        for (path, touch) in &finder.recents {
            if !exists(path) {
                continue;
            }
            if finder.current.as_deref() == Some(path.as_str()) {
                current_row = Some((path.clone(), Some(touch.clone())));
                continue;
            }
            out.push((path.clone(), Some(touch.clone())));
            if out.len() >= LIMIT {
                return out;
            }
        }
        if let Some(row) = current_row
            && out.len() < LIMIT
        {
            out.push(row);
        }
        for path in files {
            if out.len() >= LIMIT {
                break;
            }
            if !out.iter().any(|(kept, _)| kept == path) {
                out.push((path.clone(), None));
            }
        }
        return out;
    }
    let touch_by_path: HashMap<&str, (usize, &Touch)> = finder
        .recents
        .iter()
        .enumerate()
        .map(|(rank, (path, touch))| (path.as_str(), (rank, touch)))
        .collect();
    let mut scored: Vec<(f64, usize, &String)> = files
        .iter()
        .map(|f| {
            let recency = touch_by_path
                .get(f.as_str())
                .map_or(usize::MAX, |(rank, _)| *rank);
            (crate::opener::rank::score(f, query), recency, f)
        })
        .filter(|(score, _, _)| *score > 0.0)
        .collect();
    scored.sort_by(|(a, ra, left), (b, rb, right)| {
        b.total_cmp(a)
            .then_with(|| ra.cmp(rb))
            .then_with(|| left.cmp(right))
    });
    scored
        .into_iter()
        .take(LIMIT)
        .map(|(_, _, f)| {
            let touch = touch_by_path.get(f.as_str()).map(|(_, t)| (*t).clone());
            (f.clone(), touch)
        })
        .collect()
}

fn pick(state: &mut State, found: Found, tx: &mut Tx) {
    let Some(finder) = state.notebook.finder.take() else {
        return;
    };
    state.notebook.revision += 1;
    match found {
        Found::Note(path, _) => io::open(state, &finder.surface, path, tx),
        Found::Board(board) => {
            super::boards::show(state, &finder.surface, format!("open:{}", board.id), tx);
        }
    }
}

fn on_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(finder) = state.notebook.finder.as_ref() else {
        return false;
    };
    let with_boards = shows_boards(&state.notebook, &finder.surface, &state.facts);
    let rows = rows(finder, with_boards.then_some(&*state.facts));
    let Some(finder) = state.notebook.finder.as_mut() else {
        return false;
    };
    match ev.key {
        Key::Down | Key::Up if !rows.is_empty() => {
            let last = rows.len() - 1;
            let at = finder.highlighted.min(last);
            finder.highlighted = match ev.key {
                Key::Down => (at + 1).min(last),
                _ => at.saturating_sub(1),
            };
            let row = (finder.highlighted > 0).then(|| rows[finder.highlighted].row_key());
            attn_ui::finder::reveal(tx, LIST, row);
        }
        Key::Up => {}
        Key::Enter => {
            if let Some(found) = rows.get(finder.highlighted).cloned() {
                pick(state, found, tx);
            }
        }
        Key::Escape => close(state, tx),
        _ => return false,
    }
    state.notebook.revision += 1;
    true
}

pub(crate) fn view(
    notebook: &super::Notebook,
    id: &SurfaceId,
    facts: &Facts,
    now_ms: i64,
    t: &Tokens,
) -> Option<El> {
    let finder = notebook.finder.as_ref().filter(|f| f.surface == *id)?;
    let with_boards = shows_boards(notebook, id, facts);
    let rows = rows(finder, with_boards.then_some(facts));
    let (label, placeholder) = match with_boards {
        true => ("Find a note or board", "Find a note or board…"),
        false => (LABEL, "Find a note…"),
    };
    let field = finder::field(
        TextInput::new(&finder.query)
            .key(FIELD)
            .plain()
            .width(None)
            .label(label)
            .placeholder(placeholder)
            .active_descendant(rows.get(finder.highlighted).map(Found::row_key))
            .on_edit_opt(|state: &mut State| state.notebook.finder.as_mut().map(|f| &mut f.query))
            .on_change(|state: &mut State, tx: &mut Tx| {
                if let Some(finder) = state.notebook.finder.as_mut() {
                    finder.highlighted = 0;
                }
                attn_ui::finder::reveal(tx, LIST, None);
                state.notebook.revision += 1;
            })
            .on_key(on_key),
    )
    .build(attn_ui::kit(t));
    let empty = match &finder.files {
        None => "Loading notes…",
        Some(Ok(_)) if with_boards => "No notes or boards match.",
        Some(Ok(_)) => "No notes match.",
        Some(Err(refusal)) => refusal,
    };
    let list = finder::list(
        LIST,
        rows.iter()
            .enumerate()
            .map(|(i, found)| option(found, i == finder.highlighted, now_ms, t))
            .chain(
                rows.is_empty()
                    .then(|| finder::empty(t, "notebook.finder.empty", empty.to_owned())),
            )
            .collect(),
    )
    .label(label);
    let panel = col()
        .key("notebook.finder")
        .role("dialog")
        .label(label)
        .max_h(finder::FinderSize::Narrow.max_height())
        .shrink()
        .min_h(0.0);
    let panel = attn_ui::system::hears_press_outside(panel, close);
    let panel = finder::panel(t, panel, finder::input_row(None, field, None), list, None);
    Some(finder::layer(
        t,
        "notebook.finder.layer",
        panel,
        finder::FinderSize::Narrow,
    ))
}

const LIST: &str = "notebook.finder.list";

fn row_key(path: &str) -> String {
    format!("notebook.finder.row.{path}")
}

fn option(found: &Found, highlighted: bool, now_ms: i64, t: &Tokens) -> El {
    let (label, name) = match found {
        Found::Note(path, _) => {
            let name = path.rsplit('/').next().unwrap_or(path).to_owned();
            (format!("{name} {path}"), name)
        }
        Found::Board(board) => (format!("{} board", board.name), board.name.clone()),
    };
    let key = found.row_key();
    let row = ListRow::new(key.clone(), label.clone())
        .role("option")
        .unfocusable()
        .cursor(highlighted)
        .selected(highlighted)
        .title(name);
    let row = match found {
        Found::Note(path, touch) => {
            let row = row.subtitle(Said::parts([Part::Code(path.clone())]), t);
            match touch
                .as_ref()
                .and_then(|touch| Some((touch, touch.at.as_deref()?)))
            {
                Some((touch, at)) => row.aside(touched(&key, touch.edited, at, now_ms, t)),
                None => row,
            }
        }
        Found::Board(_) => row.subtitle("Board", t),
    };
    let picked = found.clone();
    row.build(t)
        .label(label)
        .on_press(move |state: &mut State, tx: &mut Tx| pick(state, picked.clone(), tx))
}

fn touched(key: &str, edited: bool, at: &str, now_ms: i64, t: &Tokens) -> El {
    let (mark, verb) = if edited {
        (&icons::PENCIL, "edited")
    } else {
        (&icons::OPENED, "opened")
    };
    let ago = age(at, now_ms);
    attn_ui::blocks::Inline::joined()
        .key(format!("{key}.touched"))
        .label(format!("{verb} {ago}"))
        .child(icon(mark, IconSize::Small, t.text_tertiary))
        .child(age_column(ago, t))
        .into()
}

pub(crate) fn target(state: &State) -> Option<SurfaceId> {
    let id = active_surface(state)?;
    state
        .notebook
        .surface(&id)
        .is_some_and(|s| !s.pinned)
        .then_some(id)
}

pub(crate) fn active_surface(state: &State) -> Option<SurfaceId> {
    if state.window.layer() == Some(crate::shell::Layer::Notebook) {
        return Some(SurfaceId::Fullscreen);
    }
    let (_, leaf) = state.window.acting(&state.facts)?;
    state
        .notebook
        .tiles
        .contains_key(&leaf)
        .then_some(SurfaceId::Tile(leaf))
}
