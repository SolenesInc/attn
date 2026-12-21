use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use attn_client::{Connection, TileKey};
use attn_protocol::{
    Attachment, AttachmentDiscardMessage, ViewAnswer, ViewAnswerMessage, ViewAnswerResultMessage,
    ViewAnswers, ViewSendMessage, ViewSendResultMessage, ViewSent,
};
use rune::{FileDialogOptions, TextEdit, Tx};

use super::Tiles;
use crate::State;
use crate::asks::PAUSE;
use crate::asks::attach::{self, Uploaded};
use crate::sync_queue::{PendingMutations, RefusalOutcome};

pub(crate) const KEPT: &str = "kept";
pub(crate) const SKIPPED: &str = "skipped";

#[derive(Default)]
pub(crate) struct Writing {
    edits: HashMap<TileKey, HashMap<(String, String), Written>>,
    sends_after_save: std::collections::HashSet<TileKey>,
}

struct Written {
    field: String,
    edit: TextEdit,
    value: Option<String>,
    last_seen_text: String,
    confirmed: Option<String>,
    confirmed_rev: u64,
    queue: PendingMutations<Option<String>>,
    debounce_at: Option<f64>,
}

impl Written {
    fn answer_text(&self) -> Option<String> {
        let text = &self.edit.text;
        let unchanged = match &self.value {
            Some(value) => value == text,
            None => text.trim().is_empty(),
        };
        (!unchanged).then(|| text.clone())
    }

    fn sync_from_edit(&mut self, debounce_at: Option<f64>) {
        if self.edit.text != self.last_seen_text {
            self.last_seen_text = self.edit.text.clone();
            self.queue.replace_queued(self.answer_text());
            self.debounce_at = debounce_at;
        }
    }
}

impl Writing {
    pub(crate) fn of(&self, place: &TileKey, row: &str, part: &str) -> Option<&TextEdit> {
        let written = self
            .edits
            .get(place)?
            .get(&(row.to_owned(), part.to_owned()))?;
        Some(&written.edit)
    }

    fn edit(
        &mut self,
        place: &TileKey,
        (row, part): (&str, &str),
        field: &str,
        starting: &str,
        value: Option<String>,
    ) -> &mut TextEdit {
        let written = (self.edits.entry(place.clone()).or_default())
            .entry((row.to_owned(), part.to_owned()))
            .or_insert_with(|| {
                let edit = TextEdit::new(starting);
                let unchanged = match &value {
                    Some(v) => v == starting,
                    None => starting.trim().is_empty(),
                };
                let confirmed = (!unchanged).then(|| starting.to_owned());
                Written {
                    field: field.to_owned(),
                    edit,
                    value,
                    last_seen_text: starting.to_owned(),
                    confirmed,
                    confirmed_rev: 0,
                    queue: PendingMutations::new_latest_value(0, 1),
                    debounce_at: None,
                }
            });
        written.field = field.to_owned();
        &mut written.edit
    }

    fn of_mut(&mut self, place: &TileKey, row: &str, part: &str) -> Option<&mut Written> {
        self.edits
            .get_mut(place)?
            .get_mut(&(row.to_owned(), part.to_owned()))
    }

    fn has_pending(&self, place: &TileKey) -> bool {
        self.edits
            .get(place)
            .is_some_and(|edits| edits.values().any(|w| w.queue.has_pending()))
    }

    pub(super) fn follow_moves(&mut self, moves: &[(TileKey, TileKey)]) {
        super::carry(&mut self.edits, moves);
        let moved: Vec<(TileKey, TileKey)> = moves
            .iter()
            .filter(|(from, _)| self.sends_after_save.remove(from))
            .cloned()
            .collect();
        for (_, to) in moved {
            self.sends_after_save.insert(to);
        }
    }

    pub(crate) fn keep_only(&mut self, places: &std::collections::HashSet<TileKey>) {
        self.edits.retain(|place, _| places.contains(place));
        self.sends_after_save.retain(|place| places.contains(place));
    }
}

pub(crate) struct Chosen {
    pub(crate) id: String,
    pub(crate) name: String,
    path: PathBuf,
    uploaded: bool,
    pub(crate) failed: Option<String>,
}

