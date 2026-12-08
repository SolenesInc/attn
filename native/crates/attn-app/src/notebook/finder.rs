//! The note finder: ⌘P inside the notebook or a folder editor tile lists recently opened or
//! edited notes first, then fuzzy-searches that surface's folder by name.

use std::collections::HashMap;

use attn_protocol::{
    FsIndexMessage, FsIndexResultMessage, RecentFilesMessage, RecentFilesResultMessage,
};
use attn_ui::finder;
use attn_ui::system::{IconSize, ListRow, Part, Said, icon};
use attn_ui::{Tokens, icon as icons};
use rune::{El, Key, KeyEvent, TextEdit, Tx, col};
use rune_kit::TextInput;

use super::io;
use super::model::SurfaceId;
use crate::State;
use crate::launcher::{age, age_column};

const LABEL: &str = "Find a note";
const FIELD: &str = "notebook.finder.field";
const LIMIT: usize = 50;
/// Matches the global recent-files opener cap (`crate::opener::RECENTS = 50`).
const RECENT_LIMIT: i64 = 50;

#[derive(Clone)]
pub(crate) struct Touch {
    edited: bool,
    at: Option<String>,
}

pub(crate) struct Finder {
    pub(crate) surface: SurfaceId,
    pub(crate) query: TextEdit,
    /// The folder's files, root-relative; `None` until the daemon indexed it.
    pub(crate) files: Option<Vec<String>>,
    /// Recently touched files under this root, newest first.
    pub(crate) recents: Vec<(String, Touch)>,
    /// The note currently shown in the surface, placed after other recents on empty query so
    /// ⌘P → Enter jumps straight back to the previous note.
    pub(crate) current: Option<String>,
    pub(crate) highlighted: usize,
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
        .map(|(rel, touch, _, _)| (rel, touch))
        .collect()
}

