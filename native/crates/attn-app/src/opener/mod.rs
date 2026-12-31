mod paths;
pub(crate) mod rank;
mod view;

use attn_protocol::{
    BrowseDirectoryMessage, BrowseDirectoryResultMessage, FsIndexMessage, FsIndexResultMessage,
    OpenMarkdownMessage, OpenMarkdownResultMessage, OutpostInfo, RecentFilesMessage,
    RecentFilesResultMessage,
};
use rune::{Key, KeyEvent, TextEdit, Tx};

use crate::State;
use crate::shell::{Layer, Palette};

pub(crate) use view::view;

const EXTENSIONS: [&str; 2] = ["md", "attndoc"];
pub(crate) const RECENTS: i64 = 50;
/// How long typing settles before the opener browses a typed folder.
const BROWSE_DELAY: f64 = 0.15;
pub(crate) const FIELD: &str = "opener.field";
pub(crate) const NOTEBOOK_ROOT: &str = "notebook.root.effective";

#[derive(Default)]
pub struct Opener {
    pub(crate) query: TextEdit,
    root: Option<String>,
    session: Option<String>,
    recents: Vec<rank::Recent>,
    index: Vec<String>,
    truncated: bool,
    indexing: bool,
    refused: Option<String>,
    browse: Browse,
    pub(crate) scope: Scope,
    highlighted: Option<String>,
    opening: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Scope {
    #[default]
    Every,
    Machine(Option<String>),
}

impl Scope {
    fn host(&self) -> Option<String> {
        match self {
            Scope::Machine(Some(host)) => Some(host.clone()),
            _ => None,
        }
    }

    fn holds(&self, host: Option<&str>) -> bool {
        match self {
            Scope::Every => true,
            Scope::Machine(machine) => machine.as_deref() == host,
        }
    }

    fn step(&self, outposts: &[OutpostInfo], forward: bool) -> Scope {
        let ring: Vec<Scope> = [Scope::Every, Scope::Machine(None)]
            .into_iter()
            .chain(outposts.iter().map(|o| Scope::Machine(Some(o.id.clone()))))
            .collect();
        let at = ring.iter().position(|s| s == self).unwrap_or(0);
        let next = if forward { at + 1 } else { at + ring.len() - 1 };
        ring[next % ring.len()].clone()
    }
}

#[derive(Default)]
struct Browse {
    at: Option<f64>,
    host: Option<String>,
    entries: Vec<Entry>,
    listing: bool,
    failed: Option<String>,
}

struct Entry {
    name: String,
    shown: String,
    path: String,
    folder: bool,
}

pub(crate) struct Row {
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) detail: String,
    target: String,
    folder: bool,
    pub(crate) host: Option<String>,
    pub(crate) at: Option<String>,
    pub(crate) edited: bool,
}