#[derive(Default)]
pub(crate) struct Choosing {
    files: HashMap<TileKey, HashMap<(String, String), Chosen>>,
    sends_after_upload: std::collections::HashSet<TileKey>,
}

impl Choosing {
    fn of(&self, place: &TileKey, (row, part): (&str, &str)) -> Option<&Chosen> {
        self.files
            .get(place)?
            .get(&(row.to_owned(), part.to_owned()))
    }

    fn of_mut(&mut self, place: &TileKey, (row, part): (&str, &str)) -> Option<&mut Chosen> {
        self.files
            .get_mut(place)?
            .get_mut(&(row.to_owned(), part.to_owned()))
    }

    fn chosen(&self, id: &str) -> Option<(&TileKey, &(String, String), &Chosen)> {
        (self.files.iter())
            .flat_map(|(place, files)| files.iter().map(move |(at, c)| (place, at, c)))
            .find(|(_, _, c)| c.id == id)
    }

    fn uploading(&self, place: &TileKey) -> bool {
        (self
            .files
            .get(place)
            .into_iter()
            .flat_map(|files| files.values()))
        .any(|c| !c.uploaded && c.failed.is_none())
    }

    pub(super) fn follow_moves(&mut self, moves: &[(TileKey, TileKey)]) {
        super::carry(&mut self.files, moves);
        let waiting: Vec<TileKey> = (moves.iter())
            .filter(|(from, _)| self.sends_after_upload.remove(from))
            .map(|(_, to)| to.clone())
            .collect();
        self.sends_after_upload.extend(waiting);
    }

    pub(crate) fn keep_only(&mut self, places: &std::collections::HashSet<TileKey>) {
        self.files.retain(|place, _| places.contains(place));
        self.sends_after_upload
            .retain(|place| places.contains(place));
    }
}

#[derive(Clone)]
pub(crate) struct Answers<'a> {
    pub(crate) place: &'a TileKey,
    kept: Option<&'a ViewAnswers>,
    tiles: &'a Tiles,
    pub(crate) row: Option<String>,
}

impl<'a> Answers<'a> {
    pub(crate) fn of(place: &'a TileKey, kept: Option<&'a ViewAnswers>, tiles: &'a Tiles) -> Self {
        Answers {
            place,
            kept,
            tiles,
            row: None,
        }
    }

