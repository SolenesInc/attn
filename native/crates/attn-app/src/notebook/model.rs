use std::collections::{BTreeMap, BTreeSet};

use attn_protocol::{FsEntry, NotebookEntry};
use rune::TextEdit;

use super::file_kind::FileKind;

/// Tripwire cap on per-surface back/forward note history (sized past typical multi-hour browsing sessions; ~16 KB worst-case path memory).
const HISTORY_LIMIT: usize = 200;
const VISITED_LIMIT: usize = 2 * super::finder::LIMIT;

#[derive(Default)]
pub struct Notebook {
    pub(crate) fullscreen: Option<Surface>,
    pub(crate) tiles: BTreeMap<String, Surface>,
    pub(crate) entering: BTreeMap<String, Option<usize>>,
    pub(crate) text_beside: Option<String>,
    pub(crate) shelf: Shelf,
    pub(crate) visited: BTreeMap<String, Vec<(String, i64)>>,
    pub(crate) watches: BTreeMap<(String, Option<String>), Option<String>>,
    pub(crate) finder: Option<super::finder::Finder>,
    pub(crate) after_save: BTreeMap<SurfaceId, super::io::Then>,
    pub(crate) last_agents_prune_desktops: usize,
    pub(crate) root_picker: Option<String>,
    pub(crate) window_w: f32,
    pub(crate) revision: u64,
    /// Whether a screen reader listens, as the view being built was told.
    pub(crate) read_aloud: std::cell::Cell<bool>,
    pub(crate) live: super::live_docs::LiveDocs,
    pub(crate) block_docs: super::block_docs::BlockDocs,
    pub(crate) agents: BTreeMap<SurfaceId, super::agent::Agent>,
    pub(crate) collab: BTreeMap<SurfaceId, super::collab::CollabUi>,
    pub(crate) aside: BTreeMap<(super::aside::Owner, String), super::aside::Aside>,
    pub(crate) closed_input: TextEdit,
    pub(crate) next_local_refine: u64,
    next_write: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SurfaceId {
    Fullscreen,
    Tile(String),
}

pub(crate) struct Surface {
    pub(crate) host: Option<String>,
    pub(crate) root: Option<String>,
    pub(crate) notebook: Option<String>,
    pub(crate) pinned: bool,
    pub(crate) history: History,
    pub(crate) gutter_w: Option<f32>,
    pub(crate) scroll_y: std::rc::Rc<std::cell::Cell<f32>>,
    pub(crate) tree: Tree,
    pub(crate) doc: Doc,
    pub(crate) edition: u64,
    pub(crate) returning: Option<super::aside::Aside>,
    pub(crate) backlinks: Backlinks,
    pub(crate) folds: Folds,
    pub(crate) changes: u64,
    pub(crate) tile_content_rev: u64,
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
            Draft::AttnDoc(editor) => editor.document_title(),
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

#[derive(Clone)]
pub(crate) struct Open {
    pub(crate) home: Home,
    pub(crate) path: String,
    pub(crate) kind: FileKind,
    pub(crate) live: Option<u64>,
    pub(crate) block_ot: bool,
    pub(crate) clean_rev: u64,
    pub(crate) disk: String,
    pub(crate) hash: String,
    pub(crate) draft: Draft,
    pub(crate) attndoc: Option<crate::attndoc::ParseOutcome>,
    pub(crate) sync_conflict: bool,
    pub(crate) action_error: Option<String>,
    pub(crate) action_busy: bool,
    pub(crate) save: Save,
    pub(crate) edited_at: Option<f64>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Home {
    pub(crate) profile: String,
    pub(crate) site: Site,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Site {
    Notebook(Option<String>),
    Folder(String),
    Tile { host: Option<String>, root: String },
}

impl Home {
    pub(crate) fn holds_copy(&self, path: &str) -> bool {
        match &self.site {
            Site::Folder(root) | Site::Tile { root, .. } => {
                crate::files::brought_name(&join_posix(root, path)).is_some()
            }
            Site::Notebook(_) => false,
        }
    }
}

pub(crate) fn join_posix(root: &str, path: &str) -> String {
    format!("{}/{path}", root.trim_end_matches('/'))
}

#[derive(Clone, Default)]
pub(crate) struct Save {
    pub(crate) writing: Option<(u64, String)>,
    pub(crate) saved_at: Option<f64>,
    pub(crate) error: Option<String>,
    pub(crate) conflict: Option<Option<String>>,
}

pub(crate) enum Backlinks {
    None,
    Loading,
    Listed(Vec<NotebookEntry>),
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Folds {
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
            gutter_w: None,
            scroll_y: std::rc::Rc::new(std::cell::Cell::new(0.0)),
            tree: Tree::default(),
            doc: Doc::Empty,
            edition: 0,
            returning: None,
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

    pub(crate) fn show(&mut self, mut open: Open) {
        if let (Some(Draft::Note(was)), Draft::Note(now)) =
            (self.open().map(|o| &o.draft), &mut open.draft)
        {
            now.width = was.width;
            now.page_width = was.page_width;
            now.gutter = was.gutter;
        }
        self.doc = Doc::Open(Box::new(open));
        self.edition += 1;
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

    pub(crate) fn on_notebook(&self) -> bool {
        self.host.is_none() && self.root.is_none()
    }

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
        let draft = Draft::of(kind, &content, &path).read_only(home.holds_copy(&path));
        let (clean_rev, disk) = match &draft {
            Draft::AttnDoc(ed) => (ed.edit_rev, ed.to_canonical_json()),
            Draft::Field(_) | Draft::Note(_) => (0, content.clone()),
        };
        let attndoc = (kind == FileKind::AttnDoc).then(|| crate::attndoc::parse_tolerant(&content));
        let sync_conflict = matches!(
            &attndoc,
            Some(crate::attndoc::ParseOutcome::Parsed { doc, .. }) if doc.has_sync_conflict()
        );
        Open {
            home,
            path,
            kind,
            live: None,
            block_ot: false,
            clean_rev,
            draft,
            attndoc,
            sync_conflict,
            action_error: None,
            action_busy: false,
            disk,
            hash,
            save: Save::default(),
            edited_at: None,
        }
    }

    pub(crate) fn live(home: Home, path: String, text: &str, key: u64) -> Open {
        Open {
            live: Some(key),
            ..Open::read(home, path, FileKind::Markdown, String::new(), String::new())
        }
        .with_text(text)
    }

    pub(crate) fn is_copy(&self) -> bool {
        self.home.holds_copy(&self.path)
    }

    fn with_text(mut self, text: &str) -> Open {
        self.draft = Draft::of(self.kind, text, &self.path).read_only(self.is_copy());
        if let Draft::AttnDoc(ed) = &self.draft {
            self.clean_rev = ed.edit_rev;
        }
        self.refresh_attndoc();
        self
    }

    pub(crate) fn reread(&mut self, content: String, hash: String) {
        self.draft.follow(&content);
        if self.kind == FileKind::AttnDoc {
            let parsed = crate::attndoc::parse_tolerant(&content);
            self.sync_conflict = matches!(
                &parsed,
                crate::attndoc::ParseOutcome::Parsed { doc, .. } if doc.has_sync_conflict()
            );
            self.attndoc = Some(parsed);
        }
        match &self.draft {
            Draft::AttnDoc(ed) => {
                self.clean_rev = ed.edit_rev;
                self.disk = ed.to_canonical_json();
            }
            Draft::Field(_) | Draft::Note(_) => {
                self.clean_rev = 0;
                self.disk = content;
            }
        }
        self.hash = hash;
    }

    pub(crate) fn refresh_attndoc(&mut self) {
        if self.kind != FileKind::AttnDoc {
            self.attndoc = None;
            return;
        }
        if matches!(self.draft, Draft::Field(_)) {
            self.attndoc = Some(crate::attndoc::parse_tolerant(&self.draft.text()));
        }
    }

    pub(crate) fn has_sync_conflict(&self) -> bool {
        match &self.draft {
            Draft::AttnDoc(ed) => ed.doc.has_sync_conflict(),
            Draft::Field(_) | Draft::Note(_) => self.sync_conflict,
        }
    }

    pub(crate) fn unsaved(&self) -> bool {
        self.dirty() || self.save.writing.is_some() || self.save.conflict.is_some()
    }

    pub(crate) fn dirty(&self) -> bool {
        if self.live.is_some() || self.block_ot {
            return false;
        }
        match &self.draft {
            Draft::AttnDoc(ed) => ed.edit_rev != self.clean_rev,
            Draft::Field(_) | Draft::Note(_) => self.draft.text() != self.disk,
        }
    }
}

pub(crate) struct Handed {
    home: Home,
    path: String,
    kind: FileKind,
    disk: String,
    hash: String,
    text: String,
    was_dirty: bool,
    save: Save,
    edited_at: Option<f64>,
}

impl Open {
    pub(crate) fn hand(self) -> Handed {
        let was_dirty = self.dirty();
        Handed {
            text: self.draft.text(),
            home: self.home,
            path: self.path,
            kind: self.kind,
            disk: self.disk,
            hash: self.hash,
            was_dirty,
            save: self.save,
            edited_at: self.edited_at,
        }
    }
}

impl Handed {
    pub(crate) fn open(self) -> Open {
        let attndoc =
            (self.kind == FileKind::AttnDoc).then(|| crate::attndoc::parse_tolerant(&self.text));
        let draft = Draft::of(self.kind, &self.text, &self.path)
            .read_only(self.home.holds_copy(&self.path));
        let clean_rev = match &draft {
            Draft::AttnDoc(ed) => {
                if self.was_dirty {
                    u64::MAX
                } else {
                    ed.edit_rev
                }
            }
            Draft::Field(_) | Draft::Note(_) => 0,
        };
        let sync_conflict = matches!(
            &attndoc,
            Some(crate::attndoc::ParseOutcome::Parsed { doc, .. }) if doc.has_sync_conflict()
        );
        Open {
            draft,
            attndoc,
            sync_conflict,
            action_error: None,
            action_busy: false,
            live: None,
            block_ot: false,
            clean_rev,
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

#[derive(Default)]
pub(crate) struct Shelf {
    edits: Vec<Shelved>,
    next: u64,
}

impl Shelf {
    pub(crate) fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }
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

    pub(crate) fn rename(&mut self, from: &str, to: &str) {
        for shelved in self.edits.iter_mut().filter(|e| e.tile == from) {
            to.clone_into(&mut shelved.tile);
        }
    }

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

    pub(crate) fn settled(&self) -> Vec<u64> {
        self.edits
            .iter()
            .filter(|e| e.open.save.writing.is_none())
            .map(|e| e.id)
            .collect()
    }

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

#[derive(Clone)]
pub(crate) enum Draft {
    Field(Box<TextEdit>),
    Note(Box<super::editor::Editor>),
    AttnDoc(Box<crate::attndoc::editor::AttnDocEditor>),
}

impl Draft {
    pub(crate) fn of(kind: FileKind, content: &str, path: &str) -> Draft {
        match kind {
            FileKind::Markdown => Draft::Note(Box::new(
                super::editor::Editor::new(content).in_folder(super::links::note_dir(path)),
            )),
            FileKind::AttnDoc => match crate::attndoc::parse_tolerant(content) {
                crate::attndoc::ParseOutcome::Parsed { doc, .. } => Draft::AttnDoc(Box::new(
                    crate::attndoc::editor::AttnDocEditor::from_doc(doc),
                )),
                crate::attndoc::ParseOutcome::RawFallback { .. } => {
                    Draft::Field(Box::new(TextEdit::new(content)))
                }
            },
            _ => Draft::Field(Box::new(TextEdit::new(content))),
        }
    }

    fn read_only(mut self, read_only: bool) -> Draft {
        match &mut self {
            Draft::Note(editor) => editor.doc.read_only = read_only,
            Draft::AttnDoc(editor) => editor.read_only = read_only,
            Draft::Field(_) => {}
        }
        self
    }

    pub(crate) fn text(&self) -> String {
        match self {
            Draft::Field(edit) => edit.text.clone(),
            Draft::Note(editor) => editor.text(),
            Draft::AttnDoc(editor) => editor.to_canonical_json(),
        }
    }

    pub(crate) fn follow(&mut self, content: &str) {
        match self {
            Draft::Field(edit) => **edit = TextEdit::new(content),
            Draft::Note(editor) => {
                editor.doc.follow(content);
                editor.refresh();
            }
            Draft::AttnDoc(editor) => match crate::attndoc::parse_tolerant(content) {
                crate::attndoc::ParseOutcome::Parsed { doc, .. } => editor.follow_doc(doc),
                crate::attndoc::ParseOutcome::RawFallback { .. } => {
                    *self = Draft::Field(Box::new(TextEdit::new(content)));
                }
            },
        }
    }
}
