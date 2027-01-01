use std::path::{Path, PathBuf};

use attn_term::links::{self, Line, Open, Target};
use attn_term::{Metrics, Overlay, OverlayKind};
use attn_ui::colors::TerminalColors;
use rune::{Mods, Tx};

use super::{Term, Terminals};
use crate::State;
use crate::files::{
    self,
    place::{self, From, Thing},
};
use crate::references::{Subject, subject};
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
    File {
        path: String,
        line: Option<u32>,
        cwd: Option<String>,
        host: Option<String>,
    },
    Page(String),
    Reference(Subject),
    Artifact {
        id: String,
        state: Option<String>,
    },
}

struct Found {
    target: Target,
    seen: bool,
    rows: Vec<(u32, u16, u16)>,
}

impl Found {
    /// Whether it is known to lead somewhere other than to a seed or a session.
    fn leads_elsewhere(&self) -> bool {
        let named = match &self.target {
            Target::Url(url) => subject(url),
            Target::Path { .. } => None,
        };
        self.seen && named.is_none()
    }
}

impl Terminals {
    pub(super) fn hover(&mut self, id: &str, at: Option<(f32, f32)>, accelerator: bool) -> bool {
        let metrics = self.metrics();
        let home = home();
        if let Some(term) = self.panes.get_mut(id)
            && term.view.selecting.is_none()
        {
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
        }
        let pointing = self.acts_under_pointer(id, accelerator);
        self.pointing_link_in(pointing.then(|| id.to_owned()))
    }

    /// Whether a press where the pointer rests does something: on a reference, or on a link
    /// while the accelerator is held.
    fn acts_under_pointer(&mut self, id: &str, accelerator: bool) -> bool {
        let Some(term) = self.panes.get(id).filter(|t| t.view.selecting.is_none()) else {
            return false;
        };
        let Some(hover) = &term.view.hover else {
            return false;
        };
        match &hover.link {
            Some(_) if accelerator => true,
            Some(link) if link.leads_elsewhere() => false,
            _ => self.points_at_mark(id),
        }
    }

    pub(crate) fn accelerator(&mut self, held: bool) -> bool {
        let hovered: Vec<String> = (self.panes.iter())
            .filter(|(_, term)| term.view.hover.is_some())
            .map(|(id, _)| id.as_str().to_owned())
            .collect();
        let pointing = (hovered.into_iter()).find(|id| self.acts_under_pointer(id, held));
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
        tx: &mut Tx,
    ) -> Result<Option<InApp>, String> {
        let Some(target) = self.clicked_at(id, at) else {
            return Ok(None);
        };
        let place = self.panes.get(id).map(|t| t.place.clone());
        opens(&target, place.unwrap_or_default(), in_app, tx)
    }

    pub(super) fn presses_link(&mut self, id: &str, at: (f32, f32)) -> bool {
        self.clicked_at(id, at).is_some()
    }

    /// Whether a link known to lead elsewhere than to a seed or session is at `at`. A path on
    /// another machine is not: the app cannot look for it, so one named inside it goes first.
    pub(super) fn shows_link_at(&mut self, id: &str, at: (f32, f32)) -> bool {
        let metrics = self.metrics();
        let home = home();
        let Some(term) = self.panes.get_mut(id) else {
            return false;
        };
        screen_cell(term, &metrics, at)
            .and_then(|cell| find(term, cell, home.as_deref()))
            .is_some_and(|found| found.leads_elsewhere())
    }

