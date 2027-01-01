use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::sync::Arc;

use attn_client::{Chat, Row, RowKind};
use attn_protocol::{
    ChatContinueMessage, ChatDismissFailureMessage, ChatModelMessage, ChatPicture, ChatSendMessage,
    ChatStopMessage, ChatStopTarget,
};
use attn_ui::Tokens;
use attn_ui::blocks::{
    ActionTone, Block, CHAT_MEASURE, Chipped, ComposerTop, Popover, Waiting, WaitingAs,
    chat_command_drawer, chat_command_row, chat_composer_card, chat_composer_offer, chat_dock,
    chat_failure_bar, chat_field, chat_icon_action, chat_queue_tray, chat_stash_drawer,
    chat_stash_row, chat_stash_shoulder, chat_stopping_action, chat_writing_area,
};
use attn_ui::glyph;
use attn_ui::icon;
use attn_ui::system::{
    Button, FieldState, IconSize, ListRow, Look, Size, TextInput, Type, icon_button, keys_hint,
    line_box, words,
};
use rune::{El, Key, KeyEvent, Mark, Pixels, ScrollSpec, TextEdit, Tx, col};
use rune_kit::{Placement, ScrollBar};
use serde::Deserialize;
use serde_json::Value;

use super::composer_md::Chip;
use super::failure::LimitPeriod;
use super::place::{self, Away, Sent, Start};
use super::{Tile, Tiles, composer_md, files, restore};
use crate::State;
use crate::accounts::Harness;
use crate::draft_keeping::Kept;
use crate::harness::catalog::CHAT_KIND;
use crate::markdown::images;
use crate::requests::{Answer, Failure};
use crate::settings::catalogs;
use crate::settings::chat::{StartOffer, StartTaken};
use crate::settings::route::providers::{self, Availability};
use crate::settings::{Route, RouteHarness, RouteTarget, Rules};
use crate::sync_queue::PendingMutations;

const STOP_CLICK_GUARD_MS: i64 = 500;
const MAX_STASH: usize = 32;
const MAX_HISTORY: usize = 200;
const STASH_SNIPPET_CHARS: usize = 90;

const CODE_MARK_CHORD: &str = "mod+e";
const STRIKE_MARK_CHORD: &str = "mod+shift+x";
const QUEUE_CHORD: &str = "mod+enter";
pub(super) struct StashEntry {
    id: u64,
    message: Message,
    thumbnails: HashMap<String, Pixels>,
}

pub(super) struct StashMenu {
    pub(super) session: String,
    pub(super) pane: String,
    pub(super) highlighted: usize,
}

#[derive(Clone)]
pub(super) struct HistoryNav {
    index: usize,
    saved_draft: String,
    loaded: String,
}

pub(super) struct HistoryPopover {
    pub(super) session: String,
    pub(super) pane: String,
    pub(super) query: TextEdit,
    pub(super) highlighted: usize,
}

/// A picture of a chat, with its bytes when this app pasted it.
#[derive(Clone)]
pub(super) struct Held {
    pub(super) picture: ChatPicture,
    pub(super) png: Option<Arc<[u8]>>,
}

impl From<ChatPicture> for Held {
    fn from(picture: ChatPicture) -> Held {
        Held { picture, png: None }
    }
}

#[derive(Clone)]
pub(super) struct Attached {
    pub(super) number: usize,
    pub(super) held: Held,
}

#[derive(Clone, Default)]
pub(super) struct Message {
    text: String,
    pub(super) pictures: Vec<Held>,
    files: Vec<files::Attached>,
    after_turn: bool,
    send_anyway: bool,
    /// Where it goes on from, unless that is the chat's latest place.
    from: Option<Start>,
}

struct Attempt {
    pick: (Harness, String),
    checking: bool,
}

impl Attempt {
    fn current(&self, state: &State, session: &str) -> bool {
        state.facts.connection == attn_client::Connection::Connected
            && picked(state, session).as_ref() == Some(&self.pick)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RefusedPress {
    sentence: String,
    details: Option<String>,
    open: bool,
}

pub(crate) struct Talk {
    pub(super) draft: TextEdit,
    /// Every picture pasted since the last send. The chips in `draft` say which of them go.
    pub(super) pictures: Vec<Attached>,
    pub(super) files: Vec<files::Attached>,
    pub(super) uploading: HashSet<String>,
    pub(super) awaiting_uploads: VecDeque<Message>,
    pending_sends: PendingMutations<Message>,
    attempt: Option<Attempt>,
    /// The limit whose warning the person closed. Until it resets, a message goes without another.
    closed_limit: Option<LimitPeriod>,
    /// The press in this chat that did not work, until dismissed or the next action in this chat.
    refused: Option<RefusedPress>,
    /// The standing failure last seen for this chat, so a new failure takes back uploading messages.
    seen_failure: Option<String>,
    /// The sends from another place, until the chat went on there or gave the words back.
    moves: Vec<String>,
    pub(super) writing: bool,
    set_up_on_open: bool,
    stop_pending: bool,
    stop_guard_until_ms: Option<i64>,
    history: Vec<String>,
    pub(super) history_nav: Option<HistoryNav>,
    slash_index: usize,
    caret_after_typing: Option<usize>,
    pub(super) away: Option<Away>,
    pub(super) sent: Option<Sent>,
    pub(super) tree_open: bool,
    pub(super) escaped_at: Option<i64>,
    pub(super) keeping: crate::draft_keeping::Keeping,
    pub(crate) start_taken: Option<StartTaken>,
}

impl Default for Talk {
    fn default() -> Self {
        Self {
            draft: composer_md::new_draft(),
            pictures: Vec::new(),
            files: Vec::new(),
            uploading: HashSet::new(),
            awaiting_uploads: VecDeque::new(),
            pending_sends: PendingMutations::new(0, 1),
            attempt: None,
            closed_limit: None,
            refused: None,
            seen_failure: None,
            moves: Vec::new(),
            writing: false,
            set_up_on_open: false,
            stop_pending: false,
            stop_guard_until_ms: None,
            history: Vec::new(),
            history_nav: None,
            slash_index: 0,
            caret_after_typing: None,
            away: None,
            sent: None,
            tree_open: false,
            escaped_at: None,
            keeping: crate::draft_keeping::Keeping::default(),
            start_taken: None,
        }
    }
}

impl Talk {
    pub(super) fn type_from_outside_the_composer(&mut self, text: &str) {
        self.draft.insert(text);
        self.caret_after_typing = Some(self.draft.focus);
    }

    pub(super) fn attached(&self) -> Vec<Attached> {
        let mut attached: Vec<Attached> = (self.pictures.iter())
            .filter(|at| (self.draft.pills()).any(|(_, id)| id == at.held.picture.id))
            .cloned()
            .collect();
        attached.sort_by_key(|held| held.number);
        attached
    }

    fn drop_empty_attempt(&mut self) {
        if self.attempt.is_some() && !composer_md::has_message(&self.draft) {
            self.attempt = None;
        }
    }

    fn remove_chip(&mut self, id: &str) {
        composer_md::remove_chip(&mut self.draft, id);
        self.drop_empty_attempt();
    }

    pub(super) fn forget_typing(&mut self) {
        self.attempt = None;
        self.history_nav = None;
        self.slash_index = 0;
        self.caret_after_typing = None;
    }

    /// The pictures and files of every message not sent yet that have not reached the agent's side.
    pub(super) fn coming_files(&self) -> impl Iterator<Item = &files::Attached> {
        (self.files.iter())
            .chain(
                self.awaiting_uploads
                    .iter()
                    .flat_map(|message| &message.files),
            )
            .filter(|file| file.path.is_none())
    }

    pub(super) fn awaits_an_answer(&self) -> bool {
        (self.pending_sends.in_flight()).is_some_and(|flight| flight.dispatched)
    }

    pub(super) fn has_pending_sends(&self) -> bool {
        self.pending_sends.has_pending()
    }

    pub(super) fn left_profile(&mut self) {
        self.pending_sends.on_disconnected();
    }

    /// A composer with `draft` and the pictures and files of this one.
    pub(super) fn with_draft(&self, draft: TextEdit) -> Talk {
        Talk {
            draft,
            pictures: self.pictures.clone(),
            files: self.files.clone(),
            uploading: self.uploading.clone(),
            ..Talk::default()
        }
    }

    /// Takes over the composer another window held for the chat, before anything typed here that
    /// the daemon does not have.
    pub(super) fn take_over(&mut self, held: Talk) {
        self.leave_place();
        let typed = match self.holds_unsaved() {
            true => self.composed(),
            false => Message::default(),
        };
        let mine = std::mem::replace(self, held);
        self.pending_sends.take_over(mine.pending_sends);
        self.uploading.extend(mine.uploading);
        self.awaiting_uploads.extend(mine.awaiting_uploads);
        self.seen_failure = mine.seen_failure.or(self.seen_failure.take());
        self.moves.extend(mine.moves);
        self.draft.focused = mine.draft.focused;
        self.writing = mine.writing;
        self.tree_open = mine.tree_open;
        self.set_up_on_open = mine.set_up_on_open;
        if !typed.says_nothing() {
            let held = self.composed();
            self.compose([held, typed]);
        }
        self.forget_typing();
    }

    pub(super) fn waiting_messages(&self) -> impl Iterator<Item = &Message> {
        let held_back = (self.pending_sends.in_flight()).filter(|flight| !flight.dispatched);
        (held_back.map(|flight| &flight.op).into_iter())
            .chain(self.pending_sends.queued())
            .chain(&self.awaiting_uploads)
    }

    pub(super) fn composed(&self) -> Message {
        self.composed_of(self.attached(), self.attached_files())
    }

    /// The message that a send makes of the words with these of its pictures and files.
    fn composed_of(&self, pictures: Vec<Attached>, files: Vec<files::Attached>) -> Message {
        let pictures: Vec<Held> = pictures.into_iter().map(|at| at.held).collect();
        let is_picture = |id: &str| pictures.iter().any(|held| held.picture.id == id);
        let text = match composer_md::holds_only_pictures(&self.draft, is_picture) {
            true => String::new(),
            false => {
                let pictures = (pictures.iter().enumerate())
                    .map(|(i, held)| Chip::picture(&held.picture.id, i + 1, i + 1));
                let files = files.iter().map(|file| Chip::file(&file.id, &file.name));
                composer_md::to_markdown(&self.draft, &pictures.chain(files).collect::<Vec<_>>())
            }
        };
        Message {
            text,
            pictures,
            files,
            ..Message::default()
        }
    }

    /// The Markdown that a send gives the agent when only these pictures and files go.
    pub(super) fn sent_markdown(
        &self,
        pictures: Vec<Attached>,
        files: Vec<files::Attached>,
    ) -> String {
        let mut message = self.composed_of(pictures, files);
        message.name_paths();
        message.text
    }

    pub(super) fn compose_from(&mut self, markdown: String, pictures: Vec<Held>) {
        self.compose([Message {
            text: markdown,
            pictures,
            ..Message::default()
        }]);
    }

    fn held_behind_files(&self) -> impl Iterator<Item = &Message> {
        (self.awaiting_uploads.iter())
            .skip_while(|message| message.files.iter().all(|file| file.path.is_some()))
    }

    pub(super) fn attached_files(&self) -> Vec<files::Attached> {
        (self.files.iter())
            .filter(|file| self.draft.pills().any(|(_, id)| id == file.id))
            .cloned()
            .collect()
    }

    fn load(&mut self, entry: &str) -> String {
        self.compose([Message {
            text: entry.to_owned(),
            ..Message::default()
        }]);
        self.draft.text.clone()
    }

    pub(super) fn compose(&mut self, messages: impl IntoIterator<Item = Message>) {
        let mut rebuilt = composer_md::Rebuilt::default();
        let mut number = 0;
        for mut message in messages {
            if message.says_nothing() {
                continue;
            }
            let chips = message.chips(number);
            rebuilt.add(&message.text, &chips);
            for held in message.pictures {
                number += 1;
                (self.pictures).retain(|at| at.held.picture.id != held.picture.id);
                self.pictures.push(Attached { number, held });
            }
            for file in message.files {
                self.files.retain(|held| held.id != file.id);
                self.files.push(file);
            }
        }
        rebuilt.into_draft(&mut self.draft);
        self.attempt = None;
    }
}

impl Message {
    /// What a row or a waiting message of the chat says.
    pub(super) fn said_in(row: &Value) -> Message {
        let text = row.get("text").and_then(Value::as_str);
        Message {
            text: text.unwrap_or_default().to_owned(),
            pictures: held_in(row),
            ..Message::default()
        }
    }

    pub(super) fn says_nothing(&self) -> bool {
        self.text.is_empty() && self.pictures.is_empty() && self.files.is_empty()
    }

    fn changes_the_model(&self) -> bool {
        matches!(
            self.text.split_whitespace().next(),
            Some("/model" | "/effort")
        )
    }

    fn words(&self) -> String {
        let mut names = composer_md::picture_names(self.pictures.len());
        names.extend(self.files.iter().map(|f| composer_md::file_named(&f.id)));
        composer_md::words_alone(&self.text, &names)
    }

    /// A chip for each picture and file, with the pictures numbered after the `before` ones of
    /// earlier messages. A file the words name by its path becomes one of the message's files.
    fn chips(&mut self, before: usize) -> Vec<Chip> {
        let pictures = (self.pictures.iter().enumerate())
            .map(|(i, held)| Chip::picture(&held.picture.id, i + 1, before + i + 1));
        let files = self.files.iter().map(|f| Chip::file(&f.id, &f.name));
        let mut chips: Vec<Chip> = pictures.chain(files).collect();
        for named in files::named_in(&self.text) {
            let said = &self.text[named.at.clone()];
            if chips.iter().all(|chip| chip.named != said) {
                let file = files::Attached::arrived(&named);
                chips.push(Chip {
                    id: file.id.clone(),
                    label: file.name.clone(),
                    named: said.to_owned(),
                });
                self.files.push(file);
            }
        }
        chips
    }

    /// The message on one line, with `thumbnail` before the label of each picture it finds.
    fn line(&self, thumbnail: impl Fn(&str) -> Option<Pixels>) -> Chipped {
        let mut message = Message {
            text: one_line(&self.text),
            ..self.clone()
        };
        let mut rebuilt = composer_md::Rebuilt::default();
        let chips = message.chips(0);
        rebuilt.add(&message.text, &chips);
        let (text, chips) = rebuilt.into_line();
        Chipped {
            text,
            chips: (chips.into_iter())
                .map(|(at, id)| (at, thumbnail(&id)))
                .collect(),
        }
    }

    fn percent(&self) -> Option<u64> {
        let travelling = self.files.iter().filter(|file| file.path.is_none());
        travelling.map(|file| file.percent).min()
    }

    fn name_paths(&mut self) -> bool {
        let paths: Option<Vec<_>> = (self.files.iter())
            .map(|file| Some((composer_md::file_named(&file.id), file.path.clone()?)))
            .collect();
        let Some(paths) = paths else {
            return false;
        };
        for (named, path) in paths {
            let path = composer_md::wrap_inline_code(&path);
            self.text = self.text.replace(&named, &path);
        }
        self.files.clear();
        true
    }
}

struct SlashCommand {
    name: String,
    mark: &'static rune::Icon,
    kind: Option<&'static str>,
    description: Option<String>,
    hint: Option<String>,
}

pub(crate) fn composer_key(pane: &str) -> String {
    format!("tile.{pane}.chat.composer")
}

fn composer_card_key(pane: &str) -> String {
    format!("tile.{pane}.chat.composer.card")
}

fn stash_menu_key(pane: &str) -> String {
    format!("tile.{pane}.chat.stash_menu")
}

fn history_filter_key(pane: &str) -> String {
    format!("tile.{pane}.chat.history.filter")
}

fn status(chat: &Chat) -> Option<&str> {
    chat.state()?.get("status")?.as_str()
}

/// Whether the tile shows that the chat works. A run that has said nothing to the person yet works unseen, until a call
/// in it waits on their answer.
pub(super) fn working(chat: &Chat) -> bool {
    let silent = || {
        chat.state()
            .and_then(|state| state.get("silent")?.as_bool())
            == Some(true)
    };
    let asks = || chat.rows().any(|row| row.waits() || row.holds_waiting());
    matches!(status(chat), Some("working" | "compacting")) && (!silent() || asks())
}

pub(super) fn idle(chat: &Chat) -> bool {
    status(chat) == Some("idle")
}

pub(super) fn stopping(chat: &Chat) -> bool {
    working(chat)
        && chat
            .state()
            .and_then(|state| state.get("stoppingSince"))
            .and_then(Value::as_f64)
            .is_some()
}

fn slash_commands(chat: &Chat) -> Vec<SlashCommand> {
    let Some(items) = chat.state().and_then(|s| s.get("commands")?.as_array()) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let name = item.get("name")?.as_str()?.trim().trim_start_matches('/');
            if name.is_empty() {
                return None;
            }
            let description = item
                .get("description")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let hint = item
                .get("hint")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let (mark, kind) = match item.get("kind").and_then(Value::as_str) {
                Some("skill") => (&icon::SKILL, Some("Skill")),
                Some("command") => (&icon::TERMINAL, Some("Command")),
                _ => (&icon::SLASH, None),
            };
            Some(SlashCommand {
                name: name.to_owned(),
                mark,
                kind,
                description,
                hint,
            })
        })
        .collect()
}

