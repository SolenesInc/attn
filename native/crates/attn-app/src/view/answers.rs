//! A view's answers: what the user answered, as the home keeps it, the text they are writing,
//! and the calls that give answers and send them to the agent that opened the view.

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

pub(crate) const KEPT: &str = "kept";
pub(crate) const SKIPPED: &str = "skipped";

/// The text a window is writing into a view's questions, by tile, then by row and question.
#[derive(Default)]
pub(crate) struct Writing {
    edits: HashMap<TileKey, HashMap<(String, String), Written>>,
}

/// Text being written into a question, and the `Value:` text the view gave the question; the
/// text last given to the home, and the text waiting for writing to pause before it is given.
struct Written {
    field: String,
    edit: TextEdit,
    value: Option<String>,
    given: Option<String>,
    pending: Option<(String, f64)>,
    saving: u64,
    saved_at: u64,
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
            .or_insert_with(|| Written {
                field: field.to_owned(),
                edit: TextEdit::new(starting),
                value,
                given: Some(starting.to_owned()),
                pending: None,
                saving: 0,
                saved_at: 0,
            });
        written.field = field.to_owned();
        &mut written.edit
    }

    fn of_mut(&mut self, place: &TileKey, row: &str, part: &str) -> Option<&mut Written> {
        self.edits
            .get_mut(place)?
            .get_mut(&(row.to_owned(), part.to_owned()))
    }

    /// The answer the text written into `part` of `row` gives: the text, or none when it reads
    /// as the question's `Value:` text, or is blank where the question has none.
    fn answer(&self, place: &TileKey, row: &str, part: &str) -> Option<ViewAnswer> {
        let written = self
            .edits
            .get(place)?
            .get(&(row.to_owned(), part.to_owned()))?;
        Some(ViewAnswer {
            part: Some(part.to_owned()),
            row: (!row.is_empty()).then(|| row.to_owned()),
            text: written.answer_text(),
            ..Default::default()
        })
    }

    pub(super) fn follow_moves(&mut self, moves: &[(TileKey, TileKey)]) {
        super::carry(&mut self.edits, moves);
    }

    pub(crate) fn keep_only(&mut self, places: &std::collections::HashSet<TileKey>) {
        self.edits.retain(|place, _| places.contains(place));
    }
}

/// A file the user chose for a question-file, from when they choose it until the home keeps it.
pub(crate) struct Chosen {
    pub(crate) id: String,
    pub(crate) name: String,
    path: PathBuf,
    uploaded: bool,
    pub(crate) failed: Option<String>,
}

/// The files a window is uploading into each tile's file questions, by tile, then by row and
/// question.
#[derive(Default)]
pub(crate) struct Choosing {
    files: HashMap<TileKey, HashMap<(String, String), Chosen>>,
    /// The tiles whose Send waits for their files to finish uploading.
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

    /// The file `id`, while it is still chosen for a question: the tile, the row and the
    /// question it answers, and the file.
    fn chosen(&self, id: &str) -> Option<(&TileKey, &(String, String), &Chosen)> {
        (self.files.iter())
            .flat_map(|(place, files)| files.iter().map(move |(at, c)| (place, at, c)))
            .find(|(_, _, c)| c.id == id)
    }

    /// Whether a file chosen in the tile at `place` is still uploading.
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

/// The answers a part holds and gives: the home's drafts, the text being written and the files
/// being uploaded, and the row of an `each` or `one-by-one` the part is in.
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

    /// The answers inside the row `row`.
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

