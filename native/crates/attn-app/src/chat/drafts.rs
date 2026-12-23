use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use attn_client::Connection;
use attn_protocol::{
    ChatDraft, ChatDraftBlock, ChatDraftFile, ChatDraftMark, ChatDraftPicture, Draft, DraftOwner,
    DraftSaveMessage, DraftSaveResultMessage,
};
use rune::{Block, Mark, MarkRange, TextEdit, Tx};
use serde_json::Value;

use super::files;
use super::talk::{Attached, Held, Talk};
use crate::State;
use crate::draft_local::{LocalCopy, Place};
use crate::draft_sync::{DraftSync, Due, Meeting, PAUSE, Saved};
use crate::markdown::images;

const KIND: &str = "chat";

/// How a chat's composer is kept: every change goes to this machine's disk, what is there goes to
/// the daemon, and it leaves the disk when the daemon has all of it.
#[derive(Default)]
pub(super) struct Keeping {
    sync: DraftSync,
    profile: String,
    met: bool,
    read_at: Option<u64>,
    copy: LocalCopy,
    form: Value,
    on_disk: Option<LocalCopy>,
    transfers: HashSet<String>,
}

impl Keeping {
    pub(super) fn transfer_ended(&mut self, id: &str) {
        self.transfers.remove(id);
    }
}

enum Transfer {
    Picture(String, PathBuf),
    File(String, PathBuf),
}

fn form_of(draft: Option<&ChatDraft>) -> Value {
    (draft.filter(|draft| !draft.text.is_empty()))
        .and_then(|draft| serde_json::to_value(draft).ok())
        .unwrap_or(Value::Null)
}

fn mark_words(mark: &Mark) -> Option<(&'static str, Option<&str>)> {
    Some(match mark {
        Mark::Bold => ("bold", None),
        Mark::Italic => ("italic", None),
        Mark::Strike => ("strike", None),
        Mark::Code => ("code", None),
        Mark::Link(address) => ("link", Some(address)),
        Mark::Pill(id) => ("chip", Some(id)),
        _ => return None,
    })
}

fn mark_of(kind: &str, value: Option<&String>) -> Option<Mark> {
    Some(match kind {
        "bold" => Mark::Bold,
        "italic" => Mark::Italic,
        "strike" => Mark::Strike,
        "code" => Mark::Code,
        "link" => Mark::Link(value?.clone()),
        "chip" => Mark::Pill(value?.clone()),
        _ => return None,
    })
}

fn block_words(block: Block) -> Option<(&'static str, Option<u8>)> {
    Some(match block {
        Block::Heading(level) => ("heading", Some(level)),
        Block::Bullet(depth) => ("bullet", Some(depth)),
        Block::Numbered(depth) => ("numbered", Some(depth)),
        Block::Quote => ("quote", None),
        Block::Code => ("code", None),
        Block::Paragraph | Block::Rule => return None,
    })
}

fn block_of(kind: &str, level: Option<i64>) -> Block {
    let level = level.and_then(|level| u8::try_from(level).ok());
    match kind {
        "heading" => Block::Heading(level.unwrap_or(1)),
        "bullet" => Block::Bullet(level.unwrap_or(0)),
        "numbered" => Block::Numbered(level.unwrap_or(0)),
        "quote" => Block::Quote,
        "code" => Block::Code,
        _ => Block::Paragraph,
    }
}

fn some<T>(items: Vec<T>) -> Option<Vec<T>> {
    (!items.is_empty()).then_some(items)
}

fn written(edit: &TextEdit, pictures: &[Attached], files: &[files::Attached]) -> ChatDraft {
    let held = |id: &str| {
        pictures.iter().any(|at| at.held.picture.id == id) || files.iter().any(|f| f.id == id)
    };
    let marks = (edit.marks().iter())
        .filter(|at| at.mark.pill_id().is_none_or(held))
        .filter_map(|at| {
            let (kind, value) = mark_words(&at.mark)?;
            Some(ChatDraftMark {
                start: at.start as i64,
                end: at.end as i64,
                kind: kind.into(),
                value: value.map(str::to_owned),
            })
        })
        .collect();
    let blocks = (edit.blocks().iter().enumerate())
        .filter_map(|(line, block)| {
            let (kind, level) = block_words(*block)?;
            Some(ChatDraftBlock {
                line: line as i64,
                kind: kind.into(),
                level: level.map(i64::from),
            })
        })
        .collect();
    let pictures = (pictures.iter())
        .map(|at| ChatDraftPicture {
            number: at.number as i64,
            picture: at.held.picture.clone(),
        })
        .collect();
    let files = (files.iter())
        .map(|file| ChatDraftFile {
            id: file.id.clone(),
            name: file.name.clone(),
            size: file.size.map(|size| size as i64),
            path: file.path.clone(),
        })
        .collect();
    ChatDraft {
        text: edit.text.clone(),
        marks: some(marks),
        blocks: some(blocks),
        pictures: some(pictures),
        files: some(files),
    }
}