/// Opens the finder for the surface, indexing its folder and fetching recent file activity.
pub(crate) fn open(state: &mut State, id: SurfaceId, tx: &mut Tx) {
    let root = state.notebook.surface(&id).and_then(|s| io::root(state, s));
    let base_root = resolved_root(state, &id);
    let current = state
        .notebook
        .surface(&id)
        .and_then(|s| s.path().map(str::to_owned));
    let profile = state.facts.profiles.selected.clone();
    let initial_recents = merge_recents(
        Vec::new(),
        state.notebook.visited_for(&profile),
        base_root.as_deref(),
    );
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
    tx.focus_when_shown(FIELD, false);
    let index_id = id.clone();
    state.ask(
        move |request_id| FsIndexMessage {
            root,
            request_id: Some(request_id),
            ..FsIndexMessage::new()
        },
        move |state, answer, _| {
            let mut files = answer
                .parse::<FsIndexResultMessage>()
                .filter(|r| r.success)
                .map(|r| r.files)
                .unwrap_or_default();
            files.sort();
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
    if let Some(base_root) = base_root {
        let recent_id = id;
        state.ask(
            move |request_id| RecentFilesMessage {
                request_id: Some(request_id),
                limit: Some(RECENT_LIMIT),
                ..RecentFilesMessage::new()
            },
            move |state, answer, _| {
                let Some(result) = answer.parse::<RecentFilesResultMessage>() else {
                    return;
                };
                let mut daemon = Vec::new();
                for entry in result.files {
                    if entry.host.as_deref().is_some_and(|h| !h.is_empty()) {
                        continue;
                    }
                    let Some(rel) = relative_to(&base_root, &entry.path) else {
                        continue;
                    };
                    if daemon.iter().any(|(p, _): &(String, Touch)| p == &rel) {
                        continue;
                    }
                    daemon.push((
                        rel,
                        Touch {
                            edited: entry.source == "edited",
                            at: (!entry.last_at.is_empty()).then_some(entry.last_at),
                        },
                    ));
                }
                let merged = merge_recents(
                    daemon,
                    state.notebook.visited_for(&state.facts.profiles.selected),
                    Some(&base_root),
                );
                if let Some(finder) = state
                    .notebook
                    .finder
                    .as_mut()
                    .filter(|f| f.surface == recent_id)
                {
                    finder.recents = merged;
                    state.notebook.revision += 1;
                }
            },
            tx,
        );
    }
}

/// The finder open over editor tile `tile`, if there is one, takes the keyboard the tile was
/// given.
pub(crate) fn take_keyboard(state: &State, tile: &str, tx: &mut Tx) {
    let over = |f: &Finder| matches!(&f.surface, SurfaceId::Tile(t) if t == tile);
    if state.notebook.finder.as_ref().is_some_and(over) {
        tx.focus_when_shown(FIELD, false);
    }
}

pub(crate) fn close(state: &mut State, _: &mut Tx) {
    state.notebook.finder = None;
    state.notebook.revision += 1;
}

fn ranked(finder: &Finder) -> Vec<(String, Option<Touch>)> {
    let files = finder.files.as_deref().unwrap_or_default();
    let query = finder.query.text.trim();
    if query.is_empty() {
        let mut out: Vec<(String, Option<Touch>)> = Vec::new();
        let exists = |path: &str| {
            finder
                .files
                .as_ref()
                .is_none_or(|indexed| indexed.binary_search_by(|f| f.as_str().cmp(path)).is_ok())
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

fn pick(state: &mut State, path: String, tx: &mut Tx) {
    let Some(finder) = state.notebook.finder.take() else {
        return;
    };
    state.notebook.revision += 1;
    io::open(state, &finder.surface, path, tx);
}

fn on_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(finder) = state.notebook.finder.as_mut() else {
        return false;
    };
    let rows = ranked(finder);
    match ev.key {
        Key::Down | Key::Up if !rows.is_empty() => {
            let last = rows.len() - 1;
            let at = finder.highlighted.min(last);
            finder.highlighted = match ev.key {
                Key::Down => (at + 1).min(last),
                _ => at.saturating_sub(1),
            };
            let row = (finder.highlighted > 0).then(|| row_key(&rows[finder.highlighted].0));
            attn_ui::finder::reveal(tx, LIST, row);
        }
        Key::Up => {}
        Key::Enter => {
            if let Some((path, _)) = rows.get(finder.highlighted).cloned() {
                pick(state, path, tx);
            }
        }
        Key::Escape => close(state, tx),
        _ => return false,
    }
    state.notebook.revision += 1;
    true
}

/// The finder over surface `id`, while it is open there, over the notebook or the tile it
/// finds in.
pub(crate) fn view(
    notebook: &super::Notebook,
    id: &SurfaceId,
    now_ms: i64,
    t: &Tokens,
) -> Option<El> {
    let finder = notebook.finder.as_ref().filter(|f| f.surface == *id)?;
    let rows = ranked(finder);
    let field = finder::field(
        TextInput::new(&finder.query)
            .key(FIELD)
            .plain()
            .width(None)
            .label(LABEL)
            .placeholder("Find a note…")
            .active_descendant(rows.get(finder.highlighted).map(|(path, _)| row_key(path)))
            .on_edit(|state: &mut State| {
                &mut state
                    .notebook
                    .finder
                    .as_mut()
                    .expect("the finder shows")
                    .query
            })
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
    let empty = match finder.files {
        None => "Loading notes…",
        Some(_) => "No notes match.",
    };
    let list = finder::list(
        LIST,
        rows.iter()
            .enumerate()
            .map(|(i, (path, touch))| {
                option(path, touch.as_ref(), i == finder.highlighted, now_ms, t)
            })
            .chain(
                rows.is_empty()
                    .then(|| finder::empty(t, "notebook.finder.empty", empty)),
            )
            .collect(),
    )
    .label(LABEL);
    let panel = col()
        .key("notebook.finder")
        .role("dialog")
        .label(LABEL)
        .max_h(finder::FinderSize::Narrow.max_height())
        .shrink()
        .min_h(0.0)
        .on_press_outside(close);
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

fn option(path: &str, touch: Option<&Touch>, highlighted: bool, now_ms: i64, t: &Tokens) -> El {
    let name = path.rsplit('/').next().unwrap_or(path).to_owned();
    let key = row_key(path);
    let picked = path.to_owned();
    let mut row = ListRow::new(key.clone(), format!("{name} {path}"))
        .role("option")
        .unfocusable()
        .cursor(highlighted)
        .selected(highlighted)
        .title(name.clone())
        .subtitle(Said::parts([Part::Code(path.to_owned())]), t);
    if let Some(touch) = touch
        && let Some(at) = touch.at.as_deref()
    {
        let (mark, verb) = if touch.edited {
            (&icons::PENCIL, "edited")
        } else {
            (&icons::OPENED, "opened")
        };
        let ago = age(at, now_ms);
        row = row.aside(
            attn_ui::blocks::Inline::joined()
                .key(format!("{key}.touched"))
                .label(format!("{verb} {ago}"))
                .child(icon(mark, IconSize::Small, t.text_tertiary))
                .child(age_column(ago, t)),
        );
    }
    row.build(t)
        .label(format!("{name} {path}"))
        .on_press_tx(move |state: &mut State, tx: &mut Tx| pick(state, picked.clone(), tx))
}

/// The browsable notebook surface ⌘P, ⌘\, and note history act on (excludes pinned single-file
/// markdown tiles in Edit mode).
pub(crate) fn target(state: &State) -> Option<SurfaceId> {
    let id = active_surface(state)?;
    state
        .notebook
        .surface(&id)
        .is_some_and(|s| !s.pinned)
        .then_some(id)
}

/// Any editor surface the keys act on: fullscreen notebook, folder editor tile, or a markdown
/// tile currently in Edit mode.
pub(crate) fn active_surface(state: &State) -> Option<SurfaceId> {
    if state.window.layer == Some(crate::shell::Layer::Notebook) {
        return Some(SurfaceId::Fullscreen);
    }
    let (_, leaf) = state.window.acting(&state.facts)?;
    state
        .notebook
        .tiles
        .contains_key(&leaf)
        .then_some(SurfaceId::Tile(leaf))
}