fn slash_words_outside_code(draft: &TextEdit) -> Vec<Range<usize>> {
    let coded = |at: usize| {
        (draft.marks().iter()).any(|m| m.mark == Mark::Code && m.start <= at && at < m.end)
    };
    if !draft.text.contains('/') {
        return Vec::new();
    }
    (draft.paragraphs().into_iter())
        .filter(|line| line.block != rune::Block::Code)
        .flat_map(|line| {
            let mut at = line.range.start;
            (draft.text[line.range].split(char::is_whitespace))
                .map(|word| {
                    let range = at..at + word.len();
                    at = range.end;
                    at += (draft.text[at..].chars().next()).map_or(0, char::len_utf8);
                    range
                })
                .collect::<Vec<_>>()
        })
        .filter(|word| draft.text[word.clone()].starts_with('/') && !coded(word.start))
        .collect()
}

fn commands_named(chat: &Chat, draft: &TextEdit) -> Vec<Range<usize>> {
    let words = slash_words_outside_code(draft);
    if words.is_empty() {
        return words;
    }
    let commands = slash_commands(chat);
    (words.into_iter())
        .filter_map(|word| {
            let said = &draft.text[word.start + 1..word.end];
            let bare = said.trim_end_matches(['.', ',', ';', ':', '!', '?', ')']);
            let name = [said, bare]
                .into_iter()
                .find(|name| commands.iter().any(|command| command.name == *name))?;
            Some(word.start..word.start + 1 + name.len())
        })
        .collect()
}

fn slash_and_name_typed(talk: &Talk) -> Option<Range<usize>> {
    let draft = &talk.draft;
    let caret = draft.focus;
    if talk.caret_after_typing != Some(caret) || draft.anchor != caret || draft.is_composing() {
        return None;
    }
    (slash_words_outside_code(draft).into_iter())
        .find(|word| word.start < caret && caret <= word.end)
        .map(|word| word.start..caret)
}

fn active_slash_matches(chat: &Chat, talk: &Talk) -> Vec<SlashCommand> {
    let Some(typed) = slash_and_name_typed(talk) else {
        return Vec::new();
    };
    let text = &talk.draft.text;
    let starts_the_draft = text[..typed.start].trim().is_empty();
    let query = text[typed.start + 1..typed.end].to_lowercase();
    let mut matches: Vec<SlashCommand> = slash_commands(chat)
        .into_iter()
        .filter(|cmd| {
            cmd.name.to_lowercase().contains(&query)
                || starts_the_draft
                    && cmd
                        .description
                        .as_deref()
                        .is_some_and(|d| d.to_lowercase().contains(&query))
        })
        .collect();
    matches.sort_by_key(|cmd| !cmd.name.to_lowercase().starts_with(&query));
    matches
}

fn apply_slash_command(state: &mut State, pane: &str, session: &str, name: &str, tx: &mut Tx) {
    let talk = talk_of(state, session);
    let Some(typed) = slash_and_name_typed(talk) else {
        return;
    };
    talk.draft.clear_extra_carets();
    talk.draft.undo_group(|edit| {
        edit.set_selection(typed.start, typed.end);
        edit.insert(&format!("/{name}"));
        match edit.text[edit.focus..].starts_with(' ') {
            true => edit.set_caret(edit.focus + 1),
            false => edit.insert(" "),
        }
    });
    talk.history_nav = None;
    talk.slash_index = 0;
    talk.caret_after_typing = None;
    changed(state);
    tx.focus_and_reveal(composer_key(pane), false);
}

/// Whether the person stopped the last run, so that Continue would take it up again.
pub(super) fn was_stopped(chat: &Chat) -> bool {
    idle(chat)
        && chat
            .rows()
            .rev()
            .find(|row| !leaves_a_run_ended(row))
            .is_some_and(|row| {
                row.kind() == Some(RowKind::End)
                    && row.value().get("outcome").and_then(Value::as_str) == Some("interrupted")
            })
}

/// Whether `row` tells of something beside the chat's runs, such as another model.
fn leaves_a_run_ended(row: &Row) -> bool {
    match row.kind() {
        Some(RowKind::Card) => true,
        Some(RowKind::Notice) => !matches!(
            row.value().get("event").and_then(Value::as_str),
            Some("continued" | "reset" | "went_back")
        ),
        _ => false,
    }
}

pub(super) fn compacted_since_it_ended(chat: &Chat) -> bool {
    (chat.rows().rev())
        .take_while(|row| row.kind() != Some(RowKind::End))
        .any(|row| row.value().get("event").and_then(Value::as_str) == Some("compacted"))
}

pub(super) fn talk_of<'a>(state: &'a mut State, session: &str) -> &'a mut Talk {
    state
        .window
        .desk
        .chats
        .talks
        .entry(session.to_owned())
        .or_default()
}

pub(super) fn changed(state: &mut State) {
    state.window.desk.chats.revision += 1;
}

fn record_history(talk: &mut Talk, text: &str) {
    if talk.history.last().map(String::as_str) == Some(text) {
        return;
    }
    talk.history.push(text.to_owned());
    if talk.history.len() > MAX_HISTORY {
        let excess = talk.history.len() - MAX_HISTORY;
        talk.history.drain(0..excess);
    }
}

fn all_history(chat: Option<&Chat>, talk: &Talk) -> Vec<String> {
    let mut entries: Vec<String> = Vec::new();
    if let Some(chat) = chat {
        for row in chat.rows() {
            if row.kind() == Some(RowKind::User)
                && let Some(text) = row.value().get("text").and_then(Value::as_str)
            {
                let sent = super::pictures::of(row.value()).len();
                let words = composer_md::words_alone(text, &composer_md::picture_names(sent));
                if !words.is_empty() && entries.last() != Some(&words) {
                    entries.push(words);
                }
            }
        }
    }
    let overlap = (1..=talk.history.len())
        .rev()
        .find(|&k| {
            entries.len() >= k
                && entries[entries.len() - k..]
                    .iter()
                    .zip(&talk.history[..k])
                    .all(|(a, b)| a == b)
        })
        .unwrap_or(0);
    for item in &talk.history[overlap..] {
        if entries.last().map(String::as_str) != Some(item.as_str()) {
            entries.push(item.clone());
        }
    }
    entries
}

pub(super) fn send(state: &mut State, session: &str, tx: &mut Tx) {
    say(state, session, Send::Now, tx);
}

enum Send {
    Now,
    Queue,
}

enum BareCommand {
    Model,
    Effort,
}

fn bare_command(from: &Option<Start>, message: &Message) -> Option<BareCommand> {
    if from.is_some() || !message.pictures.is_empty() || !message.files.is_empty() {
        return None;
    }
    match message.text.trim() {
        "/model" => Some(BareCommand::Model),
        "/effort" => Some(BareCommand::Effort),
        _ => None,
    }
}

fn can_open_effort_picker(state: &State, target: &RouteTarget) -> bool {
    let Some((value, rules)) = (target.read)(state, &target.id) else {
        return false;
    };
    let view = crate::settings::route_view(state, &value, &rules);
    match view.effort_mode {
        crate::settings::EffortMode::Hidden | crate::settings::EffortMode::Unsupported => false,
        crate::settings::EffortMode::Levels | crate::settings::EffortMode::Pending => true,
        crate::settings::EffortMode::Free => {
            view.harness.is_some_and(|h| h.discovery)
                && (view.discovered.catalog.is_none()
                    || (value.model.is_empty() && view.default_model.is_none()))
        }
    }
}

fn clear_draft(state: &mut State, session: &str, tx: &mut Tx) {
    let talk = talk_of(state, session);
    talk.forget_typing();
    talk.draft.clear();
    talk.files = talk.attached_files();
    let left: Vec<String> = std::mem::take(&mut talk.pictures)
        .into_iter()
        .map(|at| at.held.picture.id)
        .collect();
    changed(state);
    for id in left {
        let_go(state, session, &id, tx);
    }
}

pub(super) fn close_limit(state: &mut State, session: &str, limit: LimitPeriod, tx: &mut Tx) {
    let talk = talk_of(state, session);
    talk.attempt = None;
    talk.closed_limit = Some(limit);
    changed(state);
    focus_composer(state, session, tx);
    state.tick(tx);
}

pub(super) fn refuse(
    state: &mut State,
    session: &str,
    sentence: impl Into<String>,
    details: impl Into<String>,
) {
    let sentence = sentence.into();
    let details = details.into();
    let details = (!details.is_empty() && details != sentence).then_some(details);
    talk_of(state, session).refused = Some(RefusedPress {
        sentence,
        details,
        open: false,
    });
    changed(state);
}

pub(super) fn clear_refused(state: &mut State, session: &str) -> bool {
    let cleared = state
        .window
        .desk
        .chats
        .talks
        .get_mut(session)
        .is_some_and(|talk| talk.refused.take().is_some());
    if cleared {
        changed(state);
    }
    cleared
}

pub(super) fn clear_all_refused(state: &mut State) {
    let mut cleared = false;
    for talk in state.window.desk.chats.talks.values_mut() {
        if talk.refused.take().is_some() {
            cleared = true;
        }
    }
    if cleared {
        changed(state);
    }
}

pub(super) fn close_refused(state: &mut State, session: &str, tx: &mut Tx) -> bool {
    let closed = clear_refused(state, session);
    if closed {
        focus_composer(state, session, tx);
    }
    closed
}

fn toggle_refused_details(state: &mut State, session: &str) {
    if let Some(refused) = state
        .window
        .desk
        .chats
        .talks
        .get_mut(session)
        .and_then(|talk| talk.refused.as_mut())
    {
        refused.open = !refused.open;
        changed(state);
    }
}