    pub(crate) fn within(&self, row: String) -> Answers<'a> {
        Answers {
            row: Some(row),
            ..self.clone()
        }
    }

    fn row(&self) -> &str {
        self.row.as_deref().unwrap_or_default()
    }

    fn draft(&self, row: &str, part: Option<&str>) -> Option<&'a ViewAnswer> {
        let kept = self.kept?;
        kept.drafts
            .iter()
            .find(|d| d.row.as_deref().unwrap_or_default() == row && d.part.as_deref() == part)
    }

    pub(crate) fn step(&self, row: &str) -> Option<&'a str> {
        self.draft(row, None)?.step.as_deref()
    }

    pub(crate) fn picked(&self, part: &str) -> &'a [String] {
        self.draft(self.row(), Some(part))
            .and_then(|d| d.picked.as_deref())
            .unwrap_or_default()
    }

    pub(crate) fn text_in(&self, row: &str, part: &str) -> Option<&'a str> {
        self.draft(row, Some(part))?.text.as_deref()
    }

    pub(crate) fn written(&self, part: &str) -> Option<TextEdit> {
        let row = self.row();
        (self.tiles.writing.of(self.place, row, part).cloned())
            .or_else(|| self.text_in(row, part).map(TextEdit::new))
    }

    pub(crate) fn files(&self, part: &str) -> Vec<&'a Attachment> {
        let (Some(kept), Some(draft)) = (self.kept, self.draft(self.row(), Some(part))) else {
            return Vec::new();
        };
        (draft.attachments.iter().flatten())
            .filter_map(|id| kept.files.iter().find(|f| f.id == *id))
            .collect()
    }

    pub(crate) fn choosing(&self, part: &str) -> Option<&'a Chosen> {
        let chosen = (self.tiles.choosing).of(self.place, (self.row(), part))?;
        let kept = self.files(part).iter().any(|f| f.id == chosen.id);
        (!kept).then_some(chosen)
    }

    pub(crate) fn remove(&self, part: &str) -> impl Fn(&mut State, &mut Tx) + 'static {
        let (place, at) = (self.place.clone(), (self.row().to_owned(), part.to_owned()));
        move |state: &mut State, tx: &mut Tx| remove_file(state, &place, at.clone(), tx)
    }

    pub(crate) fn choose(&self, part: &str) -> impl Fn(&mut State, &mut Tx) + 'static {
        let (place, at) = (self.place.clone(), (self.row().to_owned(), part.to_owned()));
        move |_: &mut State, tx: &mut Tx| choose_file(&place, at.clone(), tx)
    }

    pub(crate) fn top(&self) -> impl Iterator<Item = (String, serde_json::Value)> + 'a {
        let kept = self.kept;
        (kept.into_iter().flat_map(|kept| &kept.drafts))
            .filter(|d| d.row.is_none())
            .filter_map(|d| {
                let value = match (&d.text, &d.picked) {
                    (Some(text), _) => super::script::answered(text),
                    (None, Some(picked)) => serde_json::Value::from(picked.clone()),
                    (None, None) => return None,
                };
                Some((d.part.clone()?, value))
            })
    }

    pub(crate) fn sent(&self) -> Option<&'a ViewSent> {
        self.kept?.sent.as_ref()
    }

    pub(crate) fn pick(
        &self,
        part: &str,
        label: &str,
        many: bool,
    ) -> impl Fn(&mut State, &mut Tx) + 'static {
        let mut picked = self.picked(part).to_vec();
        let label = label.to_owned();
        if many {
            match picked.iter().position(|p| *p == label) {
                Some(at) => {
                    picked.remove(at);
                }
                None => picked.push(label),
            }
        } else {
            picked = vec![label];
        }
        let answer = ViewAnswer {
            part: Some(part.to_owned()),
            row: self.row.clone(),
            picked: (!picked.is_empty()).then_some(picked),
            ..Default::default()
        };
        let place = self.place.clone();
        move |state: &mut State, tx: &mut Tx| give(state, &place, answer.clone(), tx)
    }

    pub(crate) fn writes(
        &self,
        part: &str,
        field: &str,
        starting: &str,
        value: Option<String>,
    ) -> impl for<'s> Fn(&'s mut State) -> &'s mut TextEdit + 'static {
        let (place, row, part, field, starting) = (
            self.place.clone(),
            self.row().to_owned(),
            part.to_owned(),
            field.to_owned(),
            starting.to_owned(),
        );
        move |state: &mut State| {
            state.views.revision += 1;
            state
                .views
                .writing
                .edit(&place, (&row, &part), &field, &starting, value.clone())
        }
    }

    pub(crate) fn wrote(&self, part: &str) -> impl Fn(&mut State, &mut Tx) + 'static {
        let (place, row, part) = (self.place.clone(), self.row().to_owned(), part.to_owned());
        move |state: &mut State, tx: &mut Tx| keep_written(state, &place, (&row, &part), tx)
    }
}

pub(crate) fn content_of<'a>(
    state: &'a State,
    place: &TileKey,
) -> Option<&'a attn_client::TileContent> {
    state.facts.tile_contents.get(place)
}

