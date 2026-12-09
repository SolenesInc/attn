//! What a notebook surface holds: the fullscreen notebook and each editor tile on screen read
//! one folder, show one file of it, and save that file's edits.

use std::collections::{BTreeMap, BTreeSet};

use attn_protocol::{FsEntry, NotebookEntry};
use rune::TextEdit;

use super::file_kind::FileKind;

/// Tripwire cap on per-surface back/forward note history (sized past typical multi-hour browsing sessions; ~16 KB worst-case path memory).
const HISTORY_LIMIT: usize = 200;
/// Tripwire cap on per-profile visited note paths in memory (2× the 50-row finder display cap in `finder.rs`).
const VISITED_LIMIT: usize = 100;

/// Every notebook surface of the window, and the edits of tiles that left the screen.
#[derive(Default)]
pub struct Notebook {
    pub(crate) fullscreen: Option<Surface>,
    pub(crate) tiles: BTreeMap<String, Surface>,
    /// Edits of tiles off screen, or of tiles that showed another edit, until they reach disk.
    pub(crate) shelf: Shelf,
    /// The file the fullscreen notebook showed last, which it opens again.
    pub(crate) last_path: Option<String>,
    /// Per-profile absolute paths of notes opened in this window with wall-clock ms, newest first, for finder recency.
    pub(crate) visited: BTreeMap<String, Vec<(String, i64)>>,
    /// The roots (and optional direct-child filenames) this window watches, as asked, with the root the daemon resolved.
    pub(crate) watches: BTreeMap<(String, Option<String>), Option<String>>,
    /// The connection the watches were asked on: a new one asks again.
    pub(crate) finder: Option<super::finder::Finder>,
    /// What waits for a surface's edit to reach disk: opening another file, closing, switching
    /// the root. A save that conflicts or fails drops it.
    pub(crate) after_save: BTreeMap<SurfaceId, super::io::Then>,
    /// `Arc::as_ptr` of `facts.desktops` on the last off-screen agent prune, avoiding per-tick scans.
    pub(crate) last_agents_prune_desktops: usize,
    /// Owning `(profile_id, desktop_id)` last drawn for each open tile surface.
    pub(crate) tile_owners: BTreeMap<String, (String, String)>,
    /// The editor tile whose "Editor root" list is open.
    pub(crate) root_picker: Option<String>,
    /// The window's width, which sets how far a note sits in from its pane's sides.
    pub(crate) window_w: f32,
    /// Rises with every change a view could show, for the memos that read the notebook.
    pub(crate) revision: u64,
    /// The live documents of the notes the window's editors show, and of those whose typing the
    /// daemon has yet to confirm.
    pub(crate) live: super::live_docs::LiveDocs,
    /// Each surface's agent, as the user left it.
    pub(crate) agents: BTreeMap<SurfaceId, super::agent::Agent>,
    /// Each surface's explicit Collab popover and margin-rail input state.
    pub(crate) collab: BTreeMap<SurfaceId, super::collab::CollabUi>,
    /// The line the caret lands on in each new note, by its Notebook path, until an editor
    /// shows it.
    pub(crate) landing: BTreeMap<String, usize>,
    /// Scratch buffer handed to Rune's blur-time `on_edit` callback after an inline popover closes.
    pub(crate) closed_input: TextEdit,
    /// Monotonic counter shared across editors so async `document_refine` replies never collide across files or tiles.
    pub(crate) next_local_refine: u64,
    next_write: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SurfaceId {
    Fullscreen,
    Tile(String),
}

pub(crate) struct Surface {
    /// The outpost holding this surface's file; `None` is the home machine.
    pub(crate) host: Option<String>,
    /// The folder it reads; `None` is the profile's notebook.
    pub(crate) root: Option<String>,
    /// The profile's notebook folder when the surface opened on it.
    pub(crate) notebook: Option<String>,
    /// True when hosted inside a single-file `markdown` tile.
    pub(crate) pinned: bool,
    pub(crate) history: History,
    /// How tall its save notice's actions stood as last laid out: a narrow note wraps them.
    pub(crate) notice_actions: f32,
    /// Width of the document gutter container as last laid out, for responsive `document_inset`.
    pub(crate) gutter_w: Option<f32>,
    /// Current vertical scroll offset of `key(id, "scroll")` in points (no view rebuild on scroll).
    pub(crate) scroll_y: std::rc::Rc<std::cell::Cell<f32>>,
    pub(crate) tree: Tree,
    pub(crate) doc: Doc,
    pub(crate) backlinks: Backlinks,
    pub(crate) folds: Folds,
    /// The last `Facts::file_changes` count it followed.
    pub(crate) changes: u64,
    /// The last `TileContent::revision` applied for a remote pinned tile.
    pub(crate) tile_content_rev: u64,
    /// Rises with each file it starts to open, so a late answer for another file is dropped.
    pub(crate) load: u64,
}

#[derive(Default)]
pub(crate) struct History {
    back: Vec<String>,
    forward: Vec<String>,
}

impl History {
    pub(crate) fn visit(&mut self, previous: String, next: &str) {
        if previous == next || previous.is_empty() {
            return;
        }
        if self.back.last().map(String::as_str) != Some(previous.as_str()) {
            self.back.push(previous);
            if self.back.len() > HISTORY_LIMIT {
                self.back.remove(0);
            }
        }
        self.forward.clear();
    }

