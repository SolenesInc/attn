use std::path::Path;

use attn_term::links::{self, Line, Open, Target};
use attn_term::{Metrics, Overlay, OverlayKind};
use attn_ui::colors::TerminalColors;
use rune::{Mods, Tx};

use super::{Term, Terminals};
use crate::State;
use crate::file_openers::Openers;
use crate::machine::Machines;
use crate::shell::Holder;

/// The underline's opacity over the text's color.
const UNDERLINE_ALPHA: u8 = 204;

pub(crate) fn accelerator(mods: Mods) -> bool {
    mods.logo || mods.ctrl
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Place {
    pub cwd: Option<String>,
    pub host: Option<String>,
    pub away: Option<String>,
}

pub(super) struct Hover {
    at: (f32, f32),
    pub(super) cell: (u32, u16),
    link: Option<Found>,
    stale: bool,
}

pub(crate) enum InApp {
    Markdown(String),
    Tile {
        opener: String,
        path: String,
    },
    Page(String),
    Artifact {
        id: String,
        state: Option<String>,
    },
    Editor {
        path: String,
        line: Option<u32>,
        cwd: String,
        host: Option<String>,
    },
}

struct Found {
    target: Target,
    rows: Vec<(u32, u16, u16)>,
}

impl Terminals {
    pub(super) fn hover(&mut self, id: &str, at: Option<(f32, f32)>, accelerator: bool) -> bool {
        let metrics = self.metrics();
        let home = home();
        let over_link = match self.panes.get_mut(id) {
            Some(term) if term.view.selecting.is_none() => {
                let at = at.and_then(|at| Some((at, screen_cell(term, &metrics, at)?)));
                let unchanged = term
                    .view
                    .hover
                    .as_ref()
                    .map(|h| (!h.stale).then_some(h.cell))
                    == Some(at.map(|(_, cell)| cell));
                if !unchanged {
                    let hover = at.map(|(at, cell)| Hover {
                        at,
                        cell,
                        link: find(term, cell, home.as_deref()),
                        stale: false,
                    });
                    let had = term.view.hover.as_ref().is_some_and(|h| h.link.is_some());
                    let has = hover.as_ref().is_some_and(|h| h.link.is_some());
                    term.view.hover = hover;
                    self.undrawn |= had || has;
                }
                term.view.hover.as_ref().is_some_and(|h| h.link.is_some())
            }
            _ => false,
        };
        let points = accelerator && (over_link || self.points_at_mark(id));
        let pointing = points.then(|| id.to_owned());
        self.pointing_link_in(pointing)
    }

    pub(crate) fn accelerator(&mut self, held: bool) -> bool {
        let hovered: Vec<(String, bool)> = self
            .panes
            .iter()
            .filter(|_| held)
            .filter_map(|(id, t)| Some((id.clone(), t.view.hover.as_ref()?.link.is_some())))
            .collect();
        let pointing = hovered
            .into_iter()
            .find(|(id, link)| *link || self.points_at_mark(id))
            .map(|(id, _)| id);
        self.pointing_link_in(pointing)
    }

    fn pointing_link_in(&mut self, id: Option<String>) -> bool {
        if self.pointing == id {
            return false;
        }
        self.pointing = id;
        true
    }

    pub(crate) fn pointing_link(&self) -> Option<&str> {
        self.pointing.as_deref()
    }

    pub(crate) fn open_link_at(
        &mut self,
        id: &str,
        at: (f32, f32),
        in_app: bool,
        in_editor: bool,
        openers: &Openers,
        tx: &mut Tx,
    ) -> Result<Option<InApp>, String> {
        let Some(target) = self.clicked_at(id, at) else {
            return Ok(None);
        };
        let place = self.panes.get(id).map(|t| &t.place);
        opens(&target, place, in_app, in_editor, openers, tx)
    }

    pub(super) fn presses_link(&mut self, id: &str, at: (f32, f32)) -> bool {
        self.clicked_at(id, at).is_some()
    }

    pub(super) fn shows_link_at(&mut self, id: &str, at: (f32, f32)) -> bool {
        let metrics = self.metrics();
        let home = home();
        let Some(term) = self.panes.get_mut(id) else {
            return false;
        };
        screen_cell(term, &metrics, at)
            .is_some_and(|cell| find(term, cell, home.as_deref()).is_some())
    }

    fn clicked_at(&mut self, id: &str, at: (f32, f32)) -> Option<Target> {
        let metrics = self.metrics();
        let home = home();
        let term = self.panes.get_mut(id)?;
        let cell = screen_cell(term, &metrics, at)?;
        find(term, cell, home.as_deref())
            .map(|f| f.target)
            .or_else(|| path_elsewhere(term, cell))
    }

    pub(super) fn hover_moved(term: &mut Term) {
        if let Some(hover) = &mut term.view.hover {
            hover.stale = true;
        }
        term.view.ids = None;
    }

    pub(super) fn refresh_hovers(&mut self) {
        let metrics = self.metrics();
        let home = home();
        for term in self.panes.values_mut() {
            let Some(at) = term.view.hover.as_ref().filter(|h| h.stale).map(|h| h.at) else {
                continue;
            };
            term.view.hover = screen_cell(term, &metrics, at).map(|cell| Hover {
                at,
                cell,
                link: find(term, cell, home.as_deref()),
                stale: false,
            });
        }
    }

    pub(super) fn link_overlays(term: &mut Term, theme: &TerminalColors) -> Vec<Overlay> {
        let Some(found) = term.view.hover.as_ref().and_then(|h| h.link.as_ref()) else {
            return Vec::new();
        };
        let rows = u32::from(term.vt.size().1);
        let top = term.vt.view_top();
        found
            .rows
            .iter()
            .filter(|(row, ..)| (top..top + rows).contains(row))
            .map(|&(row, start, end)| Overlay {
                row: (row - top) as u16,
                cols: (start, end),
                color: theme.fg,
                alpha: UNDERLINE_ALPHA,
                kind: OverlayKind::Underline,
            })
            .collect()
    }
}

/// Where a press on `target`, named in `place`, opens it: in attn, which the caller shows, or with
/// the system at once.
fn opens(
    target: &Target,
    place: Option<&Place>,
    in_app: bool,
    in_editor: bool,
    openers: &Openers,
    tx: &mut Tx,
) -> Result<Option<InApp>, String> {
    let line = match target {
        Target::Path { line, .. } => *line,
        Target::Url(_) => None,
    };
    let away = place.and_then(|p| p.away.as_deref());
    match (target.open(), away) {
        (Open::Path(path) | Open::Markdown(path), Some(machine)) => Err(format!(
            "{path} is on {machine}; opening files on another machine isn't supported yet"
        )),
        (Open::Path(path) | Open::Markdown(path), None)
            if openers.tile(&path).is_some() && Path::new(&path).is_file() =>
        {
            let opener = openers.tile(&path).unwrap_or_default().to_owned();
            Ok(Some(InApp::Tile { opener, path }))
        }
        (Open::Markdown(path), None) => Ok(Some(InApp::Markdown(path))),
        (Open::Path(path), None) if in_editor && crate::editor::edits_as_text(&path) => {
            let folder = || Some(Path::new(&path).parent()?.to_str()?.to_owned());
            let cwd = place.and_then(|p| p.cwd.clone()).or_else(folder);
            let host = place.and_then(|p| p.host.clone());
            Ok(cwd.map(|cwd| InApp::Editor {
                path,
                line,
                cwd,
                host,
            }))
        }
        (Open::Url(url), _) if url.starts_with("attn://") => {
            Ok(crate::artifact::link(&url).map(|(id, state)| InApp::Artifact { id, state }))
        }
        (Open::Url(url), _) if in_app && crate::markdown::links::is_web(&url) => {
            Ok(Some(InApp::Page(url)))
        }
        (opening, _) => {
            open(opening, tx);
            Ok(None)
        }
    }
}

/// Shows what `opens` gave for a press in `tile`, beside it, for the session `reader` or else
/// the one of `tile`: an empty `reader` or tile names none.
pub(crate) fn show_opened(
    state: &mut State,
    opened: Result<Option<InApp>, String>,
    tile: &Holder,
    reader: &str,
    tx: &mut Tx,
) {
    match opened {
        Ok(Some(InApp::Artifact { id, state: at })) if !tile.desktop.is_empty() => {
            crate::artifact::tile::open_beside(
                state,
                tile.desktop.clone(),
                Some(tile.pane.clone()),
                id,
                at,
                tx,
            )
        }
        Ok(Some(InApp::Artifact { id, state: at })) => {
            crate::artifact::open(state, id, at, false, tx)
        }
        Ok(Some(InApp::Tile { opener, path })) => {
            let beside = (!tile.desktop.is_empty()).then(|| attn_client::TileKey {
                desktop: tile.desktop.clone(),
                tile: tile.pane.clone(),
            });
            crate::file_openers::show(state, &opener, &path, beside.as_ref(), tx)
        }
        Ok(Some(InApp::Page(url))) => crate::browser::open_beside(
            state,
            tile.desktop.clone(),
            Some(tile.pane.clone()),
            url,
            tx,
        ),
        Ok(Some(InApp::Editor {
            path,
            line,
            cwd,
            host,
        })) => {
            let beside =
                (!tile.desktop.is_empty()).then(|| (tile.desktop.clone(), tile.pane.clone()));
            crate::editor::open_in_terminal(state, &path, line, cwd, host, beside, tx)
        }
        Ok(Some(InApp::Markdown(markdown))) => {
            let session = (!reader.is_empty()).then(|| reader.to_owned()).or_else(|| {
                state
                    .facts
                    .desktops
                    .iter()
                    .find(|desktop| desktop.id == tile.desktop)
                    .and_then(|desktop| crate::desktop::session_of_leaf(desktop, &tile.pane))
            });
            let host = session
                .as_ref()
                .and_then(|id| state.facts.sessions.iter().find(|s| &s.id == id))
                .and_then(|s| s.host.clone())
                .filter(|h| !h.is_empty());
            crate::opener::open_markdown(state, markdown, host, session, tx);
        }
        Ok(None) => {}
        Err(refusal) => state.window.notify(refusal, tx),
    }
}

/// Opens the home's file at `path`, on `line` where one is given, as a press on that path in a
/// terminal of the home does, beside `tile`.
pub(crate) fn open_path(
    state: &mut State,
    path: String,
    line: Option<u32>,
    tile: &Holder,
    tx: &mut Tx,
) {
    let place = Place {
        away: Machines::of(&state.facts).away(None),
        ..Place::default()
    };
    let target = Target::Path {
        path,
        line,
        column: None,
    };
    let in_editor = crate::editor::runs_in_terminal(state);
    let openers = &state.readings.openers;
    let opened = opens(&target, Some(&place), false, in_editor, openers, tx);
    show_opened(state, opened, tile, "", tx);
}

fn open(opening: Open, tx: &mut Tx) {
    let _ = match opening {
        Open::Url(uri) if uri.starts_with("tel:") => crate::system_links::open(&uri, tx),
        Open::Url(uri) => tx.open_url(&uri).map_err(|why| why.to_string()),
        Open::Path(path) | Open::Markdown(path) => {
            tx.open_path(path).map_err(|why| why.to_string())
        }
    };
}

fn home() -> Option<String> {
    std::env::var("HOME").ok().filter(|h| !h.is_empty())
}

pub(super) fn screen_cell(
    term: &mut Term,
    metrics: &Metrics,
    at: (f32, f32),
) -> Option<(u32, u16)> {
    let (col, row) = super::cell_at(term, metrics, at)?;
    Some((term.vt.view_top() + u32::from(row), col))
}

fn line_at(term: &mut Term, (row, col): (u32, u16)) -> Option<(Line, usize, u32)> {
    let (cols, rows) = term.vt.size();
    let top = term.vt.view_top();
    let vt = &mut term.vt;
    let (first, last) = links::extent(row - top, u32::from(rows), |r| vt.row_continues(top + r));
    let line = Line::over(first, last, cols, |r| vt.link_row(top + r));
    let index = line.index(row - top, col)?;
    Some((line, index, top))
}

fn find(term: &mut Term, cell: (u32, u16), home: Option<&str>) -> Option<Found> {
    let (line, index, top) = line_at(term, cell)?;
    let found = |link: links::Link| Found {
        rows: line
            .rows(link.span)
            .into_iter()
            .map(|(r, start, end)| (top + r, start, end))
            .collect(),
        target: link.target,
    };
    let away = term.place.away.is_some();
    let cwd = term.place.cwd.as_deref();
    let local = |path: &str| {
        links::resolve(path, cwd, home).filter(|path| !away && Path::new(path).exists())
    };
    if let Some(mut link) = links::hyperlink_at(&line, index) {
        let relative = match &link.target {
            Target::Url(uri) => links::schemeless_path(uri),
            Target::Path { .. } => None,
        };
        match relative.map(|path| local(&path)) {
            None => return Some(found(link)),
            Some(Some(path)) => {
                link.target = Target::Path {
                    path,
                    line: None,
                    column: None,
                };
                return Some(found(link));
            }
            Some(None) => {}
        }
    }
    if let Some(link) = links::url_at(&line, index) {
        return Some(found(link));
    }
    if away {
        return None;
    }
    let fragment = links::fragment_at(&line, index)?;
    links::path_candidates(&line, fragment)
        .into_iter()
        .find_map(|mut link| {
            let Target::Path { path, .. } = &mut link.target else {
                return None;
            };
            *path = local(path)?;
            Some(link)
        })
        .map(found)
}

fn path_elsewhere(term: &mut Term, cell: (u32, u16)) -> Option<Target> {
    term.place.away.as_ref()?;
    let (line, index, _) = line_at(term, cell)?;
    let fragment = links::fragment_at(&line, index)?;
    let cwd = term.place.cwd.as_deref();
    let candidates = links::path_candidates(&line, fragment);
    let innermost = candidates.iter().map(|c| c.span.start).max()?;
    let mut target = candidates
        .into_iter()
        .find(|c| c.span.start == innermost)?
        .target;
    if let Target::Path { path, .. } = &mut target
        && !path.starts_with('~')
    {
        *path = links::resolve(path, cwd, None).unwrap_or_else(|| path.clone());
    }
    Some(target)
}
