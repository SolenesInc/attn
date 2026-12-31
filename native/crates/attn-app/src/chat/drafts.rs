use std::path::{Path, PathBuf};
use std::sync::Arc;

use attn_client::Facts;
use attn_protocol::{
    ChatDraft, ChatDraftBlock, ChatDraftBlockKind, ChatDraftFile, ChatDraftMark, ChatDraftMarkKind,
    ChatDraftPicture, DraftKind,
};
use parking_lot::Mutex;
use rune::{Block, Mark, MarkRange, TextEdit, Tx};
use serde_json::Value;

use super::files;
use super::talk::{Attached, Held, Talk};
use crate::State;
use crate::draft_keeping::{Keeping, Kept, follow, save_due};
use crate::draft_local::{LocalCopy, Place};
use crate::markdown::images;

enum Transfer {
    Picture(String, PathBuf),
    File(String, PathBuf),
}

impl Transfer {
    fn id(&self) -> &str {
        match self {
            Transfer::Picture(id, _) | Transfer::File(id, _) => id,
        }
    }
}

fn form_of(draft: &ChatDraft) -> Value {
    if draft.text.is_empty() {
        return Value::Null;
    }
    serde_json::to_value(draft).unwrap_or(Value::Null)
}

fn mark_words(mark: &Mark) -> Option<(ChatDraftMarkKind, Option<&str>)> {
    Some(match mark {
        Mark::Bold => (ChatDraftMarkKind::Bold, None),
        Mark::Italic => (ChatDraftMarkKind::Italic, None),
        Mark::Strike => (ChatDraftMarkKind::Strike, None),
        Mark::Code => (ChatDraftMarkKind::Code, None),
        Mark::Link(address) => (ChatDraftMarkKind::Link, Some(address)),
        Mark::Pill(id) => (ChatDraftMarkKind::Chip, Some(id)),
        _ => return None,
    })
}

fn mark_of(kind: &ChatDraftMarkKind, value: Option<&String>) -> Option<Mark> {
    Some(match kind {
        ChatDraftMarkKind::Bold => Mark::Bold,
        ChatDraftMarkKind::Italic => Mark::Italic,
        ChatDraftMarkKind::Strike => Mark::Strike,
        ChatDraftMarkKind::Code => Mark::Code,
        ChatDraftMarkKind::Link => Mark::Link(value?.clone()),
        ChatDraftMarkKind::Chip => Mark::Pill(value?.clone()),
        ChatDraftMarkKind::Unrecognized(_) => return None,
    })
}

fn block_words(block: Block) -> Option<(ChatDraftBlockKind, Option<u8>)> {
    Some(match block {
        Block::Heading(level) => (ChatDraftBlockKind::Heading, Some(level)),
        Block::Bullet(depth) => (ChatDraftBlockKind::Bullet, Some(depth)),
        Block::Numbered(depth) => (ChatDraftBlockKind::Numbered, Some(depth)),
        Block::Quote => (ChatDraftBlockKind::Quote, None),
        Block::Code => (ChatDraftBlockKind::Code, None),
        Block::Rule => (ChatDraftBlockKind::Rule, None),
        Block::Paragraph => return None,
    })
}