pub(super) fn act_or_refuse<M: serde::Serialize>(
    state: &mut State,
    session: &str,
    sentence: &'static str,
    build: impl FnOnce(String) -> M,
    ok: impl FnOnce(&mut State, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    clear_refused(state, session);
    let owner = session.to_owned();
    state.ask(
        build,
        move |state, answer, tx| match answer.outcome() {
            Ok(_) => ok(state, tx),
            Err(why) => {
                refuse(state, &owner, sentence, why);
                state.tick(tx);
            }
        },
        tx,
    );
}

fn refused_bar(pane: &str, session: &str, talk: &Talk, t: &Tokens) -> Option<El> {
    let refused = talk.refused.as_ref()?;
    let key = format!("tile.{pane}.chat.refused");
    let details = refused.details.as_ref().map(|_| {
        let session = session.to_owned();
        let label = match refused.open {
            true => "Hide details",
            false => "Details",
        };
        let toggle = Button::new(label)
            .look(Look::Quiet)
            .size(Size::Compact)
            .on_press(move |state: &mut State| toggle_refused_details(state, &session))
            .build(t);
        El::from(toggle).key(format!("{key}.details"))
    });
    let error = refused
        .details
        .clone()
        .filter(|_| refused.open)
        .map(|details| (format!("{key}.error"), details));
    let close_session = session.to_owned();
    let close = icon_button(
        format!("{key}.dismiss"),
        "Dismiss",
        &rune_kit::glyphs::CLOSE,
        IconSize::Small,
    )
    .on_press(move |state: &mut State, tx: &mut Tx| {
        close_refused(state, &close_session, tx);
        state.tick(tx);
    })
    .build(t)
    .into();
    Some(chat_failure_bar(
        key,
        refused.sentence.clone(),
        None,
        (details, error),
        Vec::new(),
        Some(close),
        t,
    ))
}

pub(super) fn dismiss_failure(state: &mut State, session: &str, tx: &mut Tx) {
    dismiss_failure_target(state, session, None, tx);
}

pub(super) fn dismiss_pick_failure(state: &mut State, session: &str, tx: &mut Tx) {
    dismiss_failure_target(state, session, Some("pick"), tx);
}

fn dismiss_failure_target(
    state: &mut State,
    session: &str,
    target: Option<&'static str>,
    tx: &mut Tx,
) {
    let of = attn_protocol::SessionID::new(session);
    act_or_refuse(
        state,
        session,
        "Could not close this card",
        |request_id| ChatDismissFailureMessage {
            request_id,
            session_id: of,
            target: target.map(str::to_owned),
            ..ChatDismissFailureMessage::new()
        },
        |_, _| {},
        tx,
    );
    focus_composer(state, session, tx);
}

pub(super) fn closed_limit(state: &State, session: &str, limit: &LimitPeriod) -> bool {
    let talk = state.window.desk.chats.talks.get(session);
    talk.is_some_and(|talk| talk.closed_limit.as_ref() == Some(limit))
}

fn say(state: &mut State, session: &str, send: Send, tx: &mut Tx) {
    clear_refused(state, session);
    let from = talk_of(state, session).start();
    let composed = talk_of(state, session).composed();
    if let Some(command) = bare_command(&from, &composed)
        && state
            .facts
            .chats
            .get(session)
            .is_some_and(|chat| super::state_line::names_a_model(chat))
        && let Some(pane) = pane_of(state, session)
    {
        clear_draft(state, session, tx);
        match command {
            BareCommand::Model => choose_model(state, (&pane, session), tx),
            BareCommand::Effort if can_open_effort_picker(state, &model_target(session)) => {
                choose_effort(state, (&pane, session), tx);
            }
            BareCommand::Effort => {
                refuse(
                    state,
                    session,
                    "Effort is not configurable for this model.",
                    "",
                );
            }
        }
        state.tick(tx);
        return;
    }
    if set_up(state, session, tx) {
        return;
    }
    let after_turn = match send {
        Send::Now => false,
        Send::Queue => true,
    };
    let mut message = Message {
        after_turn: after_turn && from.is_none(),
        from: from.clone(),
        ..composed
    };
    if message.says_nothing() {
        return;
    }
    let chats = &state.window.desk.chats;
    let chat = state.facts.chats.get(session);
    let refused = (chat.zip(chats.talks.get(session)))
        .and_then(|(chat, talk)| place::cannot_send(chat, talk, chats.tiles.get(session)));
    if let Some(why) = refused {
        refuse(state, session, why, "");
        state.tick(tx);
        return;
    }
    let conversation = chat.and_then(|chat| chat.conversation()).map(str::to_owned);
    let arrived = message.name_paths();
    let refuses = from.is_none() && super::approval::refuses_with_words(state, session);
    if !arrived && refuses {
        let said = "A file is still on its way to the agent. Send your words when it has arrived.";
        refuse(state, session, said, "");
        state.tick(tx);
        return;
    }
    if !message.changes_the_model()
        && (!refuses || !message.pictures.is_empty())
        && let Some(pick) = picked(state, session)
        && let Some((c, limit)) = super::failure::reached(state, &pick)
    {
        if !closed_limit(state, session, &LimitPeriod::of(&pick.0, c, limit)) {
            attempted(state, session, pick, false);
            return;
        }
        message.send_anyway = true;
    }
    let talk = talk_of(state, session);
    let words = message.words();
    if arrived && !words.is_empty() {
        record_history(talk, &words);
    }
    talk.take_place();
    if from.as_ref().is_none_or(|from| !from.is_edit()) {
        talk.forget_typing();
        talk.draft.clear();
    }
    talk.sent = from.clone().map(|start| Sent {
        start,
        conversation,
    });
    talk.files = talk.attached_files();
    let own: HashSet<String> = (talk.attached().into_iter())
        .map(|at| at.held.picture.id)
        .collect();
    let (stay, left): (Vec<Attached>, Vec<Attached>) = std::mem::take(&mut talk.pictures)
        .into_iter()
        .partition(|at| own.contains(&at.held.picture.id));
    talk.pictures = stay;
    let left: Vec<String> = (left.into_iter())
        .map(|at| at.held.picture.id)
        .filter(|id| message.pictures.iter().all(|held| held.picture.id != *id))
        .filter(|id| from.as_ref().is_none_or(|from| !from.holds_picture(id)))
        .collect();
    changed(state);
    for id in left {
        let_go(state, session, &id, tx);
    }
    if refuses
        && !message.text.is_empty()
        && super::approval::refuse_selected(state, session, &message.text, tx)
    {
        message.text.clear();
    }
    if !message.says_nothing() {
        if let Some(pane) = pane_of(state, session) {
            super::scroll_to_end(&pane, tx);
        }
        talk_of(state, session).awaiting_uploads.push_back(message);
        send_uploaded(state, session, tx);
    }
    state.tick(tx);
}

fn send_uploaded(state: &mut State, session: &str, tx: &mut Tx) {
    let talk = talk_of(state, session);
    while let Some(mut message) = talk.awaiting_uploads.pop_front() {
        let had_files = !message.files.is_empty();
        if (message.pictures.iter()).any(|held| talk.uploading.contains(&held.picture.id))
            || !message.name_paths()
        {
            talk.awaiting_uploads.push_front(message);
            break;
        }
        if had_files {
            record_history(talk, &message.words());
        }
        talk.pending_sends.enqueue(message);
    }
    flush_sends(state, session, tx);
}

pub(super) fn uploading(state: &mut State, session: &str, id: &str) {
    talk_of(state, session).uploading.insert(id.to_owned());
}

pub(super) fn attach(state: &mut State, session: &str, held: Held) {
    clear_refused(state, session);
    let talk = talk_of(state, session);
    let used = talk.attached();
    let number = (1..)
        .find(|n| used.iter().all(|at| at.number != *n))
        .expect("a draft holds fewer pictures than there are numbers");
    talk.writing = false;
    talk.history_nav = None;
    let label = composer_md::picture_label(number);
    composer_md::insert_chip(&mut talk.draft, &held.picture.id, &label);
    talk.pictures.push(Attached { number, held });
    changed(state);
}

pub(super) fn attach_file(state: &mut State, session: &str, file: files::Attached) {
    clear_refused(state, session);
    let talk = talk_of(state, session);
    talk.writing = false;
    talk.history_nav = None;
    composer_md::insert_chip(&mut talk.draft, &file.id, &file.name);
    talk.files.push(file);
    changed(state);
}

pub(super) fn file_changed(
    state: &mut State,
    session: &str,
    id: &str,
    change: impl FnOnce(&mut files::Attached),
) {
    let Some(talk) = state.window.desk.chats.talks.get_mut(session) else {
        return;
    };
    let awaiting = talk.awaiting_uploads.iter_mut().flat_map(|m| &mut m.files);
    if let Some(file) = (talk.files.iter_mut().chain(awaiting)).find(|file| file.id == id) {
        change(file);
        changed(state);
    }
}

pub(super) fn file_arrived(
    state: &mut State,
    session: &str,
    id: &str,
    arrived: Result<String, Failure>,
    tx: &mut Tx,
) {
    if !transfer_ended(state, session, id) {
        return;
    }
    match arrived {
        Ok(path) => file_changed(state, session, id, |file| file.path = Some(path)),
        Err(Failure::Lost(_)) => return,
        Err(Failure::Refused(why)) => file_failed(state, session, id, &why, tx),
    }
    send_uploaded(state, session, tx);
}

/// Marks a picture or file of the chat as no longer on its way. Answers whether this window still
/// holds the chat.
pub(super) fn transfer_ended(state: &mut State, session: &str, id: &str) -> bool {
    let talk = state.window.desk.chats.talks.get_mut(session);
    talk.map(|talk| talk.keeping.transfer_ended(id)).is_some()
}

fn file_failed(state: &mut State, session: &str, id: &str, why: &str, tx: &mut Tx) {
    let Some(talk) = state.window.desk.chats.talks.get_mut(session) else {
        return;
    };
    give_back_holding(talk, |message| message.files.iter().any(|f| f.id == id));
    let wanted = talk.draft.pills().any(|(_, held)| held == id);
    talk.remove_chip(id);
    let Some(at) = talk.files.iter().position(|file| file.id == id) else {
        return;
    };
    let file = talk.files.remove(at);
    changed(state);
    restore::ask(state, session, tx);
    if !wanted {
        return;
    }
    refuse(
        state,
        session,
        format!("Could not attach {}", file.name),
        why,
    );
    state.tick(tx);
}

fn take_back_button(row: &str, session: &str, file: &str, t: &Tokens) -> El {
    let (session, file) = (session.to_owned(), file.to_owned());
    icon_button(
        format!("{row}.take_back"),
        "Take back",
        glyph::UNDO,
        IconSize::Small,
    )
    .on_press(move |state: &mut State, tx: &mut Tx| {
        let talk = talk_of(state, &session);
        give_back_holding(talk, |message| message.files.iter().any(|f| f.id == file));
        changed(state);
        restore::ask(state, &session, tx);
        focus_composer(state, &session, tx);
        send_uploaded(state, &session, tx);
        state.tick(tx);
    })
    .build(t)
    .into()
}

fn give_back_holding(talk: &mut Talk, held: impl Fn(&Message) -> bool) {
    if let Some(at) = talk.awaiting_uploads.iter().position(held)
        && let Some(message) = talk.awaiting_uploads.remove(at)
    {
        give_back(talk, [message]);
    }
}

pub(super) fn focus_composer(state: &State, session: &str, tx: &mut Tx) {
    if let Some(pane) = pane_of(state, session) {
        tx.focus_and_reveal(composer_key(&pane), false);
    }
}

pub(super) fn detach(state: &mut State, session: &str, id: &str) {
    talk_of(state, session).remove_chip(id);
    changed(state);
}

fn let_go(state: &mut State, session: &str, id: &str, tx: &mut Tx) {
    let still_uploading = talk_of(state, session).uploading.remove(id);
    images::forget_chat(state, session, id);
    if !still_uploading {
        crate::uploads::discard_upload(state, id, tx);
    }
}

pub(super) fn all_uploading(state: &State) -> HashSet<String> {
    (state.window.desk.chats.talks.values())
        .flat_map(|talk| talk.uploading.iter().cloned())
        .collect()
}

pub(super) fn uploads(state: &State, session: &str, id: &str) -> bool {
    (state.window.desk.chats.talks.get(session)).is_some_and(|talk| talk.uploading.contains(id))
}

pub(super) fn uploaded(
    state: &mut State,
    session: &str,
    id: &str,
    failed: Option<String>,
    tx: &mut Tx,
) {
    let talk = talk_of(state, session);
    talk.uploading.remove(id);
    changed(state);
    let talk = talk_of(state, session);
    if let Some(why) = failed {
        give_back_holding(talk, |message| {
            (message.pictures.iter()).any(|held| held.picture.id == id)
        });
        talk.remove_chip(id);
        talk.pictures.retain(|at| at.held.picture.id != id);
        images::forget_chat(state, session, id);
        refuse(state, session, "Could not attach the picture", why);
        restore::ask(state, session, tx);
    }
    send_uploaded(state, session, tx);
}

fn send_click(state: &mut State, session: &str, tx: &mut Tx) {
    if stop_guarded(state, session) {
        return;
    }
    send(state, session, tx);
}

/// Goes on with a run that stopped. attn asks the agent anew instead of trusting what it last heard of it,
/// because the person may have put it right outside attn.
pub(super) fn continue_click(state: &mut State, session: &str, tx: &mut Tx) {
    if stop_guarded(state, session) {
        return;
    }
    continue_run(state, session, tx);
}

fn stop_guarded(state: &State, session: &str) -> bool {
    let now_ms = state.wall_ms();
    state
        .window
        .desk
        .chats
        .talks
        .get(session)
        .and_then(|talk| talk.stop_guard_until_ms)
        .is_some_and(|until| now_ms < until)
}

fn flush_sends(state: &mut State, session: &str, tx: &mut Tx) {
    let selected = &state.facts.profiles.selected;
    if state
        .window
        .desk
        .chats
        .talks
        .get(session)
        .is_some_and(|talk| !talk.kept_in().is_empty() && talk.kept_in() != *selected)
    {
        return;
    }
    let request_id = state.next_request_id();
    let Some((request, message)) = talk_of(state, session)
        .pending_sends
        .begin_send_with_id(request_id)
        .map(|flight| (flight.id.clone(), flight.op.clone()))
    else {
        return;
    };
    let then = {
        let (session, request) = (session.to_owned(), request.clone());
        let pick = picked(state, &session);
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            answered(state, &session, &request, pick, answer, tx)
        }
    };
    let pictures: Vec<String> = (message.pictures.into_iter())
        .map(|held| held.picture.id)
        .collect();
    let message = ChatSendMessage {
        request_id: request.clone(),
        session_id: attn_protocol::SessionID::new(session),
        text: message.text,
        pictures: (!pictures.is_empty()).then_some(pictures),
        after_turn: message.after_turn.then_some(true),
        send_anyway: message.send_anyway.then_some(true),
        place: message.from.as_ref().map(Start::place),
        restore_files: (message.from.as_ref())
            .is_some_and(|from| from.restores)
            .then_some(true),
        note: message.from.and_then(|from| from.summary),
        ..ChatSendMessage::new()
    };
    if message.place.is_some() {
        talk_of(state, session).moves.push(request.clone());
    }
    let scope = crate::requests::Scope {
        profile: Some(state.current_profile_gen()),
        slot: Some(crate::requests::SlotKey::ChatSend(session.to_owned())),
    };
    if !state.ask_scoped_as(request.clone(), scope, &message, then, tx) {
        talk_of(state, session)
            .pending_sends
            .on_transport_lost(&request);
    }
}