fn keep_written(state: &mut State, place: &TileKey, (row, part): (&str, &str), tx: &mut Tx) {
    let (content_rev, kept) = match content_of(state, place) {
        Some(c) => (
            c.revision,
            c.message
                .answers
                .as_ref()
                .and_then(|a| {
                    a.drafts.iter().find(|d| {
                        d.row.as_deref().unwrap_or_default() == row
                            && d.part.as_deref() == Some(part)
                    })
                })
                .and_then(|d| d.text.clone()),
        ),
        None => (0, None),
    };
    let Some((op_id, answer_text)) = ({
        let Some(written) = state.views.writing.of_mut(place, row, part) else {
            return;
        };
        written.sync_from_edit(None);
        written.debounce_at = None;
        if written.queue.is_synced() && written.answer_text() == kept {
            written.confirmed = kept;
            written.confirmed_rev = content_rev;
            return;
        }
        written
            .queue
            .begin_send()
            .map(|flight| (flight.id.clone(), flight.op.clone()))
    }) else {
        return;
    };
    let answer = ViewAnswer {
        part: Some(part.to_owned()),
        row: (!row.is_empty()).then(|| row.to_owned()),
        text: answer_text.clone(),
        ..Default::default()
    };
    let place = place.clone();
    let (desktop_id, tile_id) = (place.desktop.clone(), place.tile.clone());
    let (row_key, part_key) = (row.to_owned(), part.to_owned());
    state.ask(
        move |request_id| ViewAnswerMessage {
            request_id,
            desktop_id,
            tile_id,
            answer,
            ..ViewAnswerMessage::new()
        },
        move |state, answer, tx| {
            let parsed = answer.parse::<ViewAnswerResultMessage>();
            let waiting_send = state.views.writing.sends_after_save.contains(&place);
            let (refused, flush_next, ready_to_send) = match parsed {
                Some(r) if r.success => {
                    let rev = content_of(state, &place).map_or(content_rev, |c| c.revision);
                    let mut more = false;
                    if let Some(written) = state.views.writing.of_mut(&place, &row_key, &part_key) {
                        if written.queue.ack(&op_id, rev as i64).is_some() {
                            written.confirmed = answer_text.clone();
                            written.confirmed_rev = rev;
                        }
                        more = written.queue.has_ready_to_send()
                            && (written.debounce_at.is_none() || waiting_send)
                            && state.facts.connection == Connection::Connected;
                    }
                    let send_now = !more
                        && !state.views.writing.has_pending(&place)
                        && state.views.writing.sends_after_save.remove(&place);
                    (None, more, send_now)
                }
                Some(r) => {
                    let why = r
                        .error
                        .unwrap_or_else(|| "the daemon refused the answer".into());
                    let mut more = false;
                    if let Some(written) = state.views.writing.of_mut(&place, &row_key, &part_key) {
                        let outcome = written.queue.on_refused(Some(&op_id), why.clone());
                        more = outcome == Some(RefusalOutcome::Retry)
                            && (written.debounce_at.is_none() || waiting_send)
                            && state.facts.connection == Connection::Connected;
                    }
                    if !more {
                        state.views.writing.sends_after_save.remove(&place);
                    }
                    (Some(why), more, false)
                }
                None => {
                    if let Some(written) = state.views.writing.of_mut(&place, &row_key, &part_key) {
                        written.queue.on_transport_lost(&op_id);
                    }
                    state.views.writing.sends_after_save.remove(&place);
                    (
                        Some("the daemon did not answer, so the answer may not be kept".into()),
                        false,
                        false,
                    )
                }
            };
            state.views.refused(&place, refused);
            if flush_next {
                keep_written(state, &place, (&row_key, &part_key), tx);
            } else if ready_to_send {
                send(state, &place, tx);
            }
        },
        tx,
    );
}

pub(crate) fn keep_paused(state: &mut State, now: f64, tx: &mut Tx) {
    let focused = tx.focused().map(str::to_owned);
    let mut reconciled_changed = false;
    for (place, edits) in &mut state.views.writing.edits {
        for written in edits.values_mut() {
            written.sync_from_edit(Some(now + PAUSE));
        }
        edits.retain(|(row, part), written| {
            if focused.as_deref() == Some(written.field.as_str()) || !written.queue.is_synced() {
                return true;
            }
            let Some(content) = state.facts.tile_contents.get(place) else {
                return true;
            };
            let kept = content
                .message
                .answers
                .as_ref()
                .and_then(|a| {
                    a.drafts.iter().find(|d| {
                        d.row.as_deref().unwrap_or_default() == row
                            && d.part.as_deref() == Some(part.as_str())
                    })
                })
                .and_then(|d| d.text.as_deref());
            let mine = written.answer_text();
            if kept == mine.as_deref() {
                return false;
            }
            if content.revision != written.confirmed_rev && kept != written.confirmed.as_deref() {
                reconciled_changed = true;
                return false;
            }
            true
        });
    }
    if reconciled_changed {
        state.views.revision += 1;
    }
    if state.facts.connection != Connection::Connected {
        return;
    }
    let mut due = Vec::new();
    let mut wake = f64::INFINITY;
    for (place, edits) in &mut state.views.writing.edits {
        for ((row, part), written) in edits {
            if !written.queue.has_ready_to_send() {
                written.debounce_at = None;
                continue;
            }
            match written.debounce_at {
                Some(at) if now >= at => {
                    written.debounce_at = None;
                    due.push((place.clone(), row.clone(), part.clone()));
                }
                Some(at) => {
                    wake = wake.min(at);
                }
                None => {
                    written.debounce_at = Some(now + PAUSE);
                    wake = wake.min(now + PAUSE);
                }
            }
        }
    }
    for (place, row, part) in due {
        keep_written(state, &place, (&row, &part), tx);
    }
    if wake.is_finite() {
        tx.wake_at(wake);
    }
}