    pub(crate) fn go_back(&mut self, current: Option<String>) -> Option<String> {
        let target = self.back.pop()?;
        if let Some(current) = current.filter(|c| !c.is_empty() && *c != target) {
            self.forward.push(current);
            if self.forward.len() > HISTORY_LIMIT {
                self.forward.remove(0);
            }
        }
        Some(target)
    }

    pub(crate) fn go_forward(&mut self, current: Option<String>) -> Option<String> {
        let target = self.forward.pop()?;
        if let Some(current) = current.filter(|c| !c.is_empty() && *c != target) {
            self.back.push(current);
            if self.back.len() > HISTORY_LIMIT {
                self.back.remove(0);
            }
        }
        Some(target)
    }

    pub(crate) fn back_target(&self) -> Option<&str> {
        self.back.last().map(String::as_str)
    }

    pub(crate) fn forward_target(&self) -> Option<&str> {
        self.forward.last().map(String::as_str)
    }
}

impl Notebook {
    pub(crate) fn record_visited(&mut self, profile: &str, abs_path: String, at_ms: i64) {
        if abs_path.is_empty() {
            return;
        }
        let entries = self.visited.entry(profile.to_owned()).or_default();
        entries.retain(|(p, _)| p != &abs_path);
        entries.insert(0, (abs_path, at_ms));
        entries.truncate(VISITED_LIMIT);
    }

    pub(crate) fn visited_for(&self, profile: &str) -> &[(String, i64)] {
        self.visited.get(profile).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn tile_document_title(&self, tile: &str) -> Option<&str> {
        let open = self.tiles.get(tile).filter(|s| s.pinned)?.open()?;
        match &open.draft {
            Draft::Note(editor) => editor.document_title(),
            Draft::Field(_) => None,
        }
    }

    pub(crate) fn tile_document_titles_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for id in self.tiles.keys() {
            if let Some(title) = self.tile_document_title(id) {
                id.hash(&mut h);
                title.hash(&mut h);
            }
        }
        h.finish()
    }
}

#[derive(Default)]
pub(crate) struct Tree {
    pub(crate) folders: BTreeMap<String, Listing>,
    pub(crate) expanded: BTreeSet<String>,
}

pub(crate) enum Listing {
    Loading,
    Listed(Vec<FsEntry>),
    Failed(String),
}

pub(crate) enum Doc {
    Empty,
    Loading {
        path: String,
        shown: Option<Box<Open>>,
    },
    Failed {
        path: String,
        error: String,
    },
    Binary {
        path: String,
    },
    Open(Box<Open>),
}

/// A file open for editing: a Notebook note kept by the daemon as a live document, or any other
/// file with what disk held when it was read or last saved.
#[derive(Clone)]
pub(crate) struct Open {
    pub(crate) home: Home,
    pub(crate) path: String,
    pub(crate) kind: FileKind,
    /// The live document's slot in `Notebook::live`: the daemon keeps the note, so none of what
    /// follows applies.
    pub(crate) live: Option<u64>,
    pub(crate) disk: String,
    pub(crate) hash: String,
    pub(crate) draft: Draft,
    pub(crate) save: Save,
    /// When the draft last changed, for the autosave that follows it.
    pub(crate) edited_at: Option<f64>,
}

/// The folder a file was read from, which every save of its edit goes back to.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Home {
    /// The profile's notebook, as the folder it was when the file was read.
    Notebook(Option<String>),
    Folder(String),
    /// A pinned plain markdown tile outside the home's Notebook, read and written identically
    /// via `tile_document_read` / `tile_document_write` on the home (`host: None`) or an outpost.
    Tile {
        host: Option<String>,
        root: String,
    },
}