fn rewrite(edit: &mut TextEdit, draft: &ChatDraft) {
    let mut blocks = vec![Block::Paragraph; draft.text.split('\n').count()];
    for at in draft.blocks.iter().flatten() {
        if let Some(block) = usize::try_from(at.line)
            .ok()
            .and_then(|at| blocks.get_mut(at))
        {
            *block = block_of(&at.kind, at.level);
        }
    }
    let marks = (draft.marks.iter().flatten())
        .filter_map(|at| {
            Some(MarkRange {
                start: usize::try_from(at.start).ok()?,
                end: usize::try_from(at.end).ok()?,
                mark: mark_of(&at.kind, at.value.as_ref())?,
            })
        })
        .collect();
    edit.replace_text(draft.text.clone());
    edit.set_blocks(blocks);
    edit.set_marks(marks);
}

impl Talk {
    /// What the daemon keeps: the words, and the pictures and files that have arrived. The label
    /// of one still on its way goes as plain words.
    fn draft_form(&self) -> Value {
        let mut pictures = self.attached();
        pictures.retain(|at| !self.uploading.contains(&at.held.picture.id));
        let mut files = self.attached_files();
        files.retain(|file| file.path.is_some());
        form_of(Some(&written(&self.draft, &pictures, &files)))
    }

    /// The composer that the messages waiting for an upload or a connection would fill.
    fn waiting(&self) -> Talk {
        let mut waiting = Talk::default();
        waiting.compose(self.waiting_messages().cloned());
        waiting
    }

    fn in_transit(&self) -> bool {
        self.waiting_messages().next().is_some()
            || !self.uploading.is_empty()
            || self.coming_files().next().is_some()
    }

    fn adopt(&mut self, draft: Option<&ChatDraft>) {
        let empty = ChatDraft::default();
        let draft = draft.unwrap_or(&empty);
        let mut mine = std::mem::take(&mut self.pictures);
        self.pictures = (draft.pictures.iter().flatten())
            .map(|at| {
                let held = (mine.iter().position(|m| m.held.picture.id == at.picture.id))
                    .map(|own| mine.swap_remove(own).held);
                Attached {
                    number: at.number.max(0) as usize,
                    held: held.unwrap_or_else(|| Held::from(at.picture.clone())),
                }
            })
            .collect();
        self.files = (draft.files.iter().flatten())
            .map(|file| files::Attached {
                id: file.id.clone(),
                name: file.name.clone(),
                size: file.size.and_then(|size| u64::try_from(size).ok()),
                percent: if file.path.is_some() { 100 } else { 0 },
                path: file.path.clone(),
                source: None,
            })
            .collect();
        rewrite(&mut self.draft, draft);
        self.forget_typing();
    }

    /// Takes the daemon's draft when this composer follows it. Answers whether the composer changed.
    fn follow_draft(&mut self, stored: Option<&Draft>) -> bool {
        let generation = stored.map_or(0, |draft| draft.generation);
        let chat = stored.and_then(|draft| draft.chat.as_ref());
        if self.keeping.met {
            if generation <= self.keeping.sync.generation() {
                return false;
            }
            let current = self.draft_form();
            if self.in_transit() || !self.keeping.sync.can_adopt_remote(generation, &current) {
                return false;
            }
        } else {
            self.keeping.met = true;
            let (stored_form, current) = (form_of(chat), self.draft_form());
            match self.keeping.sync.meet((generation, &stored_form), &current) {
                Meeting::Ours => return false,
                Meeting::Theirs => {}
                Meeting::Both => {
                    let mut theirs = Talk::default();
                    theirs.adopt(chat);
                    super::talk::give_back(self, [theirs.composed()]);
                    return true;
                }
            }
        }
        self.adopt(chat);
        let adopted = self.draft_form();
        self.keeping.sync.set_synced(generation, adopted);
        true
    }