fn block_of(kind: &ChatDraftBlockKind, level: Option<i64>) -> Block {
    let level = level.and_then(|level| u8::try_from(level).ok());
    match kind {
        ChatDraftBlockKind::Heading => Block::Heading(level.unwrap_or(1)),
        ChatDraftBlockKind::Bullet => Block::Bullet(level.unwrap_or(0)),
        ChatDraftBlockKind::Numbered => Block::Numbered(level.unwrap_or(0)),
        ChatDraftBlockKind::Quote => Block::Quote,
        ChatDraftBlockKind::Code => Block::Code,
        ChatDraftBlockKind::Rule => Block::Rule,
        ChatDraftBlockKind::Unrecognized(_) => Block::Paragraph,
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
                kind,
                value: value.map(str::to_owned),
            })
        })
        .collect();
    let blocks = (edit.blocks().iter().enumerate())
        .filter_map(|(line, block)| {
            let (kind, level) = block_words(*block)?;
            Some(ChatDraftBlock {
                line: line as i64,
                kind,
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
        markdown: None,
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
    /// The composer that the messages waiting for an upload or a connection would fill.
    fn waiting(&self) -> Talk {
        let mut waiting = Talk::default();
        waiting.compose(self.waiting_messages().cloned());
        waiting
    }

    fn rewrite_from(&mut self, form: &Value) {
        let draft = &serde_json::from_value::<ChatDraft>(form.clone()).unwrap_or_default();
        let mut mine = std::mem::take(&mut self.pictures);
        let pictures: Vec<Attached> = (draft.pictures.iter().flatten())
            .map(|at| {
                let held = (mine.iter().position(|m| m.held.picture.id == at.picture.id))
                    .map(|own| mine.swap_remove(own).held);
                Attached {
                    number: at.number.max(0) as usize,
                    held: held.unwrap_or_else(|| Held::from(at.picture.clone())),
                }
            })
            .collect();
        self.forget_typing();
        if draft.text.is_empty() {
            self.files.clear();
            let pictures = pictures.into_iter().map(|at| at.held).collect();
            return self.compose_from(draft.markdown.clone().unwrap_or_default(), pictures);
        }
        self.pictures = pictures;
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
    }

    /// The pictures and files that are on their way, with where each is on this machine.
    fn coming(&self, place: &Place) -> Vec<Transfer> {
        let pictures =
            (self.uploading.iter()).map(|id| Transfer::Picture(id.clone(), place.bytes_at(id)));
        let files = (self.coming_files())
            .filter_map(|file| Some(Transfer::File(file.id.clone(), file.source.clone()?)));
        pictures.chain(files).collect()
    }

    pub(super) fn chat_closed(&mut self, root: Option<&Path>, session: &str) {
        self.keeping.owner_gone(root, &Talk::KIND, session);
    }

    pub(super) fn kept_in(&self) -> &str {
        &self.keeping.profile
    }
}

impl Kept for Talk {
    const KIND: DraftKind = DraftKind::Chat;

    type Keeper = State;

    fn find<'a>(state: &'a mut State, session: &str) -> Option<&'a mut Talk> {
        state.window.desk.chats.talks.get_mut(session)
    }

    fn profile<'a>(facts: &'a Facts, session: &str) -> Option<&'a str> {
        let chat = facts.sessions.iter().find(|s| s.id.as_str() == session)?;
        Some(chat.profile_id.as_str())
    }

    fn restore(state: &mut State, session: &str, place: &Place, copy: LocalCopy) {
        let profile = state.facts.drafts.profile.clone();
        let mut waiting = Talk::default();
        waiting.adopt(&copy.waiting);
        let talk = super::talk::talk_of(state, session);
        talk.adopt(&copy.draft);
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
        talk.keeping = Keeping::unconfirmed(&profile, copy);
        draw_pasted(state, session);
        super::talk::changed(state);
    }

    fn keeping(&self) -> &Keeping {
        &self.keeping
    }

    fn keeping_mut(&mut self) -> &mut Keeping {
        &mut self.keeping
    }

    /// The words, and the pictures and files that have arrived. The label of one still on its way
    /// goes as plain words.
    fn form(&self) -> Value {
        if let Some(kept) = self.composer_to_keep() {
            return kept.form();
        }
        let mut pictures = self.attached();
        pictures.retain(|at| !self.uploading.contains(&at.held.picture.id));
        let mut files = self.attached_files();
        files.retain(|file| file.path.is_some());
        let mut draft = written(&self.draft, &pictures, &files);
        let markdown = self.sent_markdown(pictures, files);
        draft.markdown = (markdown != draft.text).then_some(markdown);
        form_of(&draft)
    }

    fn copy(&self, _: &Value) -> LocalCopy {
        let waiting = self.waiting();
        let kept = self.composer_to_keep();
        let composer = kept.as_ref().unwrap_or(self);
        LocalCopy {
            draft: form_of(&written(
                &composer.draft,
                &composer.attached(),
                &composer.attached_files(),
            )),
            waiting: form_of(&written(&waiting.draft, &waiting.pictures, &waiting.files)),
            uploading: self.uploading.iter().cloned().collect(),
            sources: (self.coming_files())
                .filter_map(|file| Some((file.id.clone(), file.source.clone()?)))
                .collect(),
            ..LocalCopy::default()
        }
    }

    fn in_transit(&self) -> bool {
        self.waiting_messages().next().is_some()
            || !self.uploading.is_empty()
            || self.coming_files().next().is_some()
    }

    fn holds_unsaved(&self) -> bool {
        self.keeping.holds_unsaved(self)
    }

    fn follows(&self) -> bool {
        !self.in_transit() && !self.is_edit()
    }

    fn undecided(&self) -> bool {
        !self.awaiting_uploads.is_empty()
    }

    fn pasted(&self) -> Vec<(&str, &[u8])> {
        let waiting = (self.waiting_messages()).flat_map(|message| &message.pictures);
        (self.pictures.iter().map(|at| &at.held))
            .chain(waiting)
            .filter(|held| self.uploading.contains(&held.picture.id))
            .filter_map(|held| Some((held.picture.id.as_str(), held.png.as_deref()?)))
            .collect()
    }

    fn adopt(&mut self, form: &Value) {
        self.rewrite_from(form);
    }

    fn join(&mut self, form: &Value) {
        let mut theirs = Talk::default();
        theirs.adopt(form);
        self.with_own_draft(|talk| super::talk::give_back(talk, [theirs.composed()]));
    }
}

