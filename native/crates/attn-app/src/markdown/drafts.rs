use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use attn_client::{Connection, Desktop, Facts};
use attn_protocol::{
    MarkdownAnnotation, MarkdownAnnotationsGetMessage, MarkdownAnnotationsGetResultMessage,
    MarkdownAnnotationsSaveMessage, MarkdownAnnotationsSaveResultMessage,
    MarkdownAnnotationsSubmitMessage, MarkdownAnnotationsSubmitResultMessage,
};
use rune::Tx;

use super::anchoring::Resolved;
use super::marks;
use super::passages::Passages;
use crate::State;
use crate::garden::plan_editor::{self, OpenPlan};

/// How long a change waits for the next before the draft is saved.
const SAVE_PAUSE: f64 = 0.5;
/// How long a failed read or save waits before it is tried again.
const READ_RETRY: f64 = 2.0;
const SAVE_RETRY: f64 = 5.0;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Source {
    File { path: String, host: Option<String> },
    Seed(String),
}

impl Source {
    pub(crate) fn uri(&self) -> String {
        match self {
            Source::File { path, host: None } => format!("attn://file/{}", encode(path)),
            Source::File {
                path,
                host: Some(host),
            } => format!("attn://file/{}?host={}", encode(path), encode(host)),
            Source::Seed(id) => format!("attn://seed/{}", encode(id)),
        }
    }

    fn fields(&self) -> (String, Option<String>, Option<String>, Option<String>) {
        match self {
            Source::File { path, host } => ("file".into(), Some(path.clone()), host.clone(), None),
            Source::Seed(id) => ("seed".into(), None, None, Some(id.clone())),
        }
    }
}

fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum To {
    Session(String),
    Seed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Sent {
    Sending,
    Done {
        noted: bool,
        kept: usize,
        until: f64,
    },
    Warning(String),
    Skipped,
    Failed(String),
}

pub(crate) struct Draft {
    pub(crate) source: Source,
    pub(crate) marks: Vec<MarkdownAnnotation>,
    pub(crate) revision: u64,
    published_revision: u64,
    synced_shared_rev: u64,
    synced: Vec<MarkdownAnnotation>,
    generation: i64,
    pub(crate) hydrated: bool,
    reading: bool,
    saving: bool,
    read_due: Option<f64>,
    save_due: Option<f64>,
    pub(crate) orphans: Vec<String>,
    pub(crate) passages: Option<(u64, Arc<Passages>)>,
    pub(crate) painted: Vec<Painted>,
    unplaced: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Painted {
    pub(crate) id: String,
    pub(crate) deletion: bool,
    pub(crate) source: Vec<Range<usize>>,
}

#[derive(Default)]
pub struct Drafts {
    drafts: HashMap<String, Draft>,
    pub(crate) revision: u64,
    shared_rev: u64,
    seed_tiles: SeedTiles,
}

impl Drafts {
    pub(crate) fn reset_shared_rev(&mut self) {
        self.shared_rev = 0;
    }
}

#[derive(Default)]
struct SeedTiles {
    of: Arc<Vec<Desktop>>,
    ids: Vec<String>,
}

impl SeedTiles {
    fn follow(&mut self, desktops: &Arc<Vec<Desktop>>) -> &[String] {
        if !Arc::ptr_eq(&self.of, desktops) {
            self.of = desktops.clone();
            self.ids.clear();
            for leaf in desktops.iter().flat_map(|d| d.leaves()) {
                if let Some(("seed", id)) = leaf.tile()
                    && !id.is_empty()
                    && !self.ids.iter().any(|seen| seen == id)
                {
                    self.ids.push(id.to_owned());
                }
            }
        }
        &self.ids
    }
}

impl Drafts {
    pub(crate) fn is_idle(&self) -> bool {
        self.drafts.is_empty()
    }

    pub(crate) fn get(&self, uri: &str) -> Option<&Draft> {
        self.drafts.get(uri)
    }

    pub(crate) fn get_mut(&mut self, uri: &str) -> Option<&mut Draft> {
        self.revision += 1;
        self.drafts.get_mut(uri)
    }

    pub(crate) fn remove(&mut self, id: &str, now: f64) -> bool {
        for draft in self.drafts.values_mut() {
            let before = draft.marks.len();
            draft.marks.retain(|m| m.id != id);
            if draft.marks.len() != before {
                draft.changed(now);
                self.revision += 1;
                return true;
            }
        }
        false
    }
}

impl Draft {
    fn new(source: Source) -> Draft {
        Draft {
            source,
            marks: Vec::new(),
            revision: 0,
            published_revision: 0,
            synced_shared_rev: 0,
            synced: Vec::new(),
            generation: 0,
            hydrated: false,
            reading: false,
            saving: false,
            read_due: Some(0.0),
            save_due: None,
            orphans: Vec::new(),
            passages: None,
            painted: Vec::new(),
            unplaced: true,
        }
    }

    fn adopt(&mut self, annotations: Vec<MarkdownAnnotation>, generation: i64) -> bool {
        if generation < self.generation {
            return false;
        }
        let draft = marks::kept(annotations);
        self.unplaced = true;
        self.revision += 1;
        self.marks = marks::rebase(&self.marks, &self.synced, draft.clone());
        self.synced = draft;
        self.generation = generation;
        let (upserts, removed) = marks::unsaved(&self.marks, &self.synced);
        !upserts.is_empty() || !removed.is_empty()
    }

    pub(crate) fn changed(&mut self, now: f64) {
        self.unplaced = true;
        self.revision += 1;
        self.save_due = Some(now + SAVE_PAUSE);
    }

    fn place(&mut self, now: f64) {
        let Some((_, passages)) = self.passages.clone() else {
            return;
        };
        self.unplaced = false;
        let (mut painted, mut orphans, mut moved) = (Vec::new(), Vec::new(), false);
        for mark in &mut self.marks {
            let Some(anchor) = mark.anchor.as_ref().filter(|a| a.file.is_none()) else {
                continue;
            };
            let found = match passages.blocks.resolve(anchor) {
                Resolved::Exact(found) => found,
                Resolved::Moved(found, to) => {
                    mark.anchor = Some(*to);
                    moved = true;
                    found
                }
                Resolved::Orphan => {
                    orphans.push(mark.id.clone());
                    continue;
                }
            };
            painted.push(Painted {
                id: mark.id.clone(),
                deletion: mark.r#type == "deletion",
                source: passages.source(found),
            });
        }
        (self.painted, self.orphans) = (painted, orphans);
        if moved {
            self.save_due = Some(now + SAVE_PAUSE);
        }
    }
}

pub(crate) fn publish_dirty(state: &mut State) {
    let sender = state.window.tile.as_ref().map(|t| t.key().to_owned());
    let dirty: Vec<(String, crate::app_store::SharedDraftEntry)> = state
        .drafts
        .drafts
        .iter_mut()
        .filter(|(_, d)| d.hydrated && d.revision != d.published_revision)
        .map(|(uri, d)| {
            d.published_revision = d.revision;
            (
                uri.clone(),
                crate::app_store::SharedDraftEntry {
                    marks: d.marks.clone(),
                    synced: d.synced.clone(),
                    generation: d.generation,
                    hydrated: d.hydrated,
                    revision: 0,
                },
            )
        })
        .collect();
    let profile = state.facts.profiles.selected.clone();
    for (uri, entry) in dirty {
        let rev = state
            .shared
            .publish_draft(&profile, uri.clone(), entry, sender.as_deref());
        if let Some(draft) = state.drafts.drafts.get_mut(&uri) {
            draft.synced_shared_rev = rev;
        }
    }
}

pub(crate) fn sync_shared(state: &mut State, now: f64) -> bool {
    let profile = state.facts.profiles.selected.clone();
    let (rev, entries) = {
        let shared = state.shared.drafts.lock().unwrap();
        if shared.revision == state.drafts.shared_rev {
            return false;
        }
        if shared.profile != profile {
            return false;
        }
        (shared.revision, shared.by_uri.clone())
    };
    state.drafts.shared_rev = rev;
    let mut changed = false;
    for (uri, entry) in entries {
        if let Some(draft) = state.drafts.drafts.get_mut(&uri)
            && entry.revision > draft.synced_shared_rev
        {
            draft.marks = entry.marks;
            draft.synced = entry.synced;
            draft.generation = draft.generation.max(entry.generation);
            draft.hydrated |= entry.hydrated;
            draft.synced_shared_rev = entry.revision;
            draft.revision += 1;
            draft.published_revision = draft.revision;
            draft.unplaced = true;
            if draft.passages.is_some() {
                draft.place(now);
            }
            changed = true;
        }
    }
    if changed {
        state.drafts.revision += 1;
    }
    changed
}

pub(crate) fn follow(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    if state.facts.connection != Connection::Connected {
        return false;
    }
    let profile = state.facts.profiles.selected.clone();
    if state.window.tile.is_none() {
        state.shared.sync_drafts_profile(&profile);
    }
    let notebook_files = crate::notebook::open_markdown_paths(state);
    let shared = state.shared.clone();
    let seeds = state.drafts.seed_tiles.follow(&state.facts.desktops);
    let shown = shown(
        &state.facts,
        &state.window.garden,
        &state.window.profile.garden,
        seeds,
        &notebook_files,
    );
    let drafts = &mut state.drafts;
    let before = drafts.drafts.len();
    drafts.drafts.retain(|uri, d| {
        d.save_due.is_some() || d.saving || d.reading || shown.iter().any(|(s, _)| s.uri() == *uri)
    });
    let pruned = drafts.drafts.len() != before;
    let mut changed = pruned;
    let mut reread = Vec::new();
    for (source, document) in shown {
        let uri = source.uri();
        let draft = drafts.drafts.entry(uri.clone()).or_insert_with(|| {
            changed = true;
            let mut created = Draft::new(source);
            let existing = {
                let shared = shared.drafts.lock().unwrap();
                (shared.profile == profile)
                    .then(|| shared.by_uri.get(&uri).cloned())
                    .flatten()
            };
            if let Some(entry) = existing {
                created.marks = entry.marks;
                created.synced = entry.synced;
                created.generation = entry.generation;
                created.hydrated = entry.hydrated;
                created.synced_shared_rev = entry.revision;
                if entry.hydrated {
                    created.read_due = None;
                }
            }
            created
        });
        if document.generation.is_some_and(|g| g > draft.generation)
            && !draft.reading
            && draft.hydrated
        {
            draft.read_due = Some(now);
        }
        if let Some(text) = document.text
            && draft
                .passages
                .as_ref()
                .is_none_or(|(revision, _)| *revision != document.revision)
        {
            let open = document.open.map(|open| open.markdown(text));
            let text = open.as_deref().unwrap_or(text);
            let passages = Arc::new(Passages::read(text, &super::read_as(text)));
            changed = true;
            draft.passages = Some((document.revision, passages.clone()));
            reread.push((uri, passages));
            draft.unplaced = true;
        }
        if draft.unplaced && draft.hydrated && draft.passages.is_some() {
            draft.place(now);
            changed = true;
        }
    }
    for (uri, passages) in reread {
        changed |= state.readings.reread(&uri, &passages);
    }
    publish_dirty(state);
    if state.window.tile.is_none() && pruned {
        let kept: std::collections::HashSet<String> = state.drafts.drafts.keys().cloned().collect();
        state.shared.retain_drafts(&profile, &kept);
    }
    let due: Vec<(String, bool)> = state
        .drafts
        .drafts
        .iter()
        .flat_map(|(uri, d)| {
            let read =
                (!d.reading && d.read_due.is_some_and(|at| at <= now)).then(|| (uri.clone(), true));
            let save = (d.hydrated && !d.saving && d.save_due.is_some_and(|at| at <= now))
                .then(|| (uri.clone(), false));
            read.into_iter().chain(save)
        })
        .collect();
    for (uri, read) in due {
        if read {
            fetch(state, &uri, |_, _, _| {}, tx)
        } else {
            save(state, &uri, false, tx)
        }
    }
    if changed {
        state.drafts.revision += 1;
    }
    let wake = state
        .drafts
        .drafts
        .values()
        .flat_map(|d| {
            let read = (!d.reading).then_some(d.read_due).flatten();
            let save = (d.hydrated && !d.saving).then_some(d.save_due).flatten();
            read.into_iter().chain(save)
        })
        .fold(f64::INFINITY, f64::min);
    if wake.is_finite() {
        tx.wake_at(wake);
    }
    changed
}

struct Shown<'a> {
    text: Option<&'a str>,
    open: Option<OpenPlan<'a>>,
    revision: u64,
    generation: Option<i64>,
}

fn shown<'a>(
    facts: &'a Facts,
    garden: &'a crate::garden::Garden,
    profile_garden: &'a crate::garden::ProfileState,
    seeds: &[String],
    notebook_files: &[(String, Option<String>)],
) -> Vec<(Source, Shown<'a>)> {
    let files = facts
        .tile_contents
        .tiles
        .values()
        .filter(|c| c.message.tile_kind == "markdown" && !c.message.path.is_empty())
        .map(|c| {
            let readable = c.message.error.as_deref().is_none_or(str::is_empty);
            (
                Source::File {
                    path: c.message.path.clone(),
                    host: c.message.host.clone().filter(|h| !h.is_empty()),
                },
                Shown {
                    text: readable.then_some(c.message.content.as_str()),
                    open: None,
                    revision: c.revision,
                    generation: c.message.annotations_generation,
                },
            )
        });
    let seeds = seeds.iter().map(|id| {
        let seed = crate::garden::shown_seed(
            profile_garden,
            facts.garden.of(&facts.profiles.selected),
            id,
        );
        let open = seed
            .filter(|seed| plan_editor::active_for(facts, seed))
            .and_then(|_| garden.plan_editors.open_in_tile(id));
        let rev = seed.map_or(0, |s| s.rev as u64);
        (
            Source::Seed(id.clone()),
            Shown {
                text: seed.map(|s| s.body.as_str()),
                open,
                revision: open.map_or(rev, |open| {
                    let mut h = std::hash::DefaultHasher::new();
                    std::hash::Hash::hash(&(rev, open.version), &mut h);
                    std::hash::Hasher::finish(&h)
                }),
                generation: None,
            },
        )
    });
    let notes = notebook_files.iter().map(|(path, host)| {
        (
            Source::File {
                path: path.clone(),
                host: host.clone(),
            },
            Shown {
                text: None,
                open: None,
                revision: 0,
                generation: None,
            },
        )
    });
    let mut out: Vec<(Source, Shown<'a>)> = Vec::new();
    for (source, document) in files.chain(seeds).chain(notes) {
        if !out.iter().any(|(s, _)| *s == source) {
            out.push((source, document));
        }
    }
    out
}

fn fetch(
    state: &mut State,
    uri: &str,
    then: impl FnOnce(&mut State, bool, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    let Some(draft) = state.drafts.drafts.get_mut(uri) else {
        return;
    };
    draft.reading = true;
    draft.read_due = None;
    let (source_kind, path, host, seed_id) = draft.source.fields();
    let document_uri = uri.to_owned();
    let uri = uri.to_owned();
    state.ask(
        move |request_id| MarkdownAnnotationsGetMessage {
            request_id,
            document_uri,
            source_kind,
            path,
            host,
            seed_id,
            ..MarkdownAnnotationsGetMessage::new()
        },
        move |state, answer, tx| {
            let now = tx.clock();
            let Some(draft) = state.drafts.get_mut(&uri) else {
                return;
            };
            draft.reading = false;
            let read = answer
                .parse::<MarkdownAnnotationsGetResultMessage>()
                .filter(|r| r.success);
            let hydrated = read.is_some();
            match read {
                Some(read) => {
                    draft.hydrated = true;
                    if draft.adopt(read.annotations, read.generation) {
                        draft.changed(now);
                    }
                }
                None => draft.read_due = Some(now + READ_RETRY),
            }
            tx.wake_at(now);
            publish_dirty(state);
            then(state, hydrated, tx);
        },
        tx,
    );
}

fn save(state: &mut State, uri: &str, now: bool, tx: &mut Tx) {
    let Some(draft) = state
        .drafts
        .drafts
        .get_mut(uri)
        .filter(|d| d.hydrated && (now || !d.saving))
    else {
        return;
    };
    draft.save_due = None;
    let (upserts, removed_ids) = marks::unsaved(&draft.marks, &draft.synced);
    if upserts.is_empty() && removed_ids.is_empty() {
        return;
    }
    draft.saving = true;
    let (source_kind, path, host, seed_id) = draft.source.fields();
    let (document_uri, uri) = (uri.to_owned(), uri.to_owned());
    state.ask(
        move |request_id| MarkdownAnnotationsSaveMessage {
            request_id,
            document_uri,
            source_kind,
            path,
            host,
            seed_id,
            upserts,
            removed_ids,
            ..MarkdownAnnotationsSaveMessage::new()
        },
        move |state, answer, tx| {
            let now = tx.clock();
            let Some(draft) = state.drafts.get_mut(&uri) else {
                return;
            };
            draft.saving = false;
            match answer
                .parse::<MarkdownAnnotationsSaveResultMessage>()
                .filter(|r| r.success)
            {
                Some(saved) => {
                    if draft.adopt(saved.annotations, saved.generation) && draft.save_due.is_none()
                    {
                        draft.changed(now);
                    }
                }
                None => draft.save_due = Some(now + SAVE_RETRY),
            }
            publish_dirty(state);
            tx.wake_at(now);
        },
        tx,
    );
}

pub(crate) fn save_now(state: &mut State, uri: &str, tx: &mut Tx) {
    save(state, uri, true, tx);
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Review {
    pub(crate) only_ids: Option<Vec<String>>,
    pub(crate) verdict: Option<String>,
    pub(crate) moved: Vec<String>,
}

pub(crate) fn add_mark<F>(
    state: &mut State,
    source: Source,
    mark: MarkdownAnnotation,
    done: F,
    tx: &mut Tx,
) where
    F: FnOnce(&mut State, Result<(), String>, &mut Tx) + 'static,
{
    let uri = source.uri();
    let existed = state.drafts.drafts.contains_key(&uri);
    let (hydrated, waiting_retry) = {
        let draft = state
            .drafts
            .drafts
            .entry(uri.clone())
            .or_insert_with(|| Draft::new(source));
        (draft.hydrated, existed && draft.read_due.is_some())
    };
    let asked = uri.clone();
    let put = move |state: &mut State, save_immediately: bool, done: F, tx: &mut Tx| {
        let now = tx.clock();
        let Some(draft) = state.drafts.get_mut(&uri) else {
            return done(state, Err("The note's annotations went away".into()), tx);
        };
        draft.marks.push(mark);
        draft.changed(now);
        state.drafts.revision += 1;
        publish_dirty(state);
        if save_immediately {
            save_now(state, &uri, tx);
        }
        done(state, Ok(()), tx);
    };
    if hydrated {
        return put(state, true, done, tx);
    }
    if waiting_retry {
        return put(state, false, done, tx);
    }
    fetch(
        state,
        &asked,
        move |state, read, tx| match read {
            true => put(state, true, done, tx),
            false => done(
                state,
                Err("Could not read the note's annotations — try again".into()),
                tx,
            ),
        },
        tx,
    );
}

pub(crate) fn submit_review(
    state: &mut State,
    uri: &str,
    to: To,
    review: Review,
    done: impl FnOnce(&mut State, Sent, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    let Some(draft) = state.drafts.drafts.get(uri) else {
        return;
    };
    if !draft.hydrated {
        done(
            state,
            Sent::Failed("Annotations are still syncing — try again in a moment".into()),
            tx,
        );
        return;
    }
    save(state, uri, true, tx);
    let draft = &state.drafts.drafts[uri];
    let (source_kind, path, host, seed_id) = draft.source.fields();
    let orphaned_ids = Some(
        draft
            .orphans
            .iter()
            .chain(&review.moved)
            .cloned()
            .collect::<Vec<_>>(),
    )
    .filter(|o| !o.is_empty());
    let Review {
        only_ids, verdict, ..
    } = review;
    let (target_session_id, target_seed_id) = match to {
        To::Session(id) => (Some(id), None),
        To::Seed(id) => (None, Some(id)),
    };
    let (document_uri, uri) = (uri.to_owned(), uri.to_owned());
    state.ask(
        move |request_id| MarkdownAnnotationsSubmitMessage {
            request_id,
            document_uri,
            source_kind,
            path,
            host,
            seed_id,
            target_session_id,
            target_seed_id,
            orphaned_ids,
            only_ids,
            verdict,
            ..MarkdownAnnotationsSubmitMessage::new()
        },
        move |state, answer, tx| {
            let now = tx.clock();
            let result = answer.parse::<MarkdownAnnotationsSubmitResultMessage>();
            let status = result.as_ref().map(|r| {
                if r.status.is_empty() {
                    "delivered"
                } else {
                    r.status.as_str()
                }
            });
            let sent = match (&result, status) {
                (Some(r), Some(status @ ("delivered" | "noted"))) if r.success => {
                    let mut kept = 0;
                    if let (Some(generation), Some(draft)) =
                        (r.generation, state.drafts.get_mut(&uri))
                    {
                        if draft.adopt(r.annotations.clone().unwrap_or_default(), generation) {
                            draft.changed(now);
                        }
                        kept = draft.marks.len();
                    }
                    publish_dirty(state);
                    match r.error.clone().filter(|e| !e.is_empty()) {
                        Some(warning) => Sent::Warning(warning),
                        None => Sent::Done {
                            noted: status == "noted",
                            kept,
                            until: now,
                        },
                    }
                }
                (_, Some("skipped_pending_approval")) => Sent::Skipped,
                (Some(r), _) => Sent::Failed(
                    r.error
                        .clone()
                        .filter(|e| !e.is_empty())
                        .unwrap_or_else(|| "Send failed".into()),
                ),
                (None, _) => Sent::Failed("Send failed".into()),
            };
            done(state, sent, tx);
        },
        tx,
    );
}