fn answered(
    state: &mut State,
    session: &str,
    request: &str,
    pick: Option<(Harness, String)>,
    answer: Answer,
    tx: &mut Tx,
) {
    let failure = |field| match &answer {
        Answer::Reply(reply) => super::failure::said(&reply.body, field),
        _ => "",
    };
    let kind = failure("kind");
    let needs_model = kind == "model_not_offered"
        && failure("model").is_empty()
        && pick.as_ref().is_some_and(|(_, model)| model.is_empty());
    let recheck = matches!(
        kind,
        "signed_out" | "key_refused" | "no_credit" | "rate_limited" | "model_not_offered"
    );
    let why = match answer.settled() {
        Err(Failure::Lost(_)) => {
            if let Some(talk) = state.window.desk.chats.talks.get_mut(session) {
                talk.pending_sends.on_transport_lost(request);
                changed(state);
            }
            return;
        }
        Err(Failure::Refused(why)) => why,
        Ok(_) => {
            if talk_of(state, session)
                .pending_sends
                .ack(request, 0)
                .is_some()
            {
                changed(state);
                flush_sends(state, session, tx);
            }
            return;
        }
    };
    let Some(message) = talk_of(state, session)
        .pending_sends
        .take_in_flight(request)
    else {
        return;
    };
    let open = state.facts.sessions.iter().any(|s| {
        s.id.as_str() == session
            && (s.profile_id.is_empty() || s.profile_id.as_str() == state.facts.profiles.selected)
    });
    let same_profile = state
        .window
        .desk
        .chats
        .talks
        .get(session)
        .is_some_and(|talk| talk.kept_in() == state.facts.profiles.selected);
    if !open && same_profile {
        let copies = state.shared.draft_copies();
        if let Some(mut closed) = state.window.desk.chats.talks.remove(session) {
            closed.chat_closed(copies, session);
        }
        changed(state);
        return;
    }
    let talk = talk_of(state, session);
    let is_compact = message.files.is_empty()
        && message.pictures.is_empty()
        && message
            .text
            .split_whitespace()
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case("/compact"));
    let sentence = if message.from.is_some() {
        "Could not go back"
    } else if is_compact {
        "Could not compact"
    } else {
        "Could not send"
    };
    talk.moves.retain(|sent| sent != request);
    let queued = talk.pending_sends.take_queued();
    let uploading = std::mem::take(&mut talk.awaiting_uploads);
    give_back(
        talk,
        std::iter::once(message).chain(queued).chain(uploading),
    );
    changed(state);
    restore::ask(state, session, tx);
    if !needs_model {
        refuse(state, session, sentence, why);
        let Some((h, _)) = &pick else { return };
        if !recheck || providers::connections(state, h).is_empty() {
            return;
        }
        catalogs::reread(
            state,
            |host, agent, kind| host == h.host && agent == h.agent && kind == CHAT_KIND,
            tx,
        );
    }
    if let Some(pick) = pick
        && super::active_chat_session(state).as_deref() == Some(session)
    {
        attempted(state, session, pick, true);
        follow_attempt(state, session, tx);
    }
}

fn attempted(state: &mut State, session: &str, pick: (Harness, String), checking: bool) {
    talk_of(state, session).attempt = Some(Attempt { pick, checking });
    changed(state);
}

fn limited_draft<'a>(state: &'a State, session: &str) -> Option<&'a Attempt> {
    let talk = state.window.desk.chats.talks.get(session)?;
    talk.attempt.as_ref().filter(|attempt| !attempt.checking)
}

pub(super) fn attempted_pick<'a>(state: &'a State, session: &str) -> Option<&'a (Harness, String)> {
    Some(&limited_draft(state, session)?.pick)
}

pub(crate) fn follow_refusal(state: &mut State, tx: &mut Tx) {
    let pending: Vec<_> = (state.window.desk.chats.talks.iter())
        .filter(|(_, talk)| talk.attempt.is_some())
        .map(|(session, _)| session.clone())
        .collect();
    for session in pending {
        follow_attempt(state, &session, tx);
    }
}

fn follow_attempt(state: &mut State, session: &str, tx: &mut Tx) {
    let Some(talk) = state.window.desk.chats.talks.get_mut(session) else {
        return;
    };
    let Some(mut attempt) = talk.attempt.take() else {
        return;
    };
    if !composer_md::has_message(&talk.draft) || !attempt.current(state, session) {
        changed(state);
        return;
    }
    if attempt.checking {
        if !super::composer_focused(state, tx)
            || super::active_chat_session(state).as_deref() != Some(session)
        {
            return;
        }
        let (h, model) = &attempt.pick;
        if model.is_empty() {
            clear_refused(state, session);
            open_picker(state, session, h, tx);
            return;
        }
        if state.window.accounts.reading(h)
            || catalogs::at(state, &h.host, false, &h.agent, CHAT_KIND, true).loading
        {
            talk_of(state, session).attempt = Some(attempt);
            return;
        }
    }
    if super::failure::reached(state, &attempt.pick).is_some() {
        if attempt.checking {
            attempt.checking = false;
            changed(state);
        }
        clear_refused(state, session);
        talk_of(state, session).attempt = Some(attempt);
    } else if attempt.checking {
        if set_up(state, session, tx) {
            clear_refused(state, session);
        }
    } else {
        changed(state);
    }
}

/// The run that the chat shows at work, the only one that a stop of this chat ends.
fn run_of(chat: &Chat) -> Option<ChatStopTarget> {
    ChatStopTarget::deserialize(chat.state()?.get("stopTarget")?).ok()
}

pub(super) fn stop(state: &mut State, session: &str, tx: &mut Tx) {
    if state
        .facts
        .chats
        .get(session)
        .is_some_and(|chat| stopping(chat))
    {
        return;
    }
    clear_refused(state, session);
    let target = (state.facts.chats.get(session)).and_then(|chat| run_of(chat));
    let request = state.next_request_id();
    let talk = talk_of(state, session);
    talk.stop_pending = true;
    let unsent = std::mem::take(&mut talk.awaiting_uploads);
    if !unsent.is_empty() {
        give_back(talk, unsent);
    }
    changed(state);
    restore::ask(state, session, tx);
    let message = ChatStopMessage {
        request_id: request.clone(),
        session_id: attn_protocol::SessionID::new(session),
        target,
        ..ChatStopMessage::new()
    };
    let owner = session.to_owned();
    state.ask_as(
        request,
        &message,
        move |state, answer, tx| {
            let why = match answer {
                Answer::NotSent => Some("not connected to the daemon".to_owned()),
                Answer::Dropped => None,
                other => other.settled().err().map(String::from),
            };
            if let Some(why) = why {
                let talk = talk_of(state, &owner);
                talk.stop_pending = false;
                refuse(state, &owner, "Could not stop", why);
                state.tick(tx);
            }
        },
        tx,
    );
}

/// What the chat says of a go-back request of this app that stayed where it was.
struct TakenBack {
    request: String,
    messages: Vec<Message>,
    stayed: Option<String>,
}

fn taken_back(chat: &Chat, talk: &Talk) -> Vec<TakenBack> {
    if talk.moves.is_empty() {
        return Vec::new();
    }
    let author = |value: &Value| value.get("author")?.get("id")?.as_str().map(str::to_owned);
    chat.rows()
        .filter(|row| row.kind() == Some(RowKind::Notice))
        .filter(|row| row.value().get("event").and_then(Value::as_str) == Some("interrupted"))
        .filter_map(|row| {
            let row = row.value();
            let request = row.get("requestId")?.as_str()?;
            if !talk.moves.iter().any(|asked| asked == request) {
                return None;
            }
            let stopper = author(row);
            let mine = |input: &&Value| author(input) == stopper;
            let messages = row
                .get("withdrawn")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(mine)
                .filter(|input| input.get("text").is_some_and(Value::is_string))
                .map(Message::said_in)
                .collect();
            let stayed = row.get("text").and_then(Value::as_str).map(str::to_owned);
            Some(TakenBack {
                request: request.to_owned(),
                messages,
                stayed,
            })
        })
        .collect()
}

fn give_back_stayed(state: &mut State, session: &str, tx: &mut Tx) {
    let taken = match (
        state.facts.chats.get(session),
        state.window.desk.chats.talks.get(session),
    ) {
        (Some(chat), Some(talk)) => taken_back(chat, talk),
        _ => return,
    };
    if taken.is_empty() {
        return;
    }
    let talk = talk_of(state, session);
    let mut stayed = None;
    for mut taken in taken {
        talk.moves.retain(|sent| *sent != taken.request);
        if taken.stayed.is_some() {
            if let Some(message) = taken.messages.first_mut() {
                message.from = talk.sent.take().map(|sent| sent.start);
            }
            stayed = taken.stayed;
        }
        if !taken.messages.is_empty() {
            give_back(talk, taken.messages);
        }
    }
    changed(state);
    restore::ask(state, session, tx);
    if let Some(why) = stayed {
        let details = why
            .strip_prefix("The chat did not go on from there: ")
            .unwrap_or(&why);
        refuse(state, session, "Could not go back", details);
    }
}

fn give_back_uploading_on_failure(state: &mut State, session: &str, tx: &mut Tx) {
    let standing = super::failure::standing_id(state, session);
    let talk = talk_of(state, session);
    if talk.seen_failure == standing {
        return;
    }
    talk.seen_failure = standing.clone();
    if standing.is_none() || talk.awaiting_uploads.is_empty() {
        return;
    }
    let unsent = std::mem::take(&mut talk.awaiting_uploads);
    give_back(talk, unsent);
    changed(state);
    restore::ask(state, session, tx);
}

pub(super) fn give_back_words(state: &mut State, session: &str, words: String) {
    let message = Message {
        text: words,
        ..Message::default()
    };
    give_back(talk_of(state, session), [message]);
    changed(state);
}

pub(super) fn give_back(talk: &mut Talk, messages: impl IntoIterator<Item = Message>) {
    let mut given: Vec<Message> = (messages.into_iter())
        .filter(|message| !message.says_nothing())
        .collect();
    let moves =
        (given.iter().position(|message| message.from.is_some())).map(|at| given.remove(at));
    if !given.is_empty() {
        let composed = talk.composed();
        talk.compose(given.into_iter().chain([composed]));
    }
    if let Some(mut message) = moves
        && let Some(start) = message.from.take()
    {
        talk.start_from(start, message);
    }
}

pub(super) fn pane_of(state: &State, session: &str) -> Option<String> {
    (crate::desktop::terminal_panes(&state.facts, &state.window).into_iter())
        .find(|pane| pane.is_chat() && pane.session_id == session)
        .map(|pane| pane.pane_id.clone())
}

fn says_nothing_yet(state: &State, session: &str) -> bool {
    (state.facts.chats.get(session)).is_some_and(|chat| {
        (chat.rows()).all(|row| matches!(row.kind(), Some(RowKind::Notice | RowKind::End)))
    })
}

pub(super) fn picked(state: &State, session: &str) -> Option<(Harness, String)> {
    let (host, agent) = machine_and_picked_harness(state, session)?;
    Some((
        Harness { host, agent },
        running_model(state, session).unwrap_or_default(),
    ))
}

fn set_up(state: &mut State, session: &str, tx: &mut Tx) -> bool {
    let Some((harness, model)) = picked(state, session) else {
        return false;
    };
    match providers::availability(state, &harness, &model) {
        Some(Availability::Answer(..)) => return false,
        None if !crate::accounts::waits(state, session) => return false,
        _ => {}
    }
    open_picker(state, session, &harness, tx);
    true
}