pub(crate) fn open(state: &mut State, tx: &mut Tx) {
    let session = behind_screen(state);
    let folder = session
        .as_ref()
        .filter(|s| s.host.as_deref().is_none_or(str::is_empty))
        .map(|s| s.directory.as_unverified_str().to_owned())
        .filter(|d| !d.is_empty());
    let root = folder.or_else(|| {
        state
            .facts
            .settings
            .get(NOTEBOOK_ROOT)
            .filter(|r| !r.is_empty())
            .cloned()
    });
    let opening = state.opener.opening + 1;
    state.opener = Opener {
        root: root.clone(),
        session: session.map(|s| s.id.as_str().to_owned()),
        indexing: root.is_some(),
        opening,
        ..Opener::default()
    };
    state.window.open_layer(Layer::Palette(Palette::Files));
    tx.focus_and_reveal(FIELD, false);
    state.ask(
        |id| RecentFilesMessage {
            limit: Some(RECENTS),
            request_id: Some(id),
            ..RecentFilesMessage::new()
        },
        move |state, answer, _| {
            let Some(result) = answer
                .parse::<RecentFilesResultMessage>()
                .filter(|r| r.success)
            else {
                return;
            };
            if state.opener.opening == opening {
                state.opener.recents = result
                    .files
                    .into_iter()
                    .map(|f| rank::Recent {
                        edited: f.source == "edited",
                        path: f.path,
                        at: f.last_at,
                        host: f.host.filter(|h| !h.is_empty()),
                    })
                    .collect();
            }
        },
        tx,
    );
    let Some(root) = root else {
        return;
    };
    state.ask(
        |id| FsIndexMessage {
            root: Some(root),
            extensions: Some(EXTENSIONS.map(str::to_owned).to_vec()),
            request_id: Some(id),
            ..FsIndexMessage::new()
        },
        move |state, answer, _| {
            if state.opener.opening != opening {
                return;
            }
            state.opener.indexing = false;
            match answer.outcome() {
                Ok(reply) => {
                    if let Some(result) = reply.parse::<FsIndexResultMessage>() {
                        state.opener.index = result.files;
                        state.opener.truncated = result.truncated;
                    }
                }
                Err(refusal) => state.opener.refused = Some(refusal),
            }
        },
        tx,
    );
}

pub(crate) fn behind_screen(state: &State) -> Option<&attn_protocol::Session> {
    if state.window.view != crate::shell::View::Desktop {
        return None;
    }
    let (desktop, leaf) = state.window.acting(&state.facts)?;
    let session = crate::desktop::session_of_leaf(desktop, &leaf)?;
    state
        .facts
        .sessions
        .iter()
        .find(|s| s.id.as_str() == session)
}

pub(crate) fn close(state: &mut State, tx: &mut Tx) {
    crate::focus::close_layer(state, Layer::Palette(Palette::Files), tx);
}

pub(crate) fn rows(state: &State) -> (Vec<Row>, String) {
    let opener = &state.opener;
    let query = opener.query.text.as_str();
    if paths::is_path(query) {
        let rows = opener
            .browse
            .entries
            .iter()
            .map(|e| Row {
                key: e.path.clone(),
                title: if e.folder {
                    format!("{}/", e.name)
                } else {
                    e.name.clone()
                },
                detail: e.shown.clone(),
                target: if e.folder {
                    paths::descend(&e.shown)
                } else {
                    e.path.clone()
                },
                folder: e.folder,
                host: opener.browse.host.clone(),
                at: None,
                edited: false,
            })
            .collect();
        let empty = if paths::browse_input(query, browse_root(opener)).is_none() {
            "No folder to resolve this path against."
        } else if opener.browse.listing || opener.browse.at.is_some() {
            "Listing…"
        } else if let Some(reason) = &opener.browse.failed {
            reason
        } else {
            "Nothing here matches."
        };
        return (rows, empty.to_owned());
    }
    let outposts = crate::launcher::outposts(state);
    let mut files = rank::merged(&opener.recents, opener.root.as_deref(), &opener.index);
    files.retain(|f| {
        let host = f.host.as_deref();
        host.is_none_or(|h| crate::launcher::outpost(outposts, h).is_some())
            && opener.scope.holds(host)
    });
    let rows = rank::ranked(&files, query)
        .into_iter()
        .map(|f| Row {
            key: match &f.host {
                Some(host) => format!("{host}:{}", f.path),
                None => f.path.clone(),
            },
            title: rank::basename(&f.label).to_owned(),
            detail: f.label.clone(),
            target: f.path,
            folder: false,
            host: f.host,
            at: f.recent_at,
            edited: f.edited,
        })
        .collect();
    let empty = match (&opener.scope, &opener.refused) {
        (Scope::Machine(host), _) if query.trim().is_empty() => format!(
            "No recent files on {}.",
            crate::launcher::machine_name(&crate::launcher::offered(state, crate::launcher::outposts(state)), host.as_deref())
        ),
        _ if opener.indexing => "Loading files…".to_owned(),
        (_, Some(refusal)) => refusal.clone(),
        _ if query.trim().is_empty() => {
            "No recently opened files. Type to search, or a path to browse.".to_owned()
        }
        _ if opener.truncated => {
            "No files match (the index is capped, so some files are missing). Type a path to browse."
                .to_owned()
        }
        _ => "No files match. Type a path to browse.".to_owned(),
    };
    (rows, empty)
}