pub(crate) fn give(state: &mut State, place: &TileKey, answer: ViewAnswer, tx: &mut Tx) {
    let place = place.clone();
    let (desktop_id, tile_id) = (place.desktop.clone(), place.tile.clone());
    state.ask(
        move |request_id| ViewAnswerMessage {
            request_id,
            desktop_id,
            tile_id,
            answer,
            ..ViewAnswerMessage::new()
        },
        move |state, answer, _| {
            let refused = match answer.parse::<ViewAnswerResultMessage>() {
                Some(r) if r.success => None,
                Some(r) => Some(
                    r.error
                        .unwrap_or_else(|| "the daemon refused the answer".into()),
                ),
                None => Some("the daemon did not answer, so the answer may not be kept".into()),
            };
            state.views.refused(&place, refused);
        },
        tx,
    );
}

pub(crate) fn choose_file(place: &TileKey, at: (String, String), tx: &mut Tx) {
    let place = place.clone();
    let options = FileDialogOptions {
        title: "Choose a file for your answer".into(),
        ..FileDialogOptions::default()
    };
    tx.open_file(options, move |state: &mut State, chosen, tx| match chosen {
        Ok(Some(path)) => upload(state, &place, at.clone(), path, tx),
        Ok(None) => {}
        Err(why) => (state.views).refused(&place, Some(format!("Cannot choose a file: {why}"))),
    });
}

fn upload(state: &mut State, place: &TileKey, at: (String, String), path: PathBuf, tx: &mut Tx) {
    let name = attach::file_name(&path);
    let size = match attach::file_size(&path, &name) {
        Ok(size) => size,
        Err(why) => return state.views.refused(place, Some(why)),
    };
    let Some(owner) = (content_of(state, place).and_then(|c| c.message.answers.as_ref()))
        .map(|a| a.owner.clone())
    else {
        let why = "the home has not said where the view keeps its files".to_owned();
        return state
            .views
            .refused(place, Some(format!("Cannot attach {name}: {why}")));
    };
    let id = uuid::Uuid::new_v4().to_string();
    let chosen = Chosen {
        id: id.clone(),
        name: name.clone(),
        path,
        uploaded: false,
        failed: None,
    };
    let replaced =
        (state.views.choosing.files.entry(place.clone()).or_default()).insert(at, chosen);
    state.views.revision += 1;
    if let Some(replaced) = replaced.filter(|r| r.failed.is_some()) {
        discard(state, replaced.id, tx);
    }
    let i = id.clone();
    let wanted = Box::new(move |state: &State| state.views.choosing.chosen(&i).is_some());
    let i = id.clone();
    let read = Box::new(
        move |state: &State, offset: u64| match state.views.choosing.chosen(&i) {
            Some((_, _, chosen)) => attach::read_chunk(&chosen.path, offset),
            None => Err("the file is no longer chosen".to_owned()),
        },
    );
    let i = id.clone();
    let ended = Box::new(move |state: &mut State, how: Uploaded, tx: &mut Tx| {
        let chosen_at =
            (state.views.choosing.chosen(&i)).map(|(place, at, _)| (place.clone(), at.clone()));
        match (how, chosen_at) {
            (Uploaded::Done, Some((place, at))) => {
                if let Some(chosen) = state.views.choosing.of_mut(&place, (&at.0, &at.1)) {
                    chosen.uploaded = true;
                }
                let answer = ViewAnswer {
                    part: Some(at.1.clone()),
                    row: (!at.0.is_empty()).then(|| at.0.clone()),
                    attachments: Some(vec![i.clone()]),
                    ..Default::default()
                };
                give(state, &place, answer, tx);
                uploaded(state, &place, tx);
            }
            (Uploaded::Failed(why), Some((place, at))) => {
                failed(state, &place, &at, why);
                uploaded(state, &place, tx);
            }
            _ => discard(state, i.clone(), tx),
        }
    });
    let chunked = attach::Chunked {
        owner,
        id,
        name,
        size,
        wanted,
        read,
        ended,
    };
    attach::upload(state, Rc::new(chunked), 0, tx);
}