pub(super) fn choose_model(state: &mut State, (pane, session): (&str, &str), tx: &mut Tx) {
    if !opened_where_a_bot_is_set_up(state, session, tx) {
        let target = model_target(session);
        crate::settings::open_route_picker(state, target, composer_key(pane), tx);
    }
}

fn choose_effort(state: &mut State, (pane, session): (&str, &str), tx: &mut Tx) {
    if !opened_where_a_bot_is_set_up(state, session, tx) {
        let target = model_target(session);
        crate::settings::open_route_picker_effort(state, target, composer_key(pane), tx);
    }
}

fn opened_where_a_bot_is_set_up(state: &mut State, session: &str, tx: &mut Tx) -> bool {
    let Some(bot) = super::bot_of(&state.facts, session).map(|bot| bot.id.clone()) else {
        return false;
    };
    clear_refused(state, session);
    if let Err(why) = crate::sidebar::bots::open_page(state, &bot, Some("profile"), tx) {
        refuse(state, session, why, "");
        state.tick(tx);
    }
    true
}

fn open_picker(state: &mut State, session: &str, harness: &Harness, tx: &mut Tx) {
    if state.window.settings.route_picker.is_none() {
        let composer = pane_of(state, session).map(|pane| composer_key(&pane));
        let target = model_target(session);
        crate::settings::open_route_picker_on(state, target, &harness.agent, composer, tx);
    }
}

pub(super) fn set_up_new_chat(state: &mut State, session: &str, tx: &mut Tx) {
    let new = says_nothing_yet(state, session);
    let asked = talk_of(state, session).set_up_on_open;
    if !new || asked || !crate::accounts::waits(state, session) {
        return;
    }
    if crate::accounts::of_chat(&state.facts, session)
        .is_some_and(|h| !providers::connections(state, &h).is_empty())
    {
        return;
    }
    talk_of(state, session).set_up_on_open = true;
    set_up(state, session, tx);
}

pub(super) fn compact(state: &mut State, session: &str, tx: &mut Tx) {
    if set_up(state, session, tx) {
        return;
    }
    let of = attn_protocol::SessionID::new(session);
    act_or_refuse(
        state,
        session,
        "Could not compact",
        |request_id| ChatSendMessage {
            request_id,
            session_id: of,
            text: "/compact".into(),
            ..ChatSendMessage::new()
        },
        |_, _| {},
        tx,
    );
}

fn continue_run(state: &mut State, session: &str, tx: &mut Tx) {
    if !set_up(state, session, tx) {
        go_on(state, session, tx);
    }
}

fn go_on(state: &mut State, session: &str, tx: &mut Tx) {
    let of = attn_protocol::SessionID::new(session);
    act_or_refuse(
        state,
        session,
        "Could not continue",
        |request_id| ChatContinueMessage {
            request_id,
            session_id: of,
            ..ChatContinueMessage::new()
        },
        |_, _| {},
        tx,
    );
}

pub(super) fn next_change(state: &State, now_ms: i64, window_visible: bool) -> Option<i64> {
    if !crate::visibility::tiles_show(state, window_visible) {
        return None;
    }
    state
        .window
        .desk
        .chats
        .tiles
        .keys()
        .filter_map(|session| state.window.desk.chats.talks.get(session))
        .filter_map(|talk| talk.stop_guard_until_ms.filter(|&until| until > now_ms))
        .min()
}

pub(super) fn follow_clock(state: &mut State, now_ms: i64) -> bool {
    let mut any = false;
    let sessions: Vec<String> = state.window.desk.chats.tiles.keys().cloned().collect();
    for session in sessions {
        if let Some(pick) = attempted_pick(state, &session)
            && super::failure::reached(state, pick).is_none()
        {
            talk_of(state, &session).attempt = None;
            any = true;
        }
        let Some(talk) = state.window.desk.chats.talks.get_mut(&session) else {
            continue;
        };
        if talk
            .stop_guard_until_ms
            .is_some_and(|until| now_ms >= until)
        {
            talk.stop_guard_until_ms = None;
            any = true;
        }
    }
    if any {
        changed(state);
    }
    any
}

pub(super) fn follow(state: &mut State, tx: &mut Tx) {
    let now_ms = state.wall_ms();
    state.window.now_ms = now_ms;
    let connected = state.facts.connection == attn_client::Connection::Connected;
    let sessions: Vec<String> = state.window.desk.chats.talks.keys().cloned().collect();
    for session in sessions {
        follow_attempt(state, &session, tx);
        give_back_stayed(state, &session, tx);
        give_back_uploading_on_failure(state, &session, tx);
        let is_working = state
            .facts
            .chats
            .get(&session)
            .is_some_and(|chat| working(chat));
        let talk = talk_of(state, &session);
        let revision_bump = if talk.stop_pending && !is_working {
            talk.stop_pending = false;
            talk.stop_guard_until_ms = Some(now_ms + STOP_CLICK_GUARD_MS);
            true
        } else if is_working && talk.stop_guard_until_ms.is_some() {
            talk.stop_guard_until_ms = None;
            true
        } else {
            false
        };
        if revision_bump {
            changed(state);
        }
        if !connected {
            continue;
        }
        if talk_of(state, &session).pending_sends.has_ready_to_send() {
            flush_sends(state, &session, tx);
        }
    }
}

fn held_in(row: &Value) -> Vec<Held> {
    (super::pictures::of(row).into_iter())
        .map(Held::from)
        .collect()
}

fn inbox_items(
    chat: &Chat,
    thumbnail: impl Fn(&str) -> Option<Pixels> + Copy,
) -> Vec<(Chipped, bool)> {
    let inbox = chat.state().and_then(|s| s.get("inbox")?.as_array());
    (inbox.into_iter().flatten())
        .filter_map(|item| {
            let steers = item.get("steer").and_then(Value::as_bool) == Some(true);
            let said = match item.get("from") {
                Some(from) => super::rows::came_from(from).into(),
                None => {
                    item.get("text")?.as_str()?;
                    Message::said_in(item).line(thumbnail)
                }
            };
            Some((said, steers))
        })
        .collect()
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn snippet(mut line: Chipped) -> Chipped {
    let Some((cut, _)) = line.text.char_indices().nth(STASH_SNIPPET_CHARS) else {
        return line;
    };
    let across = (line.chips.iter()).find(|(at, _)| at.start < cut && cut < at.end);
    let cut = across.map_or(cut, |(at, _)| at.start);
    line.chips.retain(|(at, _)| at.end <= cut);
    line.text.truncate(cut);
    line.text.truncate(line.text.trim_end().len());
    line.text.push('…');
    line
}

pub(super) fn dock(
    (pane, session): (&str, &str),
    chat: &Chat,
    talk: &Talk,
    (tiles, stash, pictures): (&Tiles, &[StashEntry], &crate::markdown::images::Pictures),
    (chip, bar, live, meters): (
        Option<&super::Chip>,
        Option<El>,
        Option<El>,
        [Option<El>; 2],
    ),
    (panel, pick_bar, bot_name, still): (Option<El>, Option<El>, Option<&str>, bool),
    t: &Tokens,
) -> El {
    let stash_count = stash.len();
    let stash_menu_open = tiles
        .stash_menu
        .as_ref()
        .filter(|m| m.pane == pane && m.session == session);
    let shoulder = (stash_count > 0 && stash_menu_open.is_none()).then(|| {
        let (pane_owned, session_owned) = (pane.to_owned(), session.to_owned());
        let label = format!("Stash · {stash_count}");
        let badge = El::from(
            Button::new(label)
                .look(Look::Quiet)
                .size(Size::Compact)
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    toggle_stash_menu_from_badge(state, &pane_owned, &session_owned, tx)
                })
                .build(t),
        )
        .key(format!("tile.{pane}.chat.stash_badge"));
        chat_stash_shoulder(badge)
    });
    let stash_drawer = stash_menu_open.map(|menu| stash_menu_view(pane, session, menu, stash, t));
    let tile = tiles.tiles.get(session);
    let waits = tile.is_some_and(super::approval::waits);
    let stands = chip.is_some_and(|chip| chip.failure.is_some());
    let mut queued = Vec::new();
    let row_key = |i: usize| format!("tile.{pane}.chat.queue_tray.{i}");
    let thumbnail = |id: &str| super::pictures::thumbnail(session, id, pictures);
    for (said, steers) in inbox_items(chat, thumbnail) {
        queued.push(Waiting {
            key: row_key(queued.len()),
            said,
            standing: match (stands, steers) {
                (true, _) => WaitingAs::Held,
                (false, true) => WaitingAs::Steering,
                (false, false) => WaitingAs::Queued,
            },
            act: None,
        });
    }
    if let Some(flight) = talk.pending_sends.in_flight() {
        queued.push(Waiting {
            key: row_key(queued.len()),
            said: flight.op.line(thumbnail),
            standing: WaitingAs::Sending,
            act: None,
        });
    }
    for message in talk.pending_sends.queued() {
        queued.push(Waiting {
            key: row_key(queued.len()),
            said: message.line(thumbnail),
            standing: WaitingAs::Queued,
            act: None,
        });
    }
    for message in talk.held_behind_files() {
        let key = row_key(queued.len());
        let travelling = message.files.iter().find(|file| file.path.is_none());
        let mut said = message.line(thumbnail);
        if let Some(percent) = message.percent() {
            said.text.push_str(&format!(" · {percent}%"));
        }
        queued.push(Waiting {
            said,
            standing: match travelling {
                Some(_) => WaitingAs::Sending,
                None => WaitingAs::Queued,
            },
            act: travelling.map(|file| take_back_button(&key, session, &file.id, t)),
            key,
        });
    }
    let queue_tray = (!queued.is_empty())
        .then(|| chat_queue_tray(format!("tile.{pane}.chat.queue_tray"), queued, t));
    let model = chip.and_then(|chip| chip.words.as_ref()).map(|said| {
        El::from(crate::settings::route::chat_chip(
            said,
            model_target(session),
            composer_key(pane),
            "Model and effort",
            t,
        ))
        .description(crate::keymap::scoped_label(
            crate::keymap::ScopedCommand::ChatModel,
            attn_ui::platform(),
        ))
    });
    let permission_open = tiles
        .permission_menu
        .as_ref()
        .is_some_and(|menu| menu.opens_from(pane));
    let permission = (bot_name.is_none())
        .then(|| super::permission::chip((pane, session), chat, permission_open, t))
        .flatten();
    let can_continue = !stands
        && chip.is_none_or(|chip| chip.warning.is_none())
        && talk.showing().is_none()
        && was_stopped(chat);
    let acts = composer_actions((pane, session), chat, talk, (tile, can_continue, still), t);
    let offer = chip
        .and_then(|chip| chip.words.as_ref()?.said().offer_start)
        .map(|offer| ComposerTop::Offer(start_offer((pane, session), offer, t)));
    let card = chat_composer_card(
        super::pictures::tray(
            (pane, session),
            &talk.attached(),
            pictures,
            files::chips((pane, session), &talk.attached_files(), t),
            t,
        ),
        field((pane, session), chat, talk, pictures, waits, bot_name, t),
        model.into_iter().chain(permission).collect(),
        meters.into_iter().flatten().collect(),
        acts,
        panel.map(ComposerTop::Away).or(offer),
        t,
    )
    .key(composer_card_key(pane));
    let press_bar = refused_bar(pane, session, talk, t);
    let parts = live
        .into_iter()
        .chain(bar)
        .chain(pick_bar)
        .chain(press_bar)
        .chain(shoulder)
        .chain(stash_drawer)
        .chain(queue_tray)
        .chain([card])
        .collect();
    chat_dock(format!("tile.{pane}.chat.dock"), parts, t)
}

pub(super) fn slash_overlays(state: &State, t: &Tokens, layers: &mut Vec<El>) {
    let chats = &state.window.desk.chats;
    if !state.window.tiles_in_front()
        || state.window.layer().is_some()
        || state.window.filled.is_some()
        || chats.history_popover.is_some()
        || chats.permission_menu.is_some()
        || chats.stash_menu.is_some()
        || chats.sheet.is_some()
        || state.window.settings.route_picker.is_some()
    {
        return;
    }
    let panes = crate::visibility::SurfaceVisibility::layout(state)
        .seen_by_the_person()
        .visible_panes(&state.facts);
    for pane in panes {
        if !pane.is_chat() {
            continue;
        }
        let Some(chat) = state
            .facts
            .chats
            .get(&pane.session_id)
            .filter(|chat| chat.held())
        else {
            continue;
        };
        let Some(talk) = chats.talks.get(&pane.session_id) else {
            continue;
        };
        let matches = active_slash_matches(chat, talk);
        if matches.is_empty() {
            continue;
        }
        let anchor = composer_card_key(&pane.pane_id);
        let dismiss_session = pane.session_id.clone();
        let drawer = attn_ui::system::hears_press_outside(
            slash_drawer_view(
                &pane.pane_id,
                &pane.session_id,
                &anchor,
                &matches,
                talk.slash_index,
                t,
            ),
            move |state: &mut State, _: &mut Tx| {
                if talk_of(state, &dismiss_session)
                    .caret_after_typing
                    .take()
                    .is_some()
                {
                    changed(state);
                }
            },
        )
        .preserve_focus_on_press(true)
        .on_background_press(|_: &mut State| {});
        let width = rune::memo::layout_with(&anchor, |[_, _, w, _]| {
            if w.is_finite() && w > 0.0 {
                w.to_bits()
            } else {
                0
            }
        })
        .filter(|&bits| bits != 0)
        .map(f32::from_bits);
        let drawer = match width {
            Some(width) => drawer.w(width),
            None => drawer.max_w(CHAT_MEASURE),
        };
        layers.push(drawer);
    }
}