    fn unconfirmed(&self) -> bool {
        !self.keeping.sync.holds(&self.keeping.form)
    }

    /// Whether this window has something of the chat that the daemon does not.
    pub(super) fn holds_unsaved(&self) -> bool {
        self.keeping.on_disk.is_some()
            || self.awaits_stopped_words()
            || self.in_transit()
            || !self.keeping.sync.holds(&self.draft_form())
    }

    fn read_composer(&mut self, revision: u64) {
        if self.keeping.read_at == Some(revision) {
            return;
        }
        self.keeping.read_at = Some(revision);
        self.keeping.form = self.draft_form();
        let waiting = self.waiting();
        self.keeping.copy = LocalCopy {
            draft: form_of(Some(&written(
                &self.draft,
                &self.attached(),
                &self.attached_files(),
            ))),
            waiting: form_of(Some(&written(
                &waiting.draft,
                &waiting.pictures,
                &waiting.files,
            ))),
            uploading: self.uploading.iter().cloned().collect(),
            sources: (self.coming_files())
                .filter_map(|file| Some((file.id.clone(), file.source.clone()?)))
                .collect(),
            ..LocalCopy::default()
        };
    }

    /// Brings the disk up to date: what the daemon has not confirmed is there, and nothing else.
    fn keep(&mut self, place: &Place) {
        if !self.unconfirmed() && !self.in_transit() {
            return self.leave_disk(place);
        }
        let keeping = &mut self.keeping;
        keeping.copy.base = keeping.sync.generation();
        if keeping.copy.sent.as_ref() != keeping.sync.sent_form() {
            keeping.copy.sent = keeping.sync.sent_form().cloned();
        }
        if keeping.on_disk.as_ref() == Some(&keeping.copy) {
            return;
        }
        let copy = keeping.copy.clone();
        let waiting = self
            .waiting_messages()
            .flat_map(|message| &message.pictures);
        let uploads = (self.pictures.iter().map(|at| &at.held))
            .chain(waiting)
            .filter(|held| self.uploading.contains(&held.picture.id))
            .filter_map(|held| Some((held.picture.id.as_str(), held.png.as_deref()?)));
        if let Err(why) = place.write(&copy, uploads) {
            eprintln!("attn-app: a chat's draft was not written: {why}");
        }
        self.keeping.on_disk = Some(copy);
    }

    fn leave_disk(&mut self, place: &Place) {
        if self.keeping.on_disk.take().is_some() {
            place.remove();
        }
    }

    pub(super) fn chat_closed(&mut self, root: Option<&Path>, session: &str) {
        if let Some(place) = root.and_then(|root| self.place(root, session)) {
            self.leave_disk(&place);
        }
    }

    pub(super) fn kept_in(&self) -> &str {
        &self.keeping.profile
    }

    fn place(&self, root: &Path, session: &str) -> Option<Place> {
        Place::of(root, (&self.keeping.profile, KIND, session))
    }

    /// The pictures and files that are on their way and that nothing carries now: new ones, and
    /// ones a lost connection or an earlier run of the app left.
    fn transfers_due(&mut self, place: &Place) -> Vec<Transfer> {
        let pictures = (self.uploading.iter())
            .map(|id| (id, Transfer::Picture(id.clone(), place.bytes_at(id))));
        let files = (self.coming_files())
            .filter_map(|file| Some((&file.id, file.source.clone()?)))
            .map(|(id, source)| (id, Transfer::File(id.clone(), source)));
        let due: Vec<(String, Transfer)> = (pictures.chain(files))
            .filter(|(id, _)| !self.keeping.transfers.contains(*id))
            .map(|(id, transfer)| (id.clone(), transfer))
            .collect();
        (due.into_iter())
            .map(|(id, transfer)| {
                self.keeping.transfers.insert(id);
                transfer
            })
            .collect()
    }
}

