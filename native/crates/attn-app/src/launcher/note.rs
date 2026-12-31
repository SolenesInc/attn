use std::collections::HashMap;

use attn_client::layout::LeafKind;
use attn_protocol::{
    FsIndexMessage, FsIndexResultMessage, FsWriteMessage, FsWriteResultMessage, ProfileID,
};
use rune::Tx;

use super::other::{self, Aim, Kept, Thing, Words, note_mut};
use crate::State;
use crate::notebook::finder::{self, LIMIT, Touch};
use crate::picker::Which;

/// Where a new note goes until the user picks another folder.
pub(crate) const INBOX: &str = "writing-inbox";
const FOLDER_PREF: &str = "attn.launcher.note_folder";
const EXTENSIONS: [&str; 2] = ["md", "attndoc"];

pub(crate) const WORDS: Words = Words {
    key: "note",
    list: "notes",
    title: "Notes",
    new: "New note",
    field: "Note title",
    placeholder: "Find a note, or name a new one",
    mark: &attn_ui::icon::NOTEBOOK,
};

pub(crate) struct Note {
    pub(crate) folder: String,
    /// The notes of the Notebook in order, once they arrive.
    files: Option<Vec<String>>,
    recents: Vec<(String, Touch)>,
    recents_arrived: bool,
    found: Vec<Kept>,
    writing: bool,
}

impl Note {
    fn remembered(chosen: Option<String>, recents: Vec<(String, Touch)>) -> Note {
        Note {
            folder: chosen
                .or_else(|| crate::frame::pref_string(FOLDER_PREF))
                .filter(|f| !f.is_empty())
                .unwrap_or_else(|| INBOX.to_owned()),
            files: None,
            recents,
            recents_arrived: false,
            found: Vec::new(),
            writing: false,
        }
    }

    pub(crate) fn found(&self) -> &[Kept] {
        &self.found
    }

    /// Whether what Enter does still rests on an answer: which notes there are, and which one was
    /// used last when it opens that one.
    pub(crate) fn is_waiting(&self, opens_the_latest: bool) -> bool {
        self.files.is_none() || (opens_the_latest && !self.recents_arrived)
    }

    /// Finds the notes that hold each word of `query` in their name, the best match first, or the
    /// notes used last when it is empty.
    pub(crate) fn find(&mut self, query: &str) {
        let files = self.files.as_deref();
        if query.trim().is_empty() {
            self.found = (self.recents.iter())
                .filter(|(path, _)| is_note(path))
                .filter(|(path, _)| files.is_none_or(|files| holds(files, path)))
                .take(LIMIT)
                .map(|(path, touch)| kept(path, Some(touch), false))
                .collect();
            return;
        }
        let words = words(query);
        if words.is_empty() {
            self.found = Vec::new();
            return;
        }
        let slug = slug(query);
        let recents: HashMap<&str, (usize, &Touch)> = (self.recents.iter().enumerate())
            .map(|(rank, (path, touch))| (path.as_str(), (rank, touch)))
            .collect();
        let mut scored: Vec<(bool, f64, usize, &String)> = (files.unwrap_or_default().iter())
            .filter_map(|path| {
                let name = stem(path).to_lowercase();
                (words.iter().all(|word| name.contains(word))).then(|| {
                    let rank = recents.get(path.as_str()).map_or(usize::MAX, |(at, _)| *at);
                    let score = crate::opener::rank::score(&name, &slug);
                    (self::slug(&name) == slug, score, rank, path)
                })
            })
            .collect();
        scored.sort_by(|a, b| {
            (b.0.cmp(&a.0))
                .then_with(|| b.1.total_cmp(&a.1))
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| a.3.cmp(b.3))
        });
        self.found = (scored.into_iter().take(LIMIT))
            .map(|(is_named, _, _, path)| {
                let touch = recents.get(path.as_str()).map(|(_, touch)| *touch);
                kept(path, touch, is_named)
            })
            .collect();
    }

    /// A path in the chosen folder that no note has, named after `title`.
    fn free_path(&self, title: &str, extension: &str) -> String {
        let files = self.files.as_deref().unwrap_or_default();
        let base = format!("{}/{}", self.folder, slug(title));
        let is_free = |stem: &String| {
            (EXTENSIONS.iter()).all(|extension| !holds(files, &format!("{stem}.{extension}")))
        };
        let stem = std::iter::once(base.clone())
            .chain((2..).map(|n| format!("{base}-{n}")))
            .find(is_free)
            .unwrap_or(base);
        format!("{stem}.{extension}")
    }

    fn learn(&mut self, path: String) {
        let files = self.files.get_or_insert_default();
        if let Err(at) = files.binary_search(&path) {
            files.insert(at, path);
        }
    }

    fn folders(&self) -> Vec<String> {
        let mut folders: Vec<String> = self
            .files
            .iter()
            .flatten()
            .filter_map(|f| f.rsplit_once('/').map(|(dir, _)| dir.to_owned()))
            .chain([INBOX.to_owned(), self.folder.clone()])
            .collect();
        folders.sort();
        folders.dedup();
        folders
    }
}