fn step_scope(state: &mut State, forward: bool, tx: &mut Tx) {
    state.opener.scope = state
        .opener
        .scope
        .step(crate::launcher::outposts(state), forward);
    state.opener.highlighted = None;
    state.opener.browse = Browse::default();
    if paths::is_path(&state.opener.query.text) {
        state.opener.browse.at = Some(tx.clock());
        tx.wake_at(tx.clock());
    }
    attn_ui::finder::reveal(tx, view::LIST, None);
}

fn browse_root(opener: &Opener) -> Option<&str> {
    match opener.scope {
        Scope::Machine(Some(_)) => None,
        _ => opener.root.as_deref(),
    }
}

pub(crate) fn highlighted(opener: &Opener, rows: &[Row]) -> Option<usize> {
    opener
        .highlighted
        .as_ref()
        .and_then(|key| rows.iter().position(|r| &r.key == key))
        .or((!rows.is_empty()).then_some(0))
}

fn reveal(state: &State, tx: &mut Tx) {
    let (rows, _) = rows(state);
    let row = highlighted(&state.opener, &rows)
        .filter(|&at| at > 0)
        .map(|at| view::row_key(&rows[at]));
    attn_ui::finder::reveal(tx, view::LIST, row);
}

pub(crate) fn edited(state: &mut State, tx: &mut Tx) {
    reveal(state, tx);
    let browsing = paths::is_path(&state.opener.query.text);
    if !browsing {
        state.opener.browse = Browse::default();
    }
    state.opener.browse.at = browsing.then(|| tx.clock() + BROWSE_DELAY);
    if let Some(at) = state.opener.browse.at {
        tx.wake_at(at);
    }
}

pub(crate) fn browse_due(state: &mut State, tx: &mut Tx) -> bool {
    if state
        .opener
        .browse
        .at
        .take_if(|at| tx.clock() >= *at)
        .is_none()
    {
        return false;
    }
    let Some(input) = paths::browse_input(&state.opener.query.text, browse_root(&state.opener))
    else {
        return true;
    };
    let host = state.opener.scope.host();
    let (opening, asked) = (state.opener.opening, (input.clone(), host.clone()));
    state.opener.browse.listing = true;
    state.ask(
        |id| BrowseDirectoryMessage {
            host,
            input_path: input,
            extensions: Some(EXTENSIONS.map(str::to_owned).to_vec()),
            request_id: Some(id),
            ..BrowseDirectoryMessage::new()
        },
        move |state, answer, tx| {
            let opener = &mut state.opener;
            let now = paths::browse_input(&opener.query.text, browse_root(opener))
                .map(|input| (input, opener.scope.host()));
            if opener.opening != opening || now.as_ref() != Some(&asked) {
                return;
            }
            let (result, failed) = match answer.parse::<BrowseDirectoryResultMessage>() {
                Some(result) if result.success => (Some(result), None),
                other => (
                    None,
                    Some(
                        other
                            .filter(|r| r.refused == Some(true))
                            .and_then(|r| r.error)
                            .unwrap_or_else(|| "That folder could not be listed.".to_owned()),
                    ),
                ),
            };
            let home = result
                .as_ref()
                .and_then(|r| r.home_path.clone())
                .unwrap_or_default();
            opener.browse = Browse {
                host: asked.1.clone(),
                failed,
                entries: result
                    .map(|r| r.entries)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|e| Entry {
                        shown: crate::picker::display_path(&e.path, &home),
                        name: e.name,
                        path: e.path,
                        folder: e.is_dir,
                    })
                    .collect(),
                ..Browse::default()
            };
            reveal(state, tx);
        },
        tx,
    );
    true
}