pub(crate) fn join_posix(root: &str, path: &str) -> String {
    format!("{}/{path}", root.trim_end_matches('/'))
}

#[derive(Clone, Default)]
pub(crate) struct Save {
    /// The write in flight: its id and the text it sends.
    pub(crate) writing: Option<(u64, String)>,
    pub(crate) saved_at: Option<f64>,
    pub(crate) error: Option<String>,
    /// The file changed on disk under the edit: the hash it has now, or `None` when it is gone.
    pub(crate) conflict: Option<Option<String>>,
}

pub(crate) enum Backlinks {
    None,
    Loading,
    Listed(Vec<NotebookEntry>),
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Folds {
    /// Whether the files pane shows, once the person showed or hid it; hidden until then.
    pub(crate) tree: Option<bool>,
    pub(crate) outline_closed: bool,
    pub(crate) backlinks_closed: bool,
}

impl Surface {
    pub(crate) fn new(root: Option<String>, notebook: Option<String>, changes: u64) -> Surface {
        Surface {
            host: None,
            notebook: notebook.filter(|_| root.is_none()),
            root,
            pinned: false,
            history: History::default(),
            notice_actions: 0.0,
            gutter_w: None,
            scroll_y: std::rc::Rc::new(std::cell::Cell::new(0.0)),
            tree: Tree::default(),
            doc: Doc::Empty,
            backlinks: Backlinks::None,
            folds: Folds::default(),
            changes,
            tile_content_rev: 0,
            load: 0,
        }
    }

    pub(crate) fn open(&self) -> Option<&Open> {
        match &self.doc {
            Doc::Open(open) => Some(open),
            Doc::Loading { shown, .. } => shown.as_deref(),
            _ => None,
        }
    }

    /// Shows `open`, a note laid out at the width and gutter the page gave the note it
    /// replaces: a page whose box stays put reports no new layout for the new note.
    pub(crate) fn show(&mut self, mut open: Open) {
        if let (Some(Draft::Note(was)), Draft::Note(now)) =
            (self.open().map(|o| &o.draft), &mut open.draft)
        {
            now.width = was.width;
            now.page_width = was.page_width;
            now.gutter = was.gutter;
        }
        self.doc = Doc::Open(Box::new(open));
    }

    pub(crate) fn open_mut(&mut self) -> Option<&mut Open> {
        match &mut self.doc {
            Doc::Open(open) => Some(open),
            _ => None,
        }
    }

    pub(crate) fn path(&self) -> Option<&str> {
        match &self.doc {
            Doc::Empty => None,
            Doc::Loading { path, .. } | Doc::Failed { path, .. } | Doc::Binary { path } => {
                Some(path)
            }
            Doc::Open(open) => Some(&open.path),
        }
    }

    /// Whether it reads the profile's notebook, which alone has backlinks.
    pub(crate) fn on_notebook(&self) -> bool {
        self.host.is_none() && self.root.is_none()
    }