fn start_offer((pane, session): (&str, &str), offer: StartOffer, t: &Tokens) -> El {
    let (said, act, look, press): (_, _, _, fn(&mut State, &str, &mut Tx)) = match offer {
        StartOffer::Asked => (
            "Use this model for new chats?",
            "Yes",
            Look::Plain,
            crate::settings::chat::start_on,
        ),
        StartOffer::Taken => (
            "New chats use this model",
            "Undo",
            Look::Quiet,
            crate::settings::chat::undo_start_on,
        ),
    };
    let (composer, session) = (composer_key(pane), session.to_owned());
    let key = format!("tile.{pane}.chat.start-offer");
    let act = place::act(format!("{key}.act"), act, look, t, move |state, tx| {
        press(state, &session, tx);
        tx.focus_and_reveal(composer.clone(), false);
    });
    chat_composer_offer(key, said, offer == StartOffer::Taken, act, t)
}

fn slash_drawer_view(
    pane: &str,
    session: &str,
    anchor: &str,
    matches: &[SlashCommand],
    highlighted: usize,
    t: &Tokens,
) -> El {
    let highlighted = highlighted.min(matches.len().saturating_sub(1));
    let rows = matches
        .iter()
        .enumerate()
        .map(|(i, cmd)| {
            let (pane_c, session_c, name_c) =
                (pane.to_owned(), session.to_owned(), cmd.name.clone());
            let row = chat_command_row(
                format!("tile.{pane}.chat.commands.item.{i}"),
                cmd.mark,
                cmd.name.clone(),
                cmd.hint.clone(),
                cmd.description.clone(),
                i == highlighted,
                t,
            )
            .on_press(move |state: &mut State, tx: &mut Tx| {
                apply_slash_command(state, &pane_c, &session_c, &name_c, tx)
            });
            match cmd.kind {
                Some(kind) => row.description(kind),
                None => row,
            }
        })
        .collect();
    chat_command_drawer(format!("tile.{pane}.chat.commands"), anchor, rows, t)
}

fn stash_menu_view(
    pane: &str,
    session: &str,
    menu: &StashMenu,
    entries: &[StashEntry],
    t: &Tokens,
) -> El {
    let highlighted = menu.highlighted.min(entries.len().saturating_sub(1));
    let rows: Vec<El> = entries
        .iter()
        .enumerate()
        .map(|(i, entry)| {
            let entry_id = entry.id;
            let (pane_r, session_r) = (pane.to_owned(), session.to_owned());
            let (pane_d, session_d) = (pane.to_owned(), session.to_owned());
            let delete = El::from(
                Button::new("×")
                    .look(Look::Quiet)
                    .size(Size::Compact)
                    .on_press(move |state: &mut State, tx: &mut Tx| {
                        delete_stash_by_id(state, &pane_d, &session_d, entry_id, tx)
                    })
                    .build(t),
            )
            .key(format!("tile.{pane}.chat.stash_menu.delete.{i}"))
            .label("Delete stashed prompt");
            chat_stash_row(
                format!("tile.{pane}.chat.stash_menu.item.{i}"),
                snippet((entry.message).line(|id| entry.thumbnails.get(id).cloned())),
                i == highlighted,
                delete,
                t,
            )
            .role("option")
            .on_press(move |state: &mut State, tx: &mut Tx| {
                restore_stash_by_id(state, &pane_r, &session_r, entry_id, tx)
            })
        })
        .collect();
    let delete_label = crate::keymap::scoped_label(
        crate::keymap::ScopedCommand::ChatDeleteStash,
        attn_ui::platform(),
    );
    let hint = keys_hint(
        ["↑↓", "↩", delete_label.as_str(), "esc"],
        "restore · delete",
        t,
    );
    let (pane_k, session_k) = (pane.to_owned(), session.to_owned());
    chat_stash_drawer(stash_menu_key(pane), entries.len(), rows, hint, t)
        .role("listbox")
        .label("Stashed prompts")
        .focusable(true)
        .on_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            stash_menu_key_event(state, &pane_k, &session_k, ev, tx)
        })
}

fn stash_menu_key_event(
    state: &mut State,
    pane: &str,
    session: &str,
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    match state
        .keymap
        .scoped_command(crate::keymap::CommandScope::ChatStashMenu, ev, tx)
    {
        Some(crate::keymap::ScopedCommand::ChatStash) => {
            close_stash_menu(state, tx);
            return true;
        }
        Some(crate::keymap::ScopedCommand::ChatDeleteStash) => {
            if let Some(id) = highlighted_in_stash(state) {
                delete_stash_by_id(state, pane, session, id, tx);
            }
            return true;
        }
        _ => {}
    }
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift {
        return false;
    }
    match ev.key {
        Key::Escape => {
            close_stash_menu(state, tx);
            true
        }
        Key::Up => {
            step_stash_highlight(state, -1);
            true
        }
        Key::Down => {
            step_stash_highlight(state, 1);
            true
        }
        Key::Enter => {
            if let Some(id) = highlighted_in_stash(state) {
                restore_stash_by_id(state, pane, session, id, tx);
            }
            true
        }
        _ => false,
    }
}

fn stash(state: &State) -> &[StashEntry] {
    (state.window.desk.chats).stash_of(&state.facts.profiles.selected)
}

fn take_stashed(state: &mut State, entry_id: u64) -> Option<StashEntry> {
    let stashes = &mut state.window.desk.chats.stashes;
    let entries = stashes.get_mut(&state.facts.profiles.selected)?;
    let at = entries.iter().position(|entry| entry.id == entry_id)?;
    Some(entries.remove(at))
}

fn highlighted_in_stash(state: &State) -> Option<u64> {
    let menu = state.window.desk.chats.stash_menu.as_ref()?;
    stash(state).get(menu.highlighted).map(|entry| entry.id)
}

fn step_stash_highlight(state: &mut State, delta: isize) {
    let len = stash(state).len();
    let chats = &mut state.window.desk.chats;
    let Some(menu) = chats.stash_menu.as_mut() else {
        return;
    };
    if len == 0 {
        return;
    }
    let next = (menu.highlighted as isize + delta).rem_euclid(len as isize) as usize;
    menu.highlighted = next;
    chats.revision += 1;
}

fn close_stash_menu(state: &mut State, tx: &mut Tx) {
    if state.window.desk.chats.stash_menu.take().is_none() {
        return;
    }
    changed(state);
    if state
        .window
        .pop_overlay(crate::focus::Overlay::ChatStash, tx)
        .is_none()
    {
        tx.blur();
    }
}

fn toggle_stash_menu_from_badge(state: &mut State, pane: &str, session: &str, tx: &mut Tx) {
    let same = state
        .window
        .desk
        .chats
        .stash_menu
        .as_ref()
        .is_some_and(|m| m.pane == pane && m.session == session);
    if same {
        close_stash_menu(state, tx);
        return;
    }
    if stash(state).is_empty() {
        return;
    }
    let ret = match tx.focused() {
        Some(key) => crate::focus::FocusReturn::Control {
            key: key.to_owned(),
            ring: false,
        },
        None => crate::focus::FocusReturn::Blur,
    };
    state
        .window
        .push_overlay(crate::focus::Overlay::ChatStash, ret);
    state.window.desk.chats.stash_menu = Some(StashMenu {
        session: session.to_owned(),
        pane: pane.to_owned(),
        highlighted: 0,
    });
    changed(state);
    tx.focus_and_reveal(stash_menu_key(pane), true);
}

fn restore_stash_by_id(state: &mut State, pane: &str, session: &str, entry_id: u64, tx: &mut Tx) {
    let Some(entry) = take_stashed(state, entry_id) else {
        return;
    };
    let mut stashed = entry.message;
    state.window.desk.chats.stash_menu = None;
    for held in &mut stashed.pictures {
        let size = (held.picture.width, held.picture.height);
        if let Some(png) = held.png.take() {
            *held = super::pictures::hold(state, session, png, size);
            uploading(state, session, &held.picture.id);
        }
    }
    let chats = &mut state.window.desk.chats;
    let talk = chats.talks.entry(session.to_owned()).or_default();
    talk.compose([talk.composed(), stashed]);
    talk.history_nav = None;
    talk.slash_index = 0;
    talk.caret_after_typing = None;
    talk.writing = false;
    chats.revision += 1;
    state.window.leave_overlay(crate::focus::Overlay::ChatStash);
    tx.focus_and_reveal(composer_key(pane), false);
}

fn delete_stash_by_id(state: &mut State, pane: &str, _session: &str, entry_id: u64, tx: &mut Tx) {
    if take_stashed(state, entry_id).is_none() {
        return;
    }
    let remaining = stash(state).len();
    let chats = &mut state.window.desk.chats;
    if remaining == 0 {
        chats.stash_menu = None;
        chats.revision += 1;
        state.window.leave_overlay(crate::focus::Overlay::ChatStash);
        tx.focus_and_reveal(composer_key(pane), false);
        return;
    }
    if let Some(menu) = chats.stash_menu.as_mut() {
        menu.highlighted = menu.highlighted.min(remaining - 1);
    }
    chats.revision += 1;
    tx.focus_and_reveal(stash_menu_key(pane), false);
}

/// Moves the draft's words and pictures to the stash and leaves its files, which are on the
/// machine of this chat's agent. Answers whether there was anything to stash.
fn stash_draft(state: &mut State, (profile, session): (&str, &str), tx: &mut Tx) -> bool {
    let composed = talk_of(state, session).composed();
    let files: Vec<String> = (composed.files.iter())
        .map(|file| composer_md::file_named(&file.id))
        .collect();
    let stashed = Message {
        text: composer_md::words_alone(&composed.text, &files),
        pictures: composed.pictures,
        ..Message::default()
    };
    if stashed.says_nothing() {
        return false;
    }
    clear_refused(state, session);
    if (state.window.desk.chats).stash_of(profile).len() >= MAX_STASH {
        refuse(
            state,
            session,
            format!("Stash is full ({MAX_STASH} prompts)."),
            "",
        );
        state.tick(tx);
        return true;
    }
    let unread: Vec<String> = (stashed.pictures.iter())
        .filter(|held| held.png.is_none())
        .map(|held| held.picture.id.clone())
        .collect();
    if !unread.is_empty() {
        for id in unread {
            read_to_stash(state, (profile, session), id, tx);
        }
        return true;
    }
    let thumbnails = (stashed.pictures.iter())
        .filter_map(|held| {
            let id = &held.picture.id;
            let shown = super::pictures::thumbnail(session, id, &state.pictures)?;
            Some((id.clone(), shown))
        })
        .collect();
    let chats = &mut state.window.desk.chats;
    chats.next_stash_id += 1;
    let entry = StashEntry {
        id: chats.next_stash_id,
        message: stashed,
        thumbnails,
    };
    let entries = chats.stashes.entry(profile.to_owned()).or_default();
    entries.insert(0, entry);
    let talk = chats.talks.entry(session.to_owned()).or_default();
    talk.compose([Message {
        files: composed.files,
        ..Message::default()
    }]);
    talk.history_nav = None;
    let kept = talk.pictures_of_the_edit();
    let (stay, left): (Vec<Attached>, Vec<Attached>) = std::mem::take(&mut talk.pictures)
        .into_iter()
        .partition(|at| kept.contains(&at.held.picture.id));
    talk.pictures = stay;
    chats.revision += 1;
    for at in left {
        let_go(state, session, &at.held.picture.id, tx);
    }
    true
}

/// Reads a picture that a stop took back from the home, then stashes the draft that holds it.
fn read_to_stash(state: &mut State, (profile, session): (&str, &str), id: String, tx: &mut Tx) {
    let (profile, session) = (profile.to_owned(), session.to_owned());
    crate::files::read_picture(
        state,
        crate::files::attachment(id.clone()),
        None,
        move |state, contents, _, tx| {
            let waits = |at: &&mut Attached| at.held.picture.id == id && at.held.png.is_none();
            let talks = &mut state.window.desk.chats.talks;
            let Some(talk) = talks.get_mut(&session) else {
                return;
            };
            let Some(waiting) = talk.pictures.iter_mut().find(waits) else {
                return;
            };
            match contents {
                Ok(png) => waiting.held.png = Some(png.into()),
                Err(why) => {
                    refuse(
                        state,
                        &session,
                        "Could not stash the message's picture",
                        why,
                    );
                    state.tick(tx);
                    return;
                }
            }
            if talk.attached().iter().all(|at| at.held.png.is_some()) {
                stash_draft(state, (&profile, &session), tx);
            }
        },
        tx,
    );
}

fn smart_stash(state: &mut State, pane: &str, session: &str, tx: &mut Tx) {
    let menu_open = state
        .window
        .desk
        .chats
        .stash_menu
        .as_ref()
        .is_some_and(|m| m.pane == pane && m.session == session);
    if menu_open {
        close_stash_menu(state, tx);
        return;
    }
    let profile = state.facts.profiles.selected.clone();
    if stash_draft(state, (&profile, session), tx) {
        return;
    }
    let count = stash(state).len();
    match count {
        0 => {}
        1 => {
            let entry_id = stash(state)[0].id;
            restore_stash_by_id(state, pane, session, entry_id, tx);
        }
        _ => {
            let ret = match tx.focused() {
                Some(key) => crate::focus::FocusReturn::Control {
                    key: key.to_owned(),
                    ring: false,
                },
                None => crate::focus::FocusReturn::Blur,
            };
            state
                .window
                .push_overlay(crate::focus::Overlay::ChatStash, ret);
            state.window.desk.chats.stash_menu = Some(StashMenu {
                session: session.to_owned(),
                pane: pane.to_owned(),
                highlighted: 0,
            });
            changed(state);
            tx.focus_and_reveal(stash_menu_key(pane), true);
        }
    }
}