    /// What the user did with the row `row` of a `one-by-one`: kept or skipped.
    pub(crate) fn step(&self, row: &str) -> Option<&'a str> {
        self.draft(row, None)?.step.as_deref()
    }

    pub(crate) fn picked(&self, part: &str) -> &'a [String] {
        self.draft(self.row(), Some(part))
            .and_then(|d| d.picked.as_deref())
            .unwrap_or_default()
    }

    /// The text the user gave `part` in the row `row`, as the home keeps it.
    pub(crate) fn text_in(&self, row: &str, part: &str) -> Option<&'a str> {
        self.draft(row, Some(part))?.text.as_deref()
    }

    /// The text being written into `part`, or else the one the home keeps.
    pub(crate) fn written(&self, part: &str) -> Option<TextEdit> {
        let row = self.row();
        (self.tiles.writing.of(self.place, row, part).cloned())
            .or_else(|| self.text_in(row, part).map(TextEdit::new))
    }

    /// The files the home keeps as the answer to `part`.
    pub(crate) fn files(&self, part: &str) -> Vec<&'a Attachment> {
        let (Some(kept), Some(draft)) = (self.kept, self.draft(self.row(), Some(part))) else {
            return Vec::new();
        };
        (draft.attachments.iter().flatten())
            .filter_map(|id| kept.files.iter().find(|f| f.id == *id))
            .collect()
    }

    /// The file the user chose for `part` while the home does not keep it yet.
    pub(crate) fn choosing(&self, part: &str) -> Option<&'a Chosen> {
        let chosen = (self.tiles.choosing).of(self.place, (self.row(), part))?;
        let kept = self.files(part).iter().any(|f| f.id == chosen.id);
        (!kept).then_some(chosen)
    }

    /// Takes the file off `part`'s answer, whether the home keeps it or it is still uploading.
    pub(crate) fn remove(&self, part: &str) -> impl Fn(&mut State, &mut Tx) + 'static {
        let (place, at) = (self.place.clone(), (self.row().to_owned(), part.to_owned()));
        move |state: &mut State, tx: &mut Tx| remove_file(state, &place, at.clone(), tx)
    }

    /// Asks which file answers `part`, and uploads it to the home once chosen.
    pub(crate) fn choose(&self, part: &str) -> impl Fn(&mut State, &mut Tx) + 'static {
        let (place, at) = (self.place.clone(), (self.row().to_owned(), part.to_owned()));
        move |_: &mut State, tx: &mut Tx| choose_file(&place, at.clone(), tx)
    }

    /// The answers the home keeps outside any row, by the name they answer, as a script gave
    /// them.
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

    /// When the user last sent the view's answers.
    pub(crate) fn sent(&self) -> Option<&'a ViewSent> {
        self.kept?.sent.as_ref()
    }

    /// Picks `label` of `part`: the one answer of a question, or one more of a question-multi,
    /// where picking it again takes it back.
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

    /// Where the text the user writes into `part` lives while they write it, starting from
    /// `starting`; `value` is the question's `Value:` text.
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

    /// Keeps the text the user wrote into `part` once they leave it.
    pub(crate) fn wrote(&self, part: &str) -> impl Fn(&mut State, &mut Tx) + 'static {
        let (place, row, part) = (self.place.clone(), self.row().to_owned(), part.to_owned());
        move |state: &mut State, tx: &mut Tx| keep_written(state, &place, (&row, &part), tx)
    }
}

/// The content the tile at `place` shows.
pub(crate) fn content_of<'a>(
    state: &'a State,
    place: &TileKey,
) -> Option<&'a attn_client::TileContent> {
    state.facts.tile_contents.get(place)
}

/// Gives the home the text written into `part` of `row` when it is not the answer it keeps.
fn keep_written(state: &mut State, place: &TileKey, (row, part): (&str, &str), tx: &mut Tx) {
    let Some(answer) = state.views.writing.answer(place, row, part) else {
        return;
    };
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
    let Some(written) = state.views.writing.of_mut(place, row, part) else {
        return;
    };
    let sent_text = written.edit.text.clone();
    written.given = Some(sent_text.clone());
    written.pending = None;
    written.saved_at = content_rev;
    if written.saving == 0 && answer.text == kept {
        return;
    }
    written.saving += 1;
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
        move |state, answer, _| {
            let parsed = answer.parse::<ViewAnswerResultMessage>();
            if let Some(written) = state.views.writing.of_mut(&place, &row_key, &part_key) {
                written.saving = written.saving.saturating_sub(1);
                if parsed.is_none() && written.given.as_deref() == Some(sent_text.as_str()) {
                    written.given = None;
                }
            }
            let refused = match parsed {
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

/// Gives the home the text written into each question once writing has paused for `PAUSE`, so
/// an app that ends while a field still holds the keyboard keeps what was written, and wakes the
/// window when the next is due. Also reconciles unfocused saved entries against daemon drafts.
/// While the daemon is away nothing is due: the connection coming back runs the poll again.
pub(crate) fn keep_paused(state: &mut State, now: f64, tx: &mut Tx) {
    let focused = tx.focused().map(str::to_owned);
    let mut reconciled_changed = false;
    for (place, edits) in &mut state.views.writing.edits {
        edits.retain(|(row, part), written| {
            if focused.as_deref() == Some(written.field.as_str())
                || written.saving > 0
                || written.given.as_deref() != Some(written.edit.text.as_str())
            {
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
            if content.revision != written.saved_at {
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
            let text = &written.edit.text;
            if written.given.as_deref() == Some(text.as_str()) {
                written.pending = None;
                continue;
            }
            match &written.pending {
                Some((pending, at)) if pending == text => {
                    if now >= *at {
                        due.push((place.clone(), row.clone(), part.clone()));
                    } else {
                        wake = wake.min(*at);
                    }
                }
                _ => {
                    written.pending = Some((text.clone(), now + PAUSE));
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

/// Gives `answer` to the home, which keeps it as a draft at once.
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

/// Asks which file answers `part` of `row`, and uploads it to the home once chosen.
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

/// Has the home forget a file no answer will name.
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

/// What the user did with the row `row` of a `one-by-one`.
pub(crate) fn step(state: &mut State, place: &TileKey, row: String, step: &str, tx: &mut Tx) {
    let answer = ViewAnswer {
        row: Some(row),
        step: Some(step.to_owned()),
        ..Default::default()
    };
    give(state, place, answer, tx);
}

/// Takes the file off `part` of `row`: forgets the one still uploading, and has the home take
/// back the answer it keeps.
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

/// Sends the tile's answers when its Send waited for uploads, and the last one has ended; a file
/// that could not be attached holds the send, and says why on the tile.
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

/// Sends the view's answers to the agent that opened it, with the text still being written,
/// once the files still uploading are in.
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
        keep_written(state, place, (&row, &part), tx);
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