    fn clicked_at(&mut self, id: &str, at: (f32, f32)) -> Option<Target> {
        let metrics = self.metrics();
        let home = home();
        let term = self.panes.get_mut(id)?;
        let cell = screen_cell(term, &metrics, at)?;
        find(term, cell, home.as_deref())
            .or_else(|| path_elsewhere(term, cell, |_| true))
            .map(|f| f.target)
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
    place: Place,
    in_app: bool,
    tx: &mut Tx,
) -> Result<Option<InApp>, String> {
    let line = match target {
        Target::Path { line, .. } => *line,
        Target::Url(_) => None,
    };
    if let Target::Url(url) = target
        && let Some(named) = subject(url)
    {
        return Ok(Some(InApp::Reference(named)));
    }
    match target.open() {
        Open::Path(path) | Open::Markdown(path) => match folder(&path, &place) {
            Some(folder) => show_folder(&folder, tx).map(|()| None),
            None => Ok(Some(InApp::File {
                path,
                line,
                cwd: place.cwd,
                host: place.host,
            })),
        },
        Open::Url(url) if url.starts_with("attn://") => {
            Ok(crate::artifact::link(&url).map(|(id, state)| InApp::Artifact { id, state }))
        }
        Open::Url(url) if in_app && crate::markdown::links::is_web(&url) => {
            Ok(Some(InApp::Page(url)))
        }
        Open::Url(url) => {
            let _ = if url.starts_with("tel:") {
                crate::system_links::open(&url, tx)
            } else {
                tx.open_url(&url).map_err(|why| why.to_string())
            };
            Ok(None)
        }
    }
}

fn folder(path: &str, place: &Place) -> Option<PathBuf> {
    let here = place
        .away
        .is_none()
        .then(|| Path::new(path).canonicalize())?;
    here.ok().filter(|path| path.is_dir())
}

/// Shows a folder in the system's file manager. One with an extension can be an app's bundle,
/// which opening would run, so it is shown in the folder that holds it.
fn show_folder(folder: &Path, tx: &mut Tx) -> Result<(), String> {
    let shown = if folder.extension().is_some() {
        tx.reveal_path(folder).map_err(|why| why.to_string())
    } else {
        crate::system_links::open(&links::file_url(&folder.to_string_lossy()), tx)
            .map_err(|why| why.to_string())
    };
    shown.map_err(|why| format!("Could not open {}: {why}", folder.display()))
}

/// Shows what `opens` gave for a press at `at` of the window in `tile`, beside it, for the
/// session `reader` or else the one of `tile`: an empty `reader` or tile names none.
pub(crate) fn show_opened(
    state: &mut State,
    opened: Result<Option<InApp>, String>,
    at: [f32; 2],
    tile: &Holder,
    reader: &str,
    tx: &mut Tx,
) {
    let from = From::terminal(state, tile, reader);
    match opened {
        Ok(Some(InApp::Reference(target))) => {
            let words = [at[0], at[1], 0.0, 0.0];
            let href = crate::references::href(&target);
            crate::markdown::ids::open_at(state, &href, target, words, from, tx)
        }
        Ok(Some(InApp::Artifact { id, state: at })) => {
            place::show(state, Thing::Artifact { id, at }, from, tx)
        }
        Ok(Some(InApp::Page(url))) if from.in_ask() => {
            place::show(state, Thing::Web(url), from, tx)
        }
        Ok(Some(InApp::Page(url))) => crate::browser::open_beside(
            state,
            tile.desktop.clone(),
            Some(tile.pane.clone()),
            url,
            tx,
        ),
        Ok(Some(InApp::File {
            path,
            line,
            cwd,
            host,
        })) => {
            let session = (!reader.is_empty()).then(|| reader.to_owned()).or_else(|| {
                (state.facts.desktops.iter())
                    .find(|desktop| desktop.id == tile.desktop)
                    .and_then(|desktop| crate::desktop::session_of_leaf(desktop, &tile.pane))
            });
            let on_a_desktop = !tile.desktop.is_empty();
            let editor = crate::editor::runs_in_terminal(state).then(|| files::TerminalEditor {
                cwd,
                beside: on_a_desktop.then(|| (tile.desktop.clone(), tile.pane.clone())),
            });
            let link = files::Link {
                address: files::on_machine(host, path),
                line,
                start: None,
                ask: None,
                session,
                from,
                editor,
                with: None,
            };
            files::open(state, link, tx)
        }
        Ok(None) => {}
        Err(refusal) => state.window.notify(refusal, tx),
    }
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

fn line_at(term: &mut Term, (row, col): (u32, u16)) -> Option<(Line, usize)> {
    let (cols, rows) = term.vt.size();
    let total = term.vt.history() + u32::from(rows);
    let vt = &mut term.vt;
    let (first, last) = links::extent(row, total, |r| vt.row_continues(r));
    let line = Line::over(first, last, cols, |r| vt.link_row(r));
    let index = line.index(row, col)?;
    Some((line, index))
}

fn find(term: &mut Term, cell: (u32, u16), home: Option<&str>) -> Option<Found> {
    let (line, index) = line_at(term, cell)?;
    let away = term.place.away.is_some();
    let cwd = term.place.cwd.as_deref();
    let local = |path: &str| links::resolve(path, cwd, home).filter(|p| Path::new(p).exists());
    if let Some(mut link) = links::hyperlink_at(&line, index) {
        let relative = match &link.target {
            Target::Url(uri) => links::schemeless_path(uri),
            Target::Path { .. } => None,
        };
        let named = |path: String| {
            if away {
                Some(as_named_there(&path, cwd))
            } else {
                local(&path)
            }
        };
        match relative.map(named) {
            None => return Some(found(&line, link)),
            Some(Some(path)) => {
                link.target = Target::Path {
                    path,
                    line: None,
                    column: None,
                };
                return Some(found(&line, link));
            }
            Some(None) => {}
        }
    }
    if let Some(link) = links::url_at(&line, index) {
        return Some(found(&line, link));
    }
    if away {
        return path_elsewhere(term, cell, names_a_file);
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
        .map(|link| found(&line, link))
}

fn found(line: &Line, link: links::Link) -> Found {
    Found {
        rows: line.rows(link.span),
        target: link.target,
        seen: true,
    }
}

fn as_named_there(path: &str, cwd: Option<&str>) -> String {
    links::resolve(path, cwd, None).unwrap_or_else(|| path.to_owned())
}

/// The path at `cell` as another machine has it, where the app cannot look whether it exists.
fn path_elsewhere(
    term: &mut Term,
    cell: (u32, u16),
    names: impl Fn(&str) -> bool,
) -> Option<Found> {
    term.place.away.as_ref()?;
    let (line, index) = line_at(term, cell)?;
    let fragment = links::fragment_at(&line, index)?;
    let candidates = links::path_candidates(&line, fragment);
    let innermost = candidates.iter().map(|c| c.span.start).max()?;
    let mut link = (candidates.into_iter()).find(|c| c.span.start == innermost)?;
    if let Target::Path { path, .. } = &mut link.target {
        if !names(path) {
            return None;
        }
        *path = as_named_there(path, term.place.cwd.as_deref());
    }
    Some(Found {
        seen: false,
        ..found(&line, link)
    })
}

fn names_a_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let extension = name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty());
    path.contains('/')
        || extension.is_some_and(|(_, e)| e.starts_with(|c: char| c.is_ascii_alphabetic()))
}