fn field(
    (pane, session): (&str, &str),
    chat: &Chat,
    talk: &Talk,
    pictures: &crate::markdown::images::Pictures,
    waits: bool,
    bot_name: Option<&str>,
    t: &Tokens,
) -> El {
    let (edited, typed, left, focused_s, keyed) = (
        session.to_owned(),
        session.to_owned(),
        session.to_owned(),
        session.to_owned(),
        session.to_owned(),
    );
    let pane_focus = pane.to_owned();
    let pane = pane.to_owned();
    let pressed = session.to_owned();
    let (pasted_session, pasted_pane) = (session.to_owned(), pane.clone());
    let thumbnails = super::pictures::thumbnails(session, &talk.attached(), pictures);
    let placeholder = if waits {
        super::approval::PLACEHOLDER.to_owned()
    } else if let Some(name) = bot_name {
        format!("Message {name}")
    } else {
        "Message the chat".to_owned()
    };
    let commands = commands_named(chat, &talk.draft);
    let input = composer_key(&pane);
    let field = chat_field(&talk.draft, commands, placeholder.clone(), t)
        .key(input.clone())
        .label("Message")
        .description(placeholder)
        .return_inserts_newline(true)
        .on_edit(move |state: &mut State| &mut talk_of(state, &edited).draft)
        .on_input_paste(move |state: &mut State, content, tx: &mut Tx| {
            super::paste_attached(state, (&pasted_session, &pasted_pane), content, tx)
        })
        .pill_image(move |id| thumbnails.get(id).cloned())
        .on_pill_press(move |state: &mut State, id, _, tx: &mut Tx| {
            super::pictures::open(state, &pressed, id, tx);
            true
        })
        .on_input_change(move |state: &mut State, tx: &mut Tx| {
            let talk = talk_of(state, &typed);
            talk.history_nav = None;
            talk.slash_index = 0;
            composer_md::apply_live_markdown(&mut talk.draft, tx.input_cause());
            let (pictures, files) = (&talk.pictures, &talk.files);
            composer_md::keep_chips(&mut talk.draft, |id| {
                pictures.iter().any(|at| at.held.picture.id == id)
                    || files.iter().any(|file| file.id == id)
            });
            talk.drop_empty_attempt();
            talk.caret_after_typing = Some(talk.draft.focus);
            changed(state);
        })
        .on_focus_lost(move |state: &mut State, _: &mut Tx| {
            let talk = talk_of(state, &left);
            talk.draft.focused = false;
            if talk.caret_after_typing.take().is_some() {
                changed(state);
            }
        })
        .on_focus_change(move |state: &mut State, gained, tx: &mut Tx| {
            talk_of(state, &focused_s).draft.focused = gained;
            if gained {
                let closed_stash = state
                    .window
                    .desk
                    .chats
                    .stash_menu
                    .as_ref()
                    .is_some_and(|m| m.pane == pane_focus && m.session == focused_s);
                if closed_stash {
                    state.window.desk.chats.stash_menu = None;
                    state.window.leave_overlay(crate::focus::Overlay::ChatStash);
                }
                talk_of(state, &focused_s).writing = false;
                super::stop_reading(state);
                if closed_stash {
                    changed(state);
                } else {
                    tx.live_only();
                }
            } else if talk_of(state, &focused_s)
                .caret_after_typing
                .take()
                .is_some()
            {
                changed(state);
            } else {
                tx.live_only();
            }
        })
        .on_input_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            composer_keys(state, (&pane, &keyed), ev, tx)
        });
    let scroll = format!("{input}.scroll");
    let session = session.to_owned();
    chat_writing_area(field).key(scroll.clone()).on_layout_tx(
        move |state: &mut State, [_, top, _, height], tx| {
            tx.live_only();
            if tx.focused() != Some(input.as_str()) {
                return;
            }
            let draft = &talk_of(state, &session).draft;
            let scroll = scroll.clone();
            tx.text_caret_geometry(
                &input,
                draft.focus,
                draft.affinity,
                move |_: &mut State, caret, tx| {
                    tx.live_only();
                    if let Some(caret) = caret {
                        let [_, y, _, line] = caret.rect;
                        if y < top {
                            crate::scroll::by(&scroll, y - top, tx);
                        } else if y + line > top + height {
                            crate::scroll::by(&scroll, y + line - top - height, tx);
                        }
                    }
                },
            );
        },
    )
}

fn chord(spec: &str) -> rune::Chord {
    rune::Chord::parse(spec).expect("a chat chord parses")
}

pub(super) fn chord_label(spec: &str) -> String {
    chord(spec).label_on(attn_ui::platform())
}

pub(super) fn is_away(state: &State, session: &str) -> bool {
    let talk = state.window.desk.chats.talks.get(session);
    talk.and_then(Talk::showing).is_some()
}

pub(super) fn run_scoped(
    state: &mut State,
    pane: &str,
    session: &str,
    command: crate::keymap::ScopedCommand,
    tx: &mut Tx,
) -> bool {
    let Some(chat) = state.facts.chats.get(session) else {
        return false;
    };
    match command {
        crate::keymap::ScopedCommand::ChatStash => {
            smart_stash(state, pane, session, tx);
            true
        }
        crate::keymap::ScopedCommand::ChatModel if super::state_line::names_a_model(chat) => {
            choose_model(state, (pane, session), tx);
            true
        }
        crate::keymap::ScopedCommand::ChatEffort if super::state_line::names_a_model(chat) => {
            choose_effort(state, (pane, session), tx);
            true
        }
        crate::keymap::ScopedCommand::ChatPermissionMode
            if super::permission::has_a_choice(chat) =>
        {
            if !opened_where_a_bot_is_set_up(state, session, tx) {
                super::permission::toggle(state, pane, session, tx);
            }
            true
        }
        crate::keymap::ScopedCommand::ChatCalls if working(chat) => {
            super::toggle_live_calls(state, session);
            true
        }
        crate::keymap::ScopedCommand::ChatBackground
            if super::state_line::background_tasks(chat).len() > 1 =>
        {
            super::toggle_background(state, session);
            true
        }
        crate::keymap::ScopedCommand::ChatContinue
            if !is_away(state, session) || limited_draft(state, session).is_some() =>
        {
            let stopped = was_stopped(chat);
            if super::failure::take_first(state, (pane, session), tx) {
                return true;
            }
            if stopped {
                continue_run(state, session, tx);
            }
            stopped
        }
        _ => false,
    }
}

fn step_history(state: &mut State, session: &str, up: bool) -> bool {
    let entries = all_history(
        state.facts.chats.get(session).map(std::sync::Arc::as_ref),
        state
            .window
            .desk
            .chats
            .talks
            .get(session)
            .expect("talk exists"),
    );
    if entries.is_empty() {
        return false;
    }
    let talk = talk_of(state, session);
    let unmodified_nav = talk
        .history_nav
        .as_ref()
        .is_some_and(|nav| nav.loaded == talk.draft.text);
    if up {
        if !unmodified_nav && !talk.draft.text.is_empty() {
            return false;
        }
        let next_nav = match &talk.history_nav {
            None => {
                let idx = entries.len() - 1;
                HistoryNav {
                    index: idx,
                    saved_draft: talk.draft.text.clone(),
                    loaded: talk.load(&entries[idx]),
                }
            }
            Some(nav) if nav.index > 0 => {
                let idx = (nav.index - 1).min(entries.len() - 1);
                HistoryNav {
                    index: idx,
                    saved_draft: nav.saved_draft.clone(),
                    loaded: talk.load(&entries[idx]),
                }
            }
            Some(_) => return true,
        };
        talk.history_nav = Some(next_nav);
        changed(state);
        true
    } else {
        let Some(nav) = talk.history_nav.clone() else {
            return false;
        };
        if !unmodified_nav {
            return false;
        }
        if nav.index + 1 < entries.len() {
            let idx = nav.index + 1;
            let loaded = talk.load(&entries[idx]);
            talk.history_nav = Some(HistoryNav {
                index: idx,
                saved_draft: nav.saved_draft,
                loaded,
            });
        } else {
            talk.draft.replace_text(nav.saved_draft);
            talk.forget_typing();
        }
        changed(state);
        true
    }
}

fn open_history_popover(state: &mut State, pane: &str, session: &str, tx: &mut Tx) -> bool {
    let chats = &mut state.window.desk.chats;
    chats.stash_menu = None;
    chats.history_popover = Some(HistoryPopover {
        session: session.to_owned(),
        pane: pane.to_owned(),
        query: TextEdit::default(),
        highlighted: 0,
    });
    chats.revision += 1;
    state.window.leave_overlay(crate::focus::Overlay::ChatStash);
    state.window.open_overlay_focus(
        crate::focus::Overlay::ChatHistory,
        history_filter_key(pane),
        true,
        crate::focus::FocusReturn::Control {
            key: composer_key(pane),
            ring: false,
        },
        tx,
    );
    true
}

fn filtered_history(state: &State, pop: &HistoryPopover) -> Vec<String> {
    let mut entries = state
        .window
        .desk
        .chats
        .talks
        .get(&pop.session)
        .map(|talk| {
            all_history(
                state
                    .facts
                    .chats
                    .get(&pop.session)
                    .map(std::sync::Arc::as_ref),
                talk,
            )
        })
        .unwrap_or_default();
    entries.reverse();
    let query = pop.query.text.to_lowercase();
    let terms: Vec<&str> = query.split_whitespace().collect();
    if terms.is_empty() {
        return entries;
    }
    entries
        .into_iter()
        .filter(|entry| {
            let lower = files::by_name(entry).to_lowercase();
            terms.iter().all(|term| lower.contains(term))
        })
        .collect()
}

pub(super) fn history_popover_overlay(state: &State, pop: &HistoryPopover, t: &Tokens) -> El {
    let pane = &pop.pane;
    let anchor = composer_key(pane);
    let key = format!("tile.{pane}.chat.history.popover");
    let matches = filtered_history(state, pop);
    let highlighted = pop.highlighted.min(matches.len().saturating_sub(1));
    let active = matches
        .get(highlighted)
        .map(|_| format!("tile.{pane}.chat.history.item.{highlighted}"));
    let filter_input = TextInput::new(&pop.query)
        .key(history_filter_key(pane))
        .label("Search prompt history")
        .placeholder("Search prompt history")
        .active_descendant(active)
        .on_edit(|state: &mut State| {
            &mut state
                .window
                .desk
                .chats
                .history_popover
                .as_mut()
                .expect("history popover open")
                .query
        })
        .on_change(|state: &mut State, _: &mut Tx| {
            if let Some(pop) = state.window.desk.chats.history_popover.as_mut() {
                pop.highlighted = 0;
            }
            changed(state);
        })
        .on_submit(|state: &mut State, tx: &mut Tx| pick_highlighted_history(state, tx))
        .on_key(history_filter_key_event);
    let mut popover = Popover::new(key.clone(), "Prompt history")
        .reading()
        .about(Block::custom(
            format!("{key}.search"),
            El::from(line_box(filter_input, FieldState::Ready, t)).w_full(),
        ));
    if matches.is_empty() {
        popover = popover.push(Block::custom(
            format!("{key}.empty"),
            words("No matching prompts", Type::Small, t.text_tertiary),
        ));
    } else {
        let rows: Vec<El> = matches
            .iter()
            .enumerate()
            .map(|(i, entry)| {
                let chosen = entry.clone();
                let said = files::by_name(entry);
                ListRow::new(
                    format!("tile.{pane}.chat.history.item.{i}"),
                    one_line(&said),
                )
                .role("option")
                .unfocusable()
                .title(snippet(one_line(&said).into()).text)
                .chosen(i == highlighted)
                .cursor(i == highlighted)
                .selected(i == highlighted)
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    apply_history_entry(state, chosen.clone(), tx)
                })
                .build(t)
            })
            .collect();
        let list = col()
            .key(format!("tile.{pane}.chat.history.list"))
            .w_full()
            .max_h(180.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .scroll_bar_styled(attn_ui::scroll_bar(t))
            .children(rows);
        popover = popover.push(Block::custom(format!("{key}.list"), list));
        if let Some(preview_text) = matches.get(highlighted) {
            let preview = col()
                .key(format!("tile.{pane}.chat.history.preview"))
                .w_full()
                .max_h(120.0)
                .clip_fade_linear(0.0, 0.0, 0.0, 16.0)
                .child(
                    words(files::by_name(preview_text), Type::Body, t.text_primary)
                        .w_full()
                        .wrap(),
                );
            popover = popover.push(Block::custom(format!("{key}.preview_box"), preview));
        }
    }
    let surface = popover
        .build(t)
        .modal_tx(true, close_history_popover)
        .modal_primary_repost(true)
        .modal_wheel_through(true)
        .focus_return(anchor.clone());
    rune_kit::popover::anchored(attn_ui::kit(t), surface, &anchor, Placement::TopStart, 4.0)
}

fn history_filter_key_event(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift {
        return false;
    }
    match ev.key {
        Key::Escape => {
            close_history_popover(state, tx);
            true
        }
        Key::Up => {
            step_history_popover(state, -1, tx);
            true
        }
        Key::Down => {
            step_history_popover(state, 1, tx);
            true
        }
        Key::Enter => {
            pick_highlighted_history(state, tx);
            true
        }
        _ => false,
    }
}

