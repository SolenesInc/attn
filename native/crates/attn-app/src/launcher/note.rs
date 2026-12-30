use attn_client::layout::LeafKind;
use attn_protocol::{FsIndexMessage, FsIndexResultMessage, FsWriteMessage, FsWriteResultMessage};
use rune::{Key, KeyEvent, Tx};

use super::Other;
use crate::State;
use crate::picker::Which;

/// Where a new note goes until the user picks another folder.
pub(crate) const INBOX: &str = "writing-inbox";
const FOLDER_PREF: &str = "attn.launcher.note_folder";
/// How many existing notes the list offers under the new one.
const MATCHES: usize = 8;

pub(crate) struct Note {
    pub(crate) folder: String,
    files: Option<Vec<String>>,
    highlight: usize,
    writing: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum NoteRow {
    New { path: String, title: String },
    Existing { path: String },
}

impl Note {
    fn remembered(chosen: Option<String>) -> Note {
        Note {
            folder: chosen
                .or_else(|| crate::frame::pref_string(FOLDER_PREF))
                .filter(|f| !f.is_empty())
                .unwrap_or_else(|| INBOX.to_owned()),
            files: None,
            highlight: 0,
            writing: false,
        }
    }

    pub(crate) fn rows(&self, query: &str, attn_docs: bool) -> Vec<NoteRow> {
        let title = query.trim();
        if title.is_empty() {
            return Vec::new();
        }
        let files = self.files.as_deref().unwrap_or_default();
        let base = slug(title);
        let md_name = format!("{base}.md");
        let attndoc_name = format!("{base}.attndoc");
        let named = |f: &&String| {
            let file_name = f.rsplit('/').next();
            file_name == Some(md_name.as_str()) || file_name == Some(attndoc_name.as_str())
        };
        let mut rows: Vec<NoteRow> = files
            .iter()
            .filter(named)
            .map(|path| NoteRow::Existing { path: path.clone() })
            .collect();
        let new_name = if attn_docs { &attndoc_name } else { &md_name };
        let here = format!("{}/{new_name}", self.folder);
        let here_md = format!("{}/{md_name}", self.folder);
        if !files.contains(&here) && !(attn_docs && files.contains(&here_md)) {
            rows.push(NoteRow::New {
                path: here,
                title: title.to_owned(),
            });
        }
        let mut scored: Vec<(f64, &String)> = files
            .iter()
            .filter(|f| !named(f))
            .map(|f| (crate::opener::rank::score(f, title), f))
            .filter(|(score, _)| *score > 0.0)
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        rows.extend(
            scored
                .into_iter()
                .take(MATCHES)
                .map(|(_, path)| NoteRow::Existing { path: path.clone() }),
        );
        rows
    }

    pub(crate) fn highlighted(&self, rows: &[NoteRow]) -> Option<usize> {
        (!rows.is_empty()).then(|| self.highlight.min(rows.len() - 1))
    }

    pub(crate) fn folders(&self) -> Vec<String> {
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

pub(crate) fn slug(title: &str) -> String {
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

fn note_mut(state: &mut State, which: Which) -> Option<&mut Note> {
    match &mut state.window.launching.launcher_mut(which)?.other {
        Some(Other::Note(note)) => Some(note),
        _ => None,
    }
}

pub(crate) fn enter(state: &mut State, which: Which, tx: &mut Tx) {
    let Some(launcher) = state.window.launching.launcher_mut(which) else {
        return;
    };
    launcher.problem = None;
    if launcher.note().is_some() {
        return;
    }
    let opening = launcher.opening;
    let chosen = state.window.launching.note_folder.clone();
    if let Some(launcher) = state.window.launching.launcher_mut(which) {
        launcher.leave_steps();
        launcher.other = Some(Other::Note(Note::remembered(chosen)));
    }
    crate::picker::show_chosen(state, which, tx);
    state.ask(
        |request_id| FsIndexMessage {
            extensions: Some(vec!["md".to_owned(), "attndoc".to_owned()]),
            request_id: Some(request_id),
            ..FsIndexMessage::new()
        },
        move |state, answer, _| {
            let files = answer
                .parse::<FsIndexResultMessage>()
                .filter(|r| r.success)
                .map(|r| r.files)
                .unwrap_or_default();
            if let Some(launcher) = state
                .window
                .launching
                .launcher_mut(which)
                .filter(|l| l.opening == opening)
                && let Some(Other::Note(note)) = &mut launcher.other
            {
                note.files = Some(files);
            }
        },
        tx,
    );
}

pub(crate) fn on_key(state: &mut State, which: Which, ev: &KeyEvent, tx: &mut Tx) -> Option<bool> {
    let attn_docs = crate::attndoc::is_enabled(&state.facts);
    let launcher = state.window.launching.launcher(which)?;
    let note = launcher.note()?;
    let rows = note.rows(&launcher.query.text, attn_docs);
    let plain = !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt);
    match ev.key {
        Key::Down | Key::Up if plain && !ev.mods.shift => {
            if let Some(at) = note.highlighted(&rows) {
                let len = rows.len();
                let next = if ev.key == Key::Down {
                    (at + 1) % len
                } else {
                    (at + len - 1) % len
                };
                note_mut(state, which)?.highlight = next;
            }
            Some(true)
        }
        Key::Enter if plain => {
            let row = note.highlighted(&rows).and_then(|i| rows.get(i)).cloned();
            if let Some(row) = row {
                pick(state, which, row, tx);
            }
            Some(true)
        }
        Key::Tab if plain => {
            let folders = note.folders();
            let at = folders.iter().position(|f| *f == note.folder).unwrap_or(0);
            let next = if ev.mods.shift {
                (at + folders.len() - 1) % folders.len()
            } else {
                (at + 1) % folders.len()
            };
            let folder = folders[next].clone();
            crate::frame::set_pref_string(FOLDER_PREF, &folder);
            state.window.launching.note_folder = Some(folder.clone());
            let note = note_mut(state, which)?;
            note.folder = folder;
            note.highlight = 0;
            Some(true)
        }
        _ => None,
    }
}

pub(crate) fn edited(state: &mut State, which: Which) -> bool {
    let Some(note) = note_mut(state, which) else {
        return false;
    };
    note.highlight = 0;
    true
}

pub(crate) fn pick(state: &mut State, which: Which, row: NoteRow, tx: &mut Tx) {
    let Some(note) = note_mut(state, which).filter(|n| !n.writing) else {
        return;
    };
    let (path, title) = match row {
        NoteRow::Existing { path } => return open(state, which, path, None, tx),
        NoteRow::New { path, title } => (path, title),
    };
    note.writing = true;
    let is_attndoc = crate::attndoc::is_attndoc_path(&path);
    let content = if is_attndoc {
        initial_attndoc(&title)
    } else {
        format!("# {title}\n\n")
    };
    let written = path.clone();
    let profile = state.facts.profiles.selected.clone();
    state.ask(
        move |request_id| FsWriteMessage {
            path: written,
            content,
            profile_id: Some(profile),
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
                    open(state, which, path, None, tx)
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

fn open(state: &mut State, which: Which, path: String, caret: Option<usize>, tx: &mut Tx) {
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
    match which {
        Which::Dialog => crate::picker::close(state, tx),
        Which::Inline => {
            if let Some(launcher) = state.window.launching.launcher_mut(which) {
                launcher.other = None;
                launcher.query = rune::TextEdit::default();
            }
        }
    }
    if !shown && let Some(full) = full {
        crate::opener::open_markdown(state, full, None, session, tx);
    }
}