    /// Whether this is a pinned plain markdown tile outside the home's Notebook (home or outpost).
    pub(crate) fn is_tile_doc(&self) -> bool {
        self.pinned && !self.on_notebook()
    }
}

impl Open {
    pub(crate) fn read(
        home: Home,
        path: String,
        kind: FileKind,
        content: String,
        hash: String,
    ) -> Open {
        let draft = Draft::of(kind, &content, &path);
        Open {
            home,
            path,
            kind,
            live: None,
            draft,
            disk: content,
            hash,
            save: Save::default(),
            edited_at: None,
        }
    }

    /// A Notebook note open as live document `key`, holding `text`.
    pub(crate) fn live(home: Home, path: String, text: &str, key: u64) -> Open {
        Open {
            live: Some(key),
            ..Open::read(home, path, FileKind::Markdown, String::new(), String::new())
        }
        .with_text(text)
    }

    fn with_text(mut self, text: &str) -> Open {
        self.draft = Draft::of(self.kind, text, &self.path);
        self
    }

    /// Takes what disk now holds as both the saved text and the edit.
    pub(crate) fn reread(&mut self, content: String, hash: String) {
        self.draft.follow(&content);
        self.disk = content;
        self.hash = hash;
    }

    /// Whether the edit differs from what was last saved: never for a live note, which the
    /// daemon keeps.
    pub(crate) fn dirty(&self) -> bool {
        self.live.is_none() && self.draft.text() != self.disk
    }
}

/// An edit on its way to another window: its draft as text, since each window keeps its own
/// editor.
pub(crate) struct Handed {
    home: Home,
    path: String,
    kind: FileKind,
    disk: String,
    hash: String,
    text: String,
    save: Save,
    edited_at: Option<f64>,
}

impl Open {
    pub(crate) fn hand(self) -> Handed {
        Handed {
            text: self.draft.text(),
            home: self.home,
            path: self.path,
            kind: self.kind,
            disk: self.disk,
            hash: self.hash,
            save: self.save,
            edited_at: self.edited_at,
        }
    }
}

impl Handed {
    pub(crate) fn open(self) -> Open {
        Open {
            draft: Draft::of(self.kind, &self.text, &self.path),
            live: None,
            home: self.home,
            path: self.path,
            kind: self.kind,
            disk: self.disk,
            hash: self.hash,
            save: self.save,
            edited_at: self.edited_at,
        }
    }
}

impl Notebook {
    pub(crate) fn surface(&self, id: &SurfaceId) -> Option<&Surface> {
        match id {
            SurfaceId::Fullscreen => self.fullscreen.as_ref(),
            SurfaceId::Tile(tile) => self.tiles.get(tile),
        }
    }

    /// Every surface the window holds, the fullscreen notebook first.
    pub(crate) fn surfaces(&self) -> impl Iterator<Item = (SurfaceId, &Surface)> {
        let tiles = self
            .tiles
            .iter()
            .map(|(id, s)| (SurfaceId::Tile(id.clone()), s));
        self.fullscreen
            .iter()
            .map(|s| (SurfaceId::Fullscreen, s))
            .chain(tiles)
    }

    pub(crate) fn surface_mut(&mut self, id: &SurfaceId) -> Option<&mut Surface> {
        self.revision += 1;
        match id {
            SurfaceId::Fullscreen => self.fullscreen.as_mut(),
            SurfaceId::Tile(tile) => self.tiles.get_mut(tile),
        }
    }

    pub(crate) fn next_write(&mut self) -> u64 {
        self.next_write += 1;
        self.next_write
    }
}

/// The edits waiting for their tile, each in a place of its own: putting an edit on the shelf
/// never replaces another, so two edits of one tile both wait until each reaches disk or the
/// person settles it.
#[derive(Default)]
pub(crate) struct Shelf {
    edits: Vec<Shelved>,
    next: u64,
}

pub(crate) struct Shelved {
    id: u64,
    tile: String,
    host: Option<String>,
    root: Option<String>,
    open: Open,
}

impl Shelved {
    pub(crate) fn into_parts(self) -> (String, Option<String>, Option<String>, Open) {
        (self.tile, self.host, self.root, self.open)
    }