fn step_history_popover(state: &mut State, delta: isize, tx: &mut Tx) {
    let count = state
        .window
        .desk
        .chats
        .history_popover
        .as_ref()
        .map(|pop| filtered_history(state, pop).len())
        .unwrap_or(0);
    if count == 0 {
        return;
    }
    if let Some(pop) = state.window.desk.chats.history_popover.as_mut() {
        let next = (pop.highlighted as isize + delta).rem_euclid(count as isize) as usize;
        pop.highlighted = next;
        let item_key = format!("tile.{}.chat.history.item.{next}", pop.pane);
        changed(state);
        tx.scroll_into_view(item_key);
    }
}

fn pick_highlighted_history(state: &mut State, tx: &mut Tx) {
    let picked = state
        .window
        .desk
        .chats
        .history_popover
        .as_ref()
        .and_then(|pop| {
            let matches = filtered_history(state, pop);
            let idx = pop.highlighted.min(matches.len().saturating_sub(1));
            matches.into_iter().nth(idx)
        });
    match picked {
        Some(text) => apply_history_entry(state, text, tx),
        None => close_history_popover(state, tx),
    }
}

fn apply_history_entry(state: &mut State, text: String, tx: &mut Tx) {
    let Some(pop) = state.window.desk.chats.history_popover.take() else {
        return;
    };
    let talk = talk_of(state, &pop.session);
    let composed = talk.composed();
    talk.compose([Message { text, ..composed }]);
    talk.history_nav = None;
    changed(state);
    if state
        .window
        .pop_overlay(crate::focus::Overlay::ChatHistory, tx)
        .is_none()
    {
        tx.focus_and_reveal(composer_key(&pop.pane), false);
    }
}

fn close_history_popover(state: &mut State, tx: &mut Tx) {
    let Some(pop) = state.window.desk.chats.history_popover.take() else {
        return;
    };
    changed(state);
    if state
        .window
        .pop_overlay(crate::focus::Overlay::ChatHistory, tx)
        .is_none()
    {
        tx.focus_and_reveal(composer_key(&pop.pane), false);
    }
}

fn composer_keys(
    state: &mut State,
    (pane, session): (&str, &str),
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    talk_of(state, session).writing = false;
    let again = place::escaped_before(state, session);
    if let Some(command) = state
        .keymap
        .scoped_command(crate::keymap::CommandScope::Chat, ev, tx)
        && run_scoped(state, pane, session, command, tx)
    {
        return true;
    }
    if chord("mod+c").matches_on(ev, attn_ui::platform())
        && !talk_of(state, session).draft.has_any_selection()
        && let Some(words) = tx.text_selection().map(|s| s.text().to_owned())
    {
        tx.copy(words);
        return true;
    }
    if chord("ctrl+r").matches_on(ev, attn_ui::platform()) {
        return open_history_popover(state, pane, session, tx);
    }
    if chord(CODE_MARK_CHORD).matches_on(ev, attn_ui::platform()) {
        talk_of(state, session).draft.toggle_mark(Mark::Code);
        changed(state);
        return true;
    }
    if chord(QUEUE_CHORD).matches_on(ev, attn_ui::platform()) {
        say(state, session, Send::Queue, tx);
        return true;
    }
    if chord(STRIKE_MARK_CHORD).matches_on(ev, attn_ui::platform()) {
        talk_of(state, session).draft.toggle_mark(Mark::Strike);
        changed(state);
        return true;
    }
    if !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt && !ev.mods.shift {
        let slash_names: Vec<String> = state
            .facts
            .chats
            .get(session)
            .zip(state.window.desk.chats.talks.get(session))
            .map(|(chat, talk)| {
                active_slash_matches(chat, talk)
                    .into_iter()
                    .map(|cmd| cmd.name)
                    .collect()
            })
            .unwrap_or_default();
        if !slash_names.is_empty() {
            match ev.key {
                Key::Up => {
                    let talk = talk_of(state, session);
                    let len = slash_names.len();
                    talk.slash_index = (talk.slash_index + len - 1) % len;
                    let idx = talk.slash_index;
                    changed(state);
                    tx.scroll_into_view(format!("tile.{pane}.chat.commands.item.{idx}"));
                    return true;
                }
                Key::Down => {
                    let talk = talk_of(state, session);
                    talk.slash_index = (talk.slash_index + 1) % slash_names.len();
                    let idx = talk.slash_index;
                    changed(state);
                    tx.scroll_into_view(format!("tile.{pane}.chat.commands.item.{idx}"));
                    return true;
                }
                Key::Tab | Key::Enter => {
                    let idx = talk_of(state, session)
                        .slash_index
                        .min(slash_names.len().saturating_sub(1));
                    let name = slash_names[idx].clone();
                    apply_slash_command(state, pane, session, &name, tx);
                    return true;
                }
                Key::Escape => {
                    let talk = talk_of(state, session);
                    talk.caret_after_typing = None;
                    changed(state);
                    return true;
                }
                _ => {}
            }
        }
    }
    if ev.mods.shift && !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt && ev.key == Key::Enter {
        if composer_md::handle_shift_enter(&mut talk_of(state, session).draft) {
            changed(state);
            return true;
        }
        return false;
    }
    if ev.mods.shift && !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt && ev.key == Key::Up {
        if talk_of(state, session).draft.text.is_empty() {
            return open_history_popover(state, pane, session, tx);
        }
        return false;
    }
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift {
        return false;
    }
    match &ev.key {
        Key::Up => return step_history(state, session, true),
        Key::Down => return step_history(state, session, false),
        Key::Enter => {
            let draft = &mut talk_of(state, session).draft;
            if composer_md::enter_block(draft) {
                changed(state);
                return true;
            }
            if draft.active_block() == rune::Block::Code {
                return false;
            }
            if draft.active_block() != rune::Block::Paragraph && !composer_md::has_message(draft) {
                draft.set_block(rune::Block::Paragraph);
                changed(state);
                return true;
            }
            send(state, session, tx);
        }
        Key::Escape => {
            let chat = state.facts.chats.get(session);
            let tile = state.window.desk.chats.tiles.get(session);
            let is_working = chat.zip(tile).is_some_and(|(chat, tile)| tile.works(chat));
            let is_stopping = chat.is_some_and(|chat| stopping(chat));
            if is_working && !is_stopping {
                if place::back_to_latest(state, (pane, session), tx)
                    || super::failure::close_warning(state, session, tx)
                {
                    return true;
                }
                stop(state, session, tx);
            } else if close_refused(state, session, tx)
                || super::failure::close_pick(state, session, tx)
            {
                state.tick(tx);
                return true;
            } else if place::back_to_latest(state, (pane, session), tx)
                || super::failure::close_warning(state, session, tx)
            {
                return true;
            } else if !super::failure::close_failure(state, session, tx)
                && !super::tree::close(state, (pane, session), tx)
                && !place::escaped(state, (pane, session), again, tx)
            {
                super::read(state, pane);
                tx.blur();
            }
            state.tick(tx);
        }
        _ => return false,
    }
    true
}

fn composer_actions(
    (pane, session): (&str, &str),
    chat: &Chat,
    talk: &Talk,
    (tile, can_continue, still): (Option<&Tile>, bool, bool),
    t: &Tokens,
) -> Vec<El> {
    let waits = tile.is_some_and(super::approval::waits);
    let works = tile.map_or(working(chat), |tile| tile.works(chat));
    let is_stopping = works && stopping(chat);
    let has_message = composer_md::has_message(&talk.draft);
    let act = |glyph: &'static rune::Icon,
               label: &'static str,
               key: &str,
               hint: String,
               tone: ActionTone,
               run: fn(&mut State, &str, &mut Tx)| {
        let session = session.to_owned();
        chat_icon_action(format!("tile.{pane}.chat.{key}"), glyph, label, tone, t)
            .description(hint)
            .on_press(move |state: &mut State, tx: &mut Tx| run(state, &session, tx))
    };
    let stop_button = |hint: &str| match is_stopping {
        true => chat_stopping_action(format!("tile.{pane}.chat.stop"), still, t),
        false => act(
            &icon::STOP_SOLID,
            "Stop",
            "stop",
            hint.to_owned(),
            ActionTone::Danger,
            stop,
        ),
    };
    if talk.away.is_some() {
        if works {
            return vec![stop_button("Escape at the latest place")];
        }
        let refused = place::cannot_send(chat, talk, tile);
        let tone = match has_message && refused.is_none() {
            true => ActionTone::Primary,
            false => ActionTone::Muted,
        };
        let send = act(
            &icon::ARROW_UP,
            "Send",
            "send",
            "Return".to_owned(),
            tone,
            send_click,
        );
        return vec![match refused {
            Some(why) => send.disabled(true).help(why),
            None => send,
        }];
    }
    let mut acts = Vec::new();
    if works {
        let (glyph, label, hint, tone) = if waits {
            (
                &icon::ARROW_UP,
                "Send",
                "Return".to_owned(),
                ActionTone::Primary,
            )
        } else {
            let tone = if has_message {
                ActionTone::Primary
            } else {
                ActionTone::Muted
            };
            let hint = format!("Return, or {} to queue", chord_label(QUEUE_CHORD));
            (&icon::STEER, "Steer", hint, tone)
        };
        acts.push(act(glyph, label, "send", hint, tone, send_click));
        acts.push(stop_button("Escape"));
    } else {
        if can_continue {
            acts.push(act(
                &icon::PLAY,
                "Continue",
                "continue",
                crate::keymap::scoped_label(
                    crate::keymap::ScopedCommand::ChatContinue,
                    attn_ui::platform(),
                ),
                if !has_message {
                    ActionTone::Primary
                } else {
                    ActionTone::Muted
                },
                continue_click,
            ));
        }
        acts.push(act(
            &icon::ARROW_UP,
            "Send",
            "send",
            "Return".to_owned(),
            if has_message {
                ActionTone::Primary
            } else {
                ActionTone::Muted
            },
            send_click,
        ));
    }
    acts
}

const TARGET: &str = "chat.";

pub(crate) fn session_of_target(id: &str) -> Option<&str> {
    id.strip_prefix(TARGET)
}

pub(crate) fn model_target(session: &str) -> RouteTarget {
    RouteTarget {
        id: format!("{TARGET}{session}"),
        read: |state, id| {
            let session = session_of_target(id)?;
            let (host, agent) = machine_and_picked_harness(state, session)?;
            (state.facts.desktops.iter().flat_map(|d| d.panes.iter()))
                .any(|pane| pane.session_id == session)
                .then_some(())?;
            let model = state.facts.chats.get(session)?.state()?.get("model")?;
            let named = running_model(state, session)?;
            let effort = model.get("effort").and_then(Value::as_str).unwrap_or("");
            let rules = Rules {
                host,
                harnesses: (state.facts.harnesses.iter())
                    .filter(|h| h.id == agent || h.chat.as_ref().is_some_and(|a| a.offered))
                    .filter(|h| h.chat.is_some())
                    .map(|h| RouteHarness::through(h, crate::harness::catalog::CHAT_KIND))
                    .collect(),
                model_required: true,
                ..Rules::default()
            };
            Some((Route::new(&agent, &named, effort), rules))
        },
        write: |state, id, route, tx| {
            let Some(session) = session_of_target(id).map(str::to_owned) else {
                return;
            };
            let keeps_model = machine_and_picked_harness(state, &session)
                .is_some_and(|(_, picked)| picked == route.harness)
                && running_model(state, &session).as_deref() == Some(&route.model);
            let switches =
                machine_and_agent(state, &session).is_some_and(|(_, agent)| agent != route.harness);
            let of = attn_protocol::SessionID::new(&session);
            act_or_refuse(
                state,
                &session,
                "Could not switch the model",
                |request_id| ChatModelMessage {
                    request_id,
                    session_id: of,
                    harness: switches.then_some(route.harness),
                    model: if keeps_model {
                        String::new()
                    } else {
                        route.model
                    },
                    effort: Some(route.effort).filter(|effort| !effort.is_empty()),
                    ..ChatModelMessage::new()
                },
                |_, _| {},
                tx,
            );
        },
    }
}

fn running_model(state: &State, session: &str) -> Option<String> {
    let model = state.facts.chats.get(session)?.state()?.get("model")?;
    let id = model.get("model").and_then(Value::as_str);
    Some(id.unwrap_or_default().to_owned())
}

fn machine_and_picked_harness(state: &State, session: &str) -> Option<(String, String)> {
    let (host, agent) = machine_and_agent(state, session)?;
    let picked = (state.facts.chats.get(session))
        .and_then(|chat| chat.state())
        .and_then(|chat| chat.get("model"))
        .and_then(|model| model.get("harness"))
        .and_then(Value::as_str)
        .map_or(agent, str::to_owned);
    Some((host, picked))
}

fn machine_and_agent(state: &State, session: &str) -> Option<(String, String)> {
    let session = state
        .facts
        .sessions
        .iter()
        .find(|s| s.id.as_str() == session)?;
    Some((
        session.host.clone().unwrap_or_default(),
        session.agent.clone(),
    ))
}

pub(super) fn models<'a>(
    state: &'a State,
    host: &str,
    agent: &str,
) -> &'a [attn_protocol::HarnessModel] {
    let discovery = (state.facts.harnesses.iter())
        .any(|h| h.id == agent && h.chat.as_ref().is_some_and(|a| a.options.discovery));
    crate::settings::discovered_models(
        state,
        host,
        agent,
        crate::harness::catalog::CHAT_KIND,
        discovery,
    )
}

pub(super) fn discover(state: &mut State, sessions: &[String], tx: &mut Tx) {
    let targets: Vec<RouteTarget> = sessions.iter().map(|s| model_target(s)).collect();
    crate::settings::discover_routes(state, &targets, tx);
}