/// Follows every chat's composer. Answers whether one changed.
pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    pass_on(state);
    let (facts, shared) = (state.facts.clone(), state.shared.clone());
    let Some(root) = shared.draft_copies() else {
        return false;
    };
    let chats = &mut state.window.desk.chats;
    let revision = Some(chats.revision);
    let mut changed = false;
    let mut due = Vec::new();
    let mut transfers = Vec::new();
    for (session, talk) in &mut chats.talks {
        let Some(followed) = follow(talk, session, (&facts, root), revision, now) else {
            continue;
        };
        changed |= followed.changed;
        due.push((session.clone(), followed.due));
        if followed.reached {
            let mut coming = talk.coming(&followed.place);
            coming.retain(|transfer| talk.keeping.carry(transfer.id()));
            transfers.extend(coming.into_iter().map(|t| (session.clone(), t)));
        }
    }
    if changed {
        chats.revision += 1;
    }
    save_due::<Talk>(state, due, tx);
    for (session, transfer) in transfers {
        match transfer {
            Transfer::Picture(id, path) => {
                super::pictures::send_up(state, &session, (id, path), tx)
            }
            Transfer::File(id, path) => files::bring(state, &session, (&id, &path), tx),
        }
    }
    changed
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
        if !talk.holds_unsaved() && talk.away.is_none() {
            continue;
        }
        let held = Arc::new(Mutex::new(Some(talk)));
        let (to, given) = (session.clone(), held.clone());
        let take: crate::Update = Box::new(move |state, tx| {
            if let Some(talk) = given.lock().take() {
                receive(state, &to, talk, tx);
            }
        });
        let sent = match (&state.window.tile, target) {
            (None, Some(target)) => shared.to_pop_out(&target, take).is_ok(),
            _ => shared.to_main(take),
        };
        if !sent && let Some(talk) = held.lock().take() {
            state.window.desk.chats.talks.insert(session, talk);
        }
    }
}

fn receive(state: &mut State, session: &str, mut talk: Talk, tx: &mut Tx) {
    if let Some(away) = &mut talk.away {
        away.handed_over();
    }
    let mine = super::talk::talk_of(state, session);
    talk.keeping.handed_over(&mut mine.keeping);
    mine.take_over(talk);
    draw_pasted(state, session);
    super::place::show(state, session, tx);
}