    fn of(&self, tile: &str, host: Option<&str>, root: Option<&str>) -> bool {
        self.tile == tile && self.host.as_deref() == host && self.root.as_deref() == root
    }
}

impl Shelf {
    /// Puts the edit of tile `tile`, reading `(host, root)`, beside any other edit waiting there.
    pub(crate) fn put(
        &mut self,
        tile: String,
        host: Option<String>,
        root: Option<String>,
        open: Open,
    ) -> u64 {
        self.next += 1;
        let id = self.next;
        self.edits.push(Shelved {
            id,
            tile,
            host,
            root,
            open,
        });
        id
    }

    pub(crate) fn get(&self, id: u64) -> Option<&Open> {
        self.edits.iter().find(|e| e.id == id).map(|e| &e.open)
    }

    pub(crate) fn get_mut(&mut self, id: u64) -> Option<&mut Open> {
        self.edits
            .iter_mut()
            .find(|e| e.id == id)
            .map(|e| &mut e.open)
    }

    pub(crate) fn remove(&mut self, id: u64) -> Option<Shelved> {
        let at = self.edits.iter().position(|e| e.id == id)?;
        Some(self.edits.remove(at))
    }

    /// The edit the tile showed last when it left the screen, taken off the shelf. When
    /// `pinned_path` is given, only an edit of that exact file matches.
    pub(crate) fn take_newest(
        &mut self,
        tile: &str,
        host: Option<&str>,
        root: Option<&str>,
        pinned_path: Option<&str>,
    ) -> Option<Open> {
        let at = self.edits.iter().rposition(|e| {
            e.of(tile, host, root) && pinned_path.is_none_or(|p| e.open.path == p)
        })?;
        Some(self.edits.remove(at).open)
    }

    /// The oldest edit of the tile with no save in flight, which waits for the person, taken
    /// off the shelf. When `pinned_path` is given, only an edit of that exact file matches.
    pub(crate) fn take_settled(
        &mut self,
        tile: &str,
        host: Option<&str>,
        root: Option<&str>,
        pinned_path: Option<&str>,
    ) -> Option<Open> {
        let at = self.edits.iter().position(|e| {
            e.of(tile, host, root)
                && pinned_path.is_none_or(|p| e.open.path == p)
                && e.open.save.writing.is_none()
        })?;
        Some(self.edits.remove(at).open)
    }

    /// The edits with no save in flight.
    pub(crate) fn settled(&self) -> Vec<u64> {
        self.edits
            .iter()
            .filter(|e| e.open.save.writing.is_none())
            .map(|e| e.id)
            .collect()
    }

    /// The edit whose save in flight is write `write_id`.
    pub(crate) fn writing(&self, write_id: u64) -> Option<u64> {
        self.edits
            .iter()
            .find(|e| {
                e.open
                    .save
                    .writing
                    .as_ref()
                    .is_some_and(|(id, _)| *id == write_id)
            })
            .map(|e| e.id)
    }
}

/// The edit of an open file: a note in the markdown editor, any other text in a plain field.
#[derive(Clone)]
pub(crate) enum Draft {
    Field(Box<TextEdit>),
    Note(Box<super::editor::Editor>),
}

impl Draft {
    pub(crate) fn of(kind: FileKind, content: &str, path: &str) -> Draft {
        match kind {
            FileKind::Markdown => Draft::Note(Box::new(
                super::editor::Editor::new(content).in_folder(super::links::note_dir(path)),
            )),
            _ => Draft::Field(Box::new(TextEdit::new(content))),
        }
    }

    pub(crate) fn text(&self) -> String {
        match self {
            Draft::Field(edit) => edit.text.clone(),
            Draft::Note(editor) => editor.text(),
        }
    }

    /// Takes `content` from disk, keeping the caret on its text in a note.
    pub(crate) fn follow(&mut self, content: &str) {
        match self {
            Draft::Field(edit) => **edit = TextEdit::new(content),
            Draft::Note(editor) => {
                editor.doc.follow(content);
                editor.refresh();
            }
        }
    }
}