pub(crate) fn on_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let (rows, _) = rows(state);
    let at = highlighted(&state.opener, &rows);
    match ev.key {
        Key::Down | Key::Up if !rows.is_empty() => {
            let last = rows.len() - 1;
            let next = match (&ev.key, at) {
                (Key::Down, Some(i)) => (i + 1).min(last),
                (Key::Up, Some(i)) => i.saturating_sub(1),
                _ => 0,
            };
            state.opener.highlighted = Some(rows[next].key.clone());
            let row = (next > 0).then(|| view::row_key(&rows[next]));
            attn_ui::finder::reveal(tx, view::LIST, row);
            true
        }
        Key::Enter => {
            if let Some(row) = at.and_then(|i| rows.into_iter().nth(i)) {
                pick(state, row, tx);
            }
            true
        }
        Key::Escape => {
            close(state, tx);
            true
        }
        Key::Tab
            if !crate::launcher::outposts(state).is_empty()
                && !(ev.mods.cmd || ev.mods.alt || ev.mods.ctrl) =>
        {
            step_scope(state, !ev.mods.shift, tx);
            true
        }
        Key::Backspace
            if state.opener.query.text.is_empty() && state.opener.scope != Scope::Every =>
        {
            state.opener.scope = Scope::Every;
            state.opener.highlighted = None;
            attn_ui::finder::reveal(tx, view::LIST, None);
            true
        }
        _ => false,
    }
}

pub(crate) fn pick_key(state: &mut State, key: &str, tx: &mut Tx) {
    let (rows, _) = rows(state);
    if let Some(row) = rows.into_iter().find(|r| r.key == key) {
        pick(state, row, tx);
    }
}

fn pick(state: &mut State, row: Row, tx: &mut Tx) {
    if row.folder {
        state.opener.query = TextEdit::new(row.target.clone());
        let end = row.target.len();
        state.opener.query.set_caret(end);
        state.opener.highlighted = None;
        edited(state, tx);
        return;
    }
    let outposts = crate::launcher::outposts(state);
    if crate::outpost::home_reach(row.host.as_deref(), outposts).offline() {
        let machine = crate::launcher::machine_name(
            &crate::launcher::offered(state, outposts),
            row.host.as_deref(),
        );
        state.window.notify(
            format!("Could not open {}: {machine} is offline", row.title),
            tx,
        );
        return;
    }
    close(state, tx);
    let session = state.opener.session.clone();
    let link = crate::files::Link {
        session,
        from: crate::files::place::From::here(state),
        ..crate::files::Link::to(crate::files::on_machine(row.host, row.target))
    };
    crate::files::open(state, link, tx);
}

pub(crate) fn open_markdown(
    state: &mut State,
    path: String,
    host: Option<String>,
    session: Option<String>,
    tx: &mut Tx,
) {
    let asked = path.clone();
    state.ask(
        |id| OpenMarkdownMessage {
            path: asked,
            host,
            session_id: session.map(attn_protocol::SessionID::new),
            request_id: Some(id),
            ..OpenMarkdownMessage::new()
        },
        move |state, answer, tx| {
            let opened = answer
                .outcome()
                .map(|reply| reply.parse::<OpenMarkdownResultMessage>());
            match opened {
                Ok(Some(result)) => {
                    if let (Some(desktop), Some(tile)) = (result.desktop_id, result.tile_id) {
                        crate::shell::uncover_tiles(state, tx);
                        crate::dispatch(state, crate::Action::OpenTile { desktop, tile }, tx);
                    }
                }
                Ok(None) => {}
                Err(why) => state
                    .window
                    .notify(format!("Could not open {path}: {why}"), tx),
            }
        },
        tx,
    );
}