fn failed(state: &mut State, place: &TileKey, (row, part): &(String, String), why: String) {
    if let Some(chosen) = state.views.choosing.of_mut(place, (row, part)) {
        chosen.failed = Some(why);
        state.views.revision += 1;
    }
}

fn discard(state: &mut State, id: String, tx: &mut Tx) {
    state.ask(
        |request_id| AttachmentDiscardMessage {
            request_id: Some(request_id),
            attachment_id: id,
            ..AttachmentDiscardMessage::new()
        },
        |_, _, _| {},
        tx,
    );
}

pub(crate) fn step(state: &mut State, place: &TileKey, row: String, step: &str, tx: &mut Tx) {
    let answer = ViewAnswer {
        row: Some(row),
        step: Some(step.to_owned()),
        ..Default::default()
    };
    give(state, place, answer, tx);
}

pub(crate) fn remove_file(
    state: &mut State,
    place: &TileKey,
    (row, part): (String, String),
    tx: &mut Tx,
) {
    let removed = (state.views.choosing.files.get_mut(place))
        .and_then(|files| files.remove(&(row.clone(), part.clone())));
    state.views.revision += 1;
    let answering = removed.as_ref().is_some_and(|r| r.uploaded);
    if let Some(removed) = removed.filter(|r| r.failed.is_some()) {
        discard(state, removed.id, tx);
    }
    let kept = answering
        || (content_of(state, place).and_then(|c| c.message.answers.as_ref())).is_some_and(|a| {
            a.drafts.iter().any(|d| {
                d.row.as_deref().unwrap_or_default() == row
                    && d.part.as_deref() == Some(part.as_str())
                    && d.attachments.is_some()
            })
        });
    if kept {
        let answer = ViewAnswer {
            part: Some(part),
            row: (!row.is_empty()).then_some(row),
            ..Default::default()
        };
        give(state, place, answer, tx);
    }
    uploaded(state, place, tx);
}

fn uploaded(state: &mut State, place: &TileKey, tx: &mut Tx) {
    let choosing = &mut state.views.choosing;
    if choosing.uploading(place) || !choosing.sends_after_upload.remove(place) {
        return;
    }
    let failed = (choosing
        .files
        .get(place)
        .into_iter()
        .flat_map(|f| f.values()))
    .any(|c| c.failed.is_some());
    if !failed {
        send(state, place, tx);
    }
}

pub(crate) fn send(state: &mut State, place: &TileKey, tx: &mut Tx) {
    if state.views.choosing.uploading(place) {
        state
            .views
            .choosing
            .sends_after_upload
            .insert(place.clone());
        return;
    }
    let writing: Vec<(String, String)> = (state.views.writing.edits.get(place))
        .map(|edits| edits.keys().cloned().collect())
        .unwrap_or_default();
    for (row, part) in writing {
        if let Some(written) = state.views.writing.of_mut(place, &row, &part) {
            written.queue.resume();
        }
        keep_written(state, place, (&row, &part), tx);
    }
    if state.views.writing.has_pending(place) {
        state.views.writing.sends_after_save.insert(place.clone());
        return;
    }
    let place = place.clone();
    let (desktop_id, tile_id) = (place.desktop.clone(), place.tile.clone());
    state.ask(
        move |request_id| ViewSendMessage {
            request_id,
            desktop_id,
            tile_id,
            ..ViewSendMessage::new()
        },
        move |state, answer, _| {
            let refused = match answer.parse::<ViewSendResultMessage>() {
                Some(r) if r.success => None,
                Some(r) => Some(
                    r.error
                        .unwrap_or_else(|| "the daemon refused to send".into()),
                ),
                None => Some("the daemon did not answer, so the answers may not have gone".into()),
            };
            state.views.refused(&place, refused);
        },
        tx,
    );
}