/// Follows every chat's composer: to the disk, and from there to the daemon. Answers whether one
/// changed.
pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let read = read_copies(state);
    pass_on(state);
    let (facts, shared) = (state.facts.clone(), state.shared.clone());
    let Some(root) = shared.draft_copies() else {
        return read;
    };
    let connected = facts.connection == Connection::Connected;
    let chats = &mut state.window.desk.chats;
    let mut changed = false;
    let mut ready = Vec::new();
    let mut transfers = Vec::new();
    let mut wake = f64::INFINITY;
    for (session, talk) in &mut chats.talks {
        if talk.keeping.profile.is_empty() {
            let Some(chat) = facts.sessions.iter().find(|s| s.id == *session) else {
                continue;
            };
            talk.keeping.profile = chat.profile_id.clone();
        }
        let Some(place) = talk.place(root, session) else {
            continue;
        };
        let reached = connected && facts.drafts.profile == talk.keeping.profile;
        if reached {
            let stored = facts.drafts.get(KIND, session).map(Arc::as_ref);
            if talk.follow_draft(stored) {
                changed = true;
                talk.keeping.read_at = None;
            }
        } else if talk.keeping.met {
            talk.keeping.met = false;
            talk.keeping.sync.on_disconnected();
        }
        talk.read_composer(chats.revision);
        talk.keep(&place);
        if !reached {
            continue;
        }
        let form = talk.keeping.form.clone();
        let pause = if form.is_null() { 0.0 } else { PAUSE };
        talk.keeping.sync.note(form, now, pause);
        match talk.keeping.sync.due(now) {
            Due::Now => ready.push(session.clone()),
            Due::At(at) => wake = wake.min(at),
            Due::Nothing => {}
        }
        for transfer in talk.transfers_due(&place) {
            transfers.push((session.clone(), transfer));
        }
    }
    if changed {
        chats.revision += 1;
    }
    for session in ready {
        save(state, &session, tx);
    }
    for (session, transfer) in transfers {
        match transfer {
            Transfer::Picture(id, path) => {
                super::pictures::send_up(state, &session, (id, path), tx)
            }
            Transfer::File(id, path) => files::bring(state, &session, (&id, &path), tx),
        }
    }
    if wake.is_finite() {
        tx.wake_at(wake);
    }
    changed || read
}

/// Sends the daemon what the disk has of a chat's composer.
fn save(state: &mut State, session: &str, tx: &mut Tx) {
    let shared = state.shared.clone();
    let Some(talk) = state.window.desk.chats.talks.get_mut(session) else {
        return;
    };
    let Some(place) = (shared.draft_copies()).and_then(|root| talk.place(root, session)) else {
        return;
    };
    let Some(sending) = talk.keeping.sync.begin(talk.keeping.form.clone()) else {
        return;
    };
    talk.keep(&place);
    let generation = sending.generation;
    let message = DraftSaveMessage {
        draft: Draft {
            owner: DraftOwner {
                kind: KIND.into(),
                id: session.to_owned(),
            },
            generation,
            chat: serde_json::from_value(sending.form.clone()).ok(),
        },
        ..DraftSaveMessage::new()
    };
    let session = session.to_owned();
    state.ask(
        move |request_id| DraftSaveMessage {
            request_id,
            ..message
        },
        move |state, answer, tx| {
            let saved = match answer.parse::<DraftSaveResultMessage>() {
                None => Saved::Lost,
                Some(r) if r.stale == Some(true) && r.generation >= generation => {
                    Saved::Stale(r.generation)
                }
                Some(r) if r.success => Saved::Done(r.generation),
                Some(r) => {
                    let why = r.error.unwrap_or_else(|| "the daemon refused it".into());
                    eprintln!("attn-app: a chat's draft was not saved: {why}");
                    Saved::Refused(why)
                }
            };
            let Some(talk) = state.window.desk.chats.talks.get_mut(&session) else {
                return;
            };
            if talk.keeping.sync.answered(sending, saved) && talk.keeping.met {
                save(state, &session, tx);
            }
        },
        tx,
    );
}