fn holds(files: &[String], path: &str) -> bool {
    files.binary_search_by(|f| f.as_str().cmp(path)).is_ok()
}

fn is_note(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, extension)| EXTENSIONS.contains(&extension))
}

fn stem(path: &str) -> &str {
    let name = crate::opener::rank::basename(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

fn kept(path: &str, touch: Option<&Touch>, is_named: bool) -> Kept {
    Kept {
        id: path.to_owned(),
        name: stem(path).to_owned(),
        folder: path.rsplit_once('/').map(|(folder, _)| folder.to_owned()),
        used_ms: touch.and_then(|touch| touch.used_ms),
        is_named,
    }
}

fn slug(title: &str) -> String {
    let mut slug = String::new();
    for c in title.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "untitled".to_owned()
    } else {
        slug.to_owned()
    }
}

pub(crate) fn enter(state: &mut State, which: Which, aim: Aim, tx: &mut Tx) {
    let Some(launcher) = state.window.launching.launcher(which) else {
        return;
    };
    if (launcher.other.as_ref())
        .and_then(|other| other.note())
        .is_some_and(|note| note.writing)
    {
        return;
    }
    let (opening, query) = (launcher.opening, launcher.query.text.clone());
    let root = crate::notebook::notebook_root(state);
    let chosen = state.window.launching.note_folder.clone();
    let mut note = Note::remembered(chosen, finder::visited(state, root.as_deref()));
    note.find(&query);
    other::show(state, which, Thing::Note(note), aim, tx);
    state.ask(
        |request_id| FsIndexMessage {
            extensions: Some(EXTENSIONS.map(str::to_owned).to_vec()),
            request_id: Some(request_id),
            ..FsIndexMessage::new()
        },
        move |state, answer, tx| {
            let mut files = answer
                .parse::<FsIndexResultMessage>()
                .filter(|r| r.success)
                .map(|r| r.files)
                .unwrap_or_default();
            files.sort();
            let take_in = move |note: &mut Note| note.files = Some(files);
            other::arrived(state, which, opening, take_in, tx);
        },
        tx,
    );
    finder::ask_recents(
        state,
        root,
        move |state, recents, tx| {
            let take_in = move |note: &mut Note| {
                note.recents = recents;
                note.recents_arrived = true;
            };
            other::arrived(state, which, opening, take_in, tx);
        },
        tx,
    );
}

pub(crate) fn step_folder(state: &mut State, which: Which, forward: bool) {
    let Some(note) = note_mut(state, which) else {
        return;
    };
    let folders = note.folders();
    let at = folders.iter().position(|f| *f == note.folder).unwrap_or(0);
    let step = if forward { 1 } else { folders.len() - 1 };
    let folder = folders[(at + step) % folders.len()].clone();
    note.folder = folder.clone();
    crate::frame::set_pref_string(FOLDER_PREF, &folder);
    state.window.launching.note_folder = Some(folder);
}

const UNTITLED: &str = "Untitled";

/// Writes a note named after `title` and opens it. A note that another program wrote there
/// meanwhile stays as it is: it opens when it was asked for by name, and otherwise the new one
/// takes the next name.
pub(crate) fn create(state: &mut State, which: Which, title: String, tx: &mut Tx) {
    let is_attndoc = crate::attndoc::is_enabled(&state.facts);
    let Some(note) = note_mut(state, which).filter(|n| !n.writing) else {
        return;
    };
    note.writing = true;
    let path = note.free_path(&title, if is_attndoc { "attndoc" } else { "md" });
    let heading = if title.is_empty() { UNTITLED } else { &title };
    let content = if is_attndoc {
        initial_attndoc(heading)
    } else {
        format!("# {heading}\n\n")
    };
    let written = path.clone();
    let profile = state.facts.profiles.selected.clone();
    state.ask(
        move |request_id| FsWriteMessage {
            path: written,
            content,
            profile_id: Some(ProfileID::new(profile)),
            request_id: Some(request_id),
            ..FsWriteMessage::new()
        },
        move |state, answer, tx| {
            let answer = answer.parse::<FsWriteResultMessage>();
            if let Some(note) = note_mut(state, which) {
                note.writing = false;
            }
            match answer {
                Some(r) if r.success && r.result.as_ref().is_some_and(|w| w.conflict) => {
                    if !title.is_empty() {
                        return open(state, which, path, None, tx);
                    }
                    if let Some(note) = note_mut(state, which) {
                        note.learn(path);
                        create(state, which, title, tx);
                    }
                }
                Some(r) if r.success => {
                    let caret = (!is_attndoc).then_some(2);
                    open(state, which, path, caret, tx)
                }
                refused => {
                    let why = refused
                        .and_then(|r| r.error)
                        .unwrap_or_else(|| "no answer".to_owned());
                    if let Some(launcher) = state.window.launching.launcher_mut(which) {
                        launcher.problem = Some(format!("Could not create {path}: {why}").into());
                    }
                }
            }
        },
        tx,
    );
}

fn initial_attndoc(title: &str) -> String {
    let doc = crate::attndoc::Doc {
        v: crate::attndoc::SCHEMA_VERSION,
        page: None,
        blocks: vec![
            crate::attndoc::Block::with_text("b_01", "h1", title),
            crate::attndoc::Block::new("b_02", "p"),
        ],
        extra: Default::default(),
    };
    crate::attndoc::canonical_text(&doc)
}

fn agent_beside(desktop: &attn_client::Desktop) -> Option<String> {
    let active = desktop.active_pane_id.as_str();
    match desktop
        .leaves()
        .into_iter()
        .find(|l| l.id == active)
        .map(|l| &l.kind)
    {
        Some(LeafKind::Tile { session, .. }) => session.clone(),
        _ => desktop
            .panes
            .iter()
            .find(|p| p.pane_id == active)
            .map(|p| p.session_id.clone())
            .filter(|s| !s.is_empty()),
    }
}

pub(crate) fn open(
    state: &mut State,
    which: Which,
    path: String,
    caret: Option<usize>,
    tx: &mut Tx,
) {
    let Some(launcher) = state.window.launching.launcher(which) else {
        return;
    };
    let Some(desktop) = launcher
        .desktop
        .clone()
        .or_else(|| state.facts.current_desktop().map(|d| d.id.clone()))
    else {
        return;
    };
    let session = state
        .facts
        .desktops
        .iter()
        .find(|d| d.id == desktop)
        .and_then(agent_beside);
    if let Some(line) = caret {
        crate::notebook::land_caret(state, (None, path.clone()), line);
    }
    let shown = crate::notebook::show_note(state, &path, tx);
    let full = crate::notebook::notebook_root(state)
        .map(|root| format!("{}/{}", root.trim_end_matches('/'), path));
    other::leave(state, which, tx);
    if !shown && let Some(full) = full {
        crate::opener::open_markdown(state, full, None, session, tx);
    }
}