/// Hands what an earlier run of the app left on this machine back to its chats, once for each
/// profile the window comes to.
fn read_copies(state: &mut State) -> bool {
    let shared = state.shared.clone();
    let Some(root) = shared
        .draft_copies()
        .filter(|_| state.window.tile.is_none())
    else {
        return false;
    };
    let profile = state.facts.drafts.profile.clone();
    if profile.is_empty() || state.window.desk.chats.copies_read == profile {
        return false;
    }
    let mut restored = false;
    for (session, place) in Place::all(root, &profile, KIND) {
        if !state.facts.sessions.iter().any(|s| s.id == session) {
            place.remove();
        } else if let Some(copy) = place.read() {
            restore(state, &session, &place, copy);
            restored = true;
        }
    }
    state.window.desk.chats.copies_read = profile;
    restored
}

fn restore(state: &mut State, session: &str, place: &Place, copy: LocalCopy) {
    let drafted = |form: &Value| serde_json::from_value::<ChatDraft>(form.clone()).ok();
    let mut waiting = Talk::default();
    waiting.adopt(drafted(&copy.waiting).as_ref());
    let talk = super::talk::talk_of(state, session);
    talk.keeping.sync = DraftSync::unconfirmed(copy.base, copy.sent.clone());
    talk.keeping.met = false;
    talk.adopt(drafted(&copy.draft).as_ref());
    super::talk::give_back(talk, [waiting.composed()]);
    for file in &mut talk.files {
        file.source = copy.sources.get(&file.id).cloned();
    }
    for Attached { held, .. } in &mut talk.pictures {
        let id = &held.picture.id;
        if copy.uploading.contains(id) {
            talk.uploading.insert(id.clone());
            held.png = std::fs::read(place.bytes_at(id)).ok().map(Arc::from);
        }
    }
    talk.keeping.on_disk = Some(copy);
    draw_pasted(state, session);
    super::talk::changed(state);
}

/// Draws the pasted pictures of a composer whose upload has not ended, which no home can send yet.
fn draw_pasted(state: &mut State, session: &str) {
    let Some(talk) = state.window.desk.chats.talks.get(session) else {
        return;
    };
    let pasted: Vec<_> = (talk.pictures.iter().map(|at| &at.held))
        .filter(|held| talk.uploading.contains(&held.picture.id))
        .filter_map(|held| Some((held.picture.id.clone(), held.png.clone()?)))
        .collect();
    for (id, png) in pasted {
        images::hold_chat(state, session, &id, png);
    }
}

/// Lets go of each composer whose chat another window shows, so one window at a time keeps a
/// draft. What the daemon does not have yet moves to that window, and a composer whose send awaits
/// its answer goes after it.
fn pass_on(state: &mut State) {
    let own = crate::desktop::tile_window_leaf(state);
    let mut leaving = Vec::new();
    for (session, talk) in &state.window.desk.chats.talks {
        let target = crate::desktop::popped_chat(state, session);
        let stays = match &state.window.tile {
            Some(_) => target.is_some() && target == own,
            None => target.is_none(),
        };
        if !stays && !talk.awaits_an_answer() {
            leaving.push((session.clone(), target));
        }
    }
    let shared = state.shared.clone();
    for (session, target) in leaving {
        let Some(talk) = state.window.desk.chats.talks.remove(&session) else {
            continue;
        };
        if !talk.holds_unsaved() {
            continue;
        }
        let held = Arc::new(Mutex::new(Some(talk)));
        let (to, given) = (session.clone(), held.clone());
        let take: crate::Update = Box::new(move |state, _| {
            if let Some(talk) = given.lock().unwrap().take() {
                receive(state, &to, talk);
            }
        });
        let sent = match (&state.window.tile, target) {
            (None, Some(target)) => shared.to_pop_out(&target, take).is_ok(),
            _ => shared.to_main(take),
        };
        if !sent && let Some(talk) = held.lock().unwrap().take() {
            state.window.desk.chats.talks.insert(session, talk);
        }
    }
}

fn receive(state: &mut State, session: &str, mut talk: Talk) {
    talk.keeping.met = false;
    talk.keeping.sync.on_disconnected();
    talk.keeping.transfers.clear();
    talk.keeping.read_at = None;
    let mine = super::talk::talk_of(state, session);
    talk.keeping.on_disk = talk.keeping.on_disk.or(mine.keeping.on_disk.take());
    mine.take_over(talk);
    draw_pasted(state, session);
    super::talk::changed(state);
}
