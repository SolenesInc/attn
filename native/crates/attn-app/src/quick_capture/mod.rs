pub mod automation;
mod earlier;
mod history;
mod keeping;
#[cfg(target_os = "macos")]
pub mod mac;
mod previews;
pub(crate) mod shortcut;
pub use shortcut::{DEFAULT as DEFAULT_SHORTCUT, stored as stored_shortcut};
mod view;

use std::path::PathBuf;
use std::sync::Arc;

use attn_client::{Commands, Connection, Facts, Reply, Slices, Store, Subscription};
use attn_protocol::{
    QuickCaptureGetMessage, QuickCaptureMailbox, QuickCaptureRecord, QuickCaptureResultMessage,
    QuickCaptureSendMessage,
};
use rune::{AppSpec, Key, KeyEvent, TextEdit, Tx};

use crate::State;
use crate::draft_keeping::{Keeper, Keeping, Kept, put_down};
use crate::draft_local::{self, Place};
use crate::requests::{Answer, Requests};
use crate::uploads::{File, let_go};

pub(crate) use history::History;

/// The mailbox a new draft goes to: the profile's chief, the roster's first entry.
pub(crate) const CHIEF: &str = "chief";
/// The panel's size in points.
pub const SIZE: (f32, f32) = (560.0, 390.0);
/// The setting that stores the global shortcut; empty turns it off.
pub const SHORTCUT_SETTING: &str = "capture.shortcut";

pub type Update = Box<dyn FnOnce(&mut Panel, &mut Tx) + Send>;

pub trait Window: Send + Sync {
    fn show(&self);
    fn hide(&self, holding_keys: bool) -> HandBack;
    fn take_keys(&self);
    fn update(&self, update: Update);
    fn bind(&self, shortcut: Option<&rune::Shortcut>) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandBack {
    NoOrigin,
    KeptByAttn,
    HidAttn,
    AttnNotInFront,
    Returned,
    OriginGone,
    Declined,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Face {
    #[default]
    Compose,
    Recent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Busy {
    #[default]
    Idle,
    /// A send waits for the draft's files.
    Uploading,
    Saving,
    Checking,
}

/// The capture being written, under the id it will be sent with. A profile has one.
#[derive(Default)]
pub(crate) struct Draft {
    pub id: String,
    pub text: TextEdit,
    pub mailbox: String,
    pub files: Vec<File>,
    pub uncertain: bool,
    keeping: Keeping,
}

impl Draft {
    /// Whether `record` is this capture as it is written here, not as another machine sent it.
    fn sent_as(&self, record: &QuickCaptureRecord) -> bool {
        let sent = |file: &File| record.attachments.iter().any(|at| at.id == file.id);
        record.content == self.text.text
            && record.attachments.len() == self.files.len()
            && self.files.iter().all(sent)
    }

    /// Makes what is written here a capture of its own, without the files `record` took along.
    fn apart_from(&mut self, record: &QuickCaptureRecord) {
        self.id = uuid::Uuid::new_v4().to_string();
        self.uncertain = false;
        (self.files).retain(|file| record.attachments.iter().all(|at| at.id != file.id));
    }

    pub(crate) fn profile(&self) -> &str {
        &self.keeping.profile
    }

    pub(crate) fn refusal(&self) -> Option<&str> {
        self.keeping.sync.last_error()
    }

    /// Lets go of the files, and starts a capture with nothing in it and nothing to undo.
    fn empty(&mut self) -> Vec<File> {
        let files = std::mem::take(&mut self.files);
        self.uncertain = false;
        self.text.replace_text("");
        self.adopt(&serde_json::Value::Null);
        files
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mailbox {
    pub id: String,
    pub name: String,
    pub in_session: bool,
}

#[derive(Default)]
pub struct Panel {
    pub(crate) facts: Facts,
    daemon: Commands,
    requests: Requests<Panel>,
    window: Option<Arc<dyn Window>>,
    data_dir: PathBuf,
    pub(crate) shown: bool,
    pub(crate) face: Face,
    pub(crate) draft: Draft,
    pub(crate) busy: Busy,
    pub(crate) saved_for: Option<String>,
    pub(crate) error: Option<String>,
    pub(crate) picking: Option<usize>,
    pub(crate) history: History,
    pub(crate) dropping: bool,
    pub(crate) key_window: bool,
    pub(crate) hand_back: Option<HandBack>,
    pub(crate) previews: previews::Previews,
    wall: crate::WallClock,
    pub(crate) today: i64,
    leader: Option<crate::shell::Leader>,
}

const READS: Slices = Slices::CONNECTION
    .union(Slices::PROFILES)
    .union(Slices::CREW)
    .union(Slices::SETTINGS)
    .union(Slices::CAPTURE_READS)
    .union(Slices::DRAFTS);

pub fn bind(
    store: &Store,
    daemon: Commands,
    window: Arc<dyn Window>,
    data_dir: PathBuf,
    wall: crate::WallClock,
    deliver: impl Fn(Update) + Send + Sync + 'static,
) -> Subscription {
    let deliver = Arc::new(deliver);
    let woken = deliver.clone();
    let wake: rune::Waker = Arc::new(move || woken(Box::new(|_, _| {})));
    deliver(Box::new(move |panel, _| {
        panel.previews.start(wake);
        panel.wall = wall;
        panel.daemon = daemon;
        panel.window = Some(window);
        panel.data_dir = data_dir;
    }));
    store.subscribe(READS, move |facts, _| {
        let facts = facts.clone();
        deliver(Box::new(move |panel, tx| {
            panel.facts = facts;
            follow(panel, tx);
        }));
    })
}

pub fn app() -> rune::App<Panel> {
    rune::App::new(AppSpec {
        on_key: Some(on_key),
        poll: Some(poll),
        fonts: attn_ui::FONTS,
        families: attn_ui::FAMILIES,
        min_size: Some(SIZE),
        ..AppSpec::new("Quick Capture", SIZE, Panel::default, view::view)
    })
}

pub(crate) fn open(state: &State) {
    if let Some(window) = &state.capture {
        window.show();
        window.update(Box::new(opened));
    }
}

pub(crate) fn hand(state: &State, replies: &[Reply]) {
    if let (Some(window), false) = (&state.capture, replies.is_empty()) {
        let replies = replies.to_vec();
        window.update(Box::new(move |panel, tx| {
            panel.requests.inbox.extend(replies);
            answer(panel, tx);
        }));
    }
}

impl Panel {
    pub(crate) fn connected(&self) -> bool {
        self.facts.connection == Connection::Connected && !self.facts.profiles.selected.is_empty()
    }

    pub(crate) fn roster(&self) -> Vec<Mailbox> {
        let profile = &self.facts.profiles.selected;
        let mut members: Vec<_> = self
            .facts
            .crew
            .iter()
            .filter(|m| m.profile_id.as_str() == profile)
            .collect();
        members.sort_by_key(|m| !m.chief.unwrap_or(false));
        members
            .into_iter()
            .map(|m| Mailbox {
                id: m.id.clone(),
                name: m.name.clone(),
                in_session: m.binding_session.is_some(),
            })
            .collect()
    }

    pub(crate) fn mailbox(&self) -> String {
        if self.draft.mailbox == CHIEF {
            self.roster()
                .first()
                .map_or_else(|| CHIEF.to_owned(), |m| m.id.clone())
        } else {
            self.draft.mailbox.clone()
        }
    }

    pub(crate) fn label(&self, id: &str) -> String {
        self.roster()
            .into_iter()
            .find(|m| m.id == id)
            .map(|m| m.name)
            .unwrap_or_else(|| {
                if id == CHIEF {
                    "Chief".to_owned()
                } else {
                    id.to_owned()
                }
            })
    }

    /// Whether the panel knows whose draft it holds.
    pub(crate) fn open(&self) -> bool {
        !self.draft.profile().is_empty()
    }

    pub(crate) fn editable(&self) -> bool {
        self.open() && !self.draft.uncertain && self.busy == Busy::Idle
    }

    pub(crate) fn can_send(&self) -> bool {
        self.open()
            && self.busy == Busy::Idle
            && (!self.draft.text.text.trim().is_empty() || !self.draft.files.is_empty())
    }

    pub(crate) fn edited(&mut self) {
        self.saved_for = None;
    }

    fn put_down(&mut self) {
        let profile = self.draft.profile().to_owned();
        put_down(
            &mut self.draft,
            &profile,
            &draft_local::root(&self.data_dir),
        );
    }

    pub(crate) fn attach(&mut self, files: Vec<Result<File, String>>) {
        if !self.open() {
            self.error =
                Some("Draft is still loading. Try adding the file again when it is ready.".into());
            return;
        }
        if !self.editable() {
            return;
        }
        self.edited();
        for file in files {
            match file {
                Ok(file) => self.draft.files.push(file),
                Err(why) => self.error = Some(why),
            }
        }
    }

    pub(crate) fn take_keys(&self) {
        if let Some(window) = &self.window {
            window.take_keys();
        }
    }

    pub(crate) fn hide(&mut self) {
        if let Some(window) = &self.window {
            self.hand_back = Some(window.hide(self.key_window));
        }
        hidden(self);
    }
}

pub(crate) fn result(answer: Answer) -> Result<attn_protocol::QuickCaptureResult, Failure> {
    let reply = replied(answer)?;
    let Some(m) = reply.parse::<QuickCaptureResultMessage>() else {
        return Err(unreadable(&reply));
    };
    if m.success {
        return Ok(m.result.unwrap_or_default());
    }
    Err(Failure::Refused {
        code: m.error_code.unwrap_or_default(),
        error: (m.error.filter(|e| !e.is_empty()))
            .unwrap_or_else(|| "Quick capture request failed".into()),
    })
}

fn replied(answer: Answer) -> Result<Reply, Failure> {
    match answer {
        Answer::Reply(reply) => Ok(reply),
        Answer::NotSent | Answer::Dropped => Err(Failure::Lost),
    }
}

fn unreadable(reply: &Reply) -> Failure {
    Failure::Refused {
        code: String::new(),
        error: reply.body["error"]
            .as_str()
            .unwrap_or("Quick capture request failed")
            .to_owned(),
    }
}

pub(crate) enum Failure {
    Lost,
    Refused { code: String, error: String },
}

impl Failure {
    pub(crate) fn say(&self) -> String {
        match self {
            Failure::Lost => NOT_CONNECTED.into(),
            Failure::Refused { error, .. } => error.clone(),
        }
    }
}

const SENT_ELSEWHERE: &str = "An earlier version of this message was sent from another machine. What you wrote since is here, not sent.";

const NOT_CONNECTED: &str = "Quick Capture is not connected. Your draft is retained.";

fn follow(panel: &mut Panel, tx: &mut Tx) {
    let profile = panel.facts.profiles.selected.clone();
    if !profile.is_empty() && profile != panel.draft.profile() {
        turn_to(panel, &profile);
    }
    if !panel.connected() {
        for then in panel.requests.unanswerable(attn_client::Reach::Home) {
            then(panel, Answer::Dropped, tx);
        }
        if panel.busy == Busy::Uploading {
            fail_with(panel, NOT_CONNECTED.into());
        }
    }
    check(panel, tx);
    history::follow(panel, tx);
}

fn turn_to(panel: &mut Panel, profile: &str) {
    drop(panel.requests.unanswerable(attn_client::Reach::Home));
    panel.put_down();
    panel.previews.forget();
    panel.busy = Busy::Idle;
    panel.face = Face::Compose;
    panel.picking = None;
    panel.saved_for = None;
    panel.error = None;
    panel.history = History::default();
    let _ = panel.draft.empty();
    panel.draft.keeping = Keeping::of(profile);
    let root = draft_local::root(&panel.data_dir);
    if let Some(place) = Place::of(&root, (profile, Draft::KIND.as_str(), profile)) {
        earlier::bring_over(&panel.data_dir, profile, &place);
        if let Some(copy) = place.read() {
            Draft::restore(panel, profile, &place, copy);
        }
    }
}

fn opened(panel: &mut Panel, tx: &mut Tx) {
    panel.shown = true;
    panel.face = Face::Compose;
    panel.picking = None;
    tx.focus_and_reveal(view::MESSAGE, false);
    check(panel, tx);
}

fn hidden(panel: &mut Panel) {
    panel.shown = false;
    panel.face = Face::Compose;
    panel.picking = None;
    history::forget(panel);
}

pub(crate) fn send(panel: &mut Panel, tx: &mut Tx) {
    if !panel.can_send() {
        return;
    }
    if !panel.connected() {
        panel.error = Some(NOT_CONNECTED.into());
        return;
    }
    panel.busy = Busy::Saving;
    if panel.draft.uncertain {
        let capture = panel.draft.id.clone();
        panel.ask(
            |request_id| get(capture, request_id),
            |panel, answer, tx| match found(answer) {
                Ok(Some(record)) => accept(panel, record, true, tx),
                Ok(None) => {
                    panel.draft.uncertain = false;
                    submit(panel, tx);
                }
                Err(failure) => fail(panel, failure, tx),
            },
            tx,
        );
    } else {
        panel.draft.files.iter_mut().for_each(File::try_again);
        submit(panel, tx);
    }
}

fn submit(panel: &mut Panel, tx: &mut Tx) {
    if panel.draft.files.iter().any(File::uploading) {
        panel.busy = Busy::Uploading;
        return;
    }
    let failed = (panel.draft.files.iter()).find_map(|f| Some((&f.name, f.failed()?)));
    if let Some((name, why)) = failed {
        let said = format!("Cannot attach {name}: {why}");
        return fail_with(panel, said);
    }
    panel.busy = Busy::Saving;
    panel.draft.uncertain = true;
    panel.put_down();
    let draft = &panel.draft;
    let message = QuickCaptureSendMessage {
        capture_id: draft.id.clone(),
        mailbox: QuickCaptureMailbox {
            kind: attn_protocol::QuickCaptureMailboxKind::CrewMember,
            member_id: Some(panel.mailbox()),
            session_id: None,
        },
        content: draft.text.text.clone(),
        attachment_ids: draft.files.iter().map(|f| f.id.clone()).collect(),
        ..QuickCaptureSendMessage::new()
    };
    panel.ask(
        |request_id| QuickCaptureSendMessage {
            request_id: Some(request_id),
            ..message
        },
        |panel, answer, tx| match result(answer) {
            Ok(attn_protocol::QuickCaptureResult {
                record: Some(record),
                ..
            }) => accept(panel, record, true, tx),
            Ok(_) => fail_with(
                panel,
                "The daemon did not return a saved quick capture receipt. Your draft is retained."
                    .into(),
            ),
            Err(failure) => fail(panel, failure, tx),
        },
        tx,
    );
}

fn fail(panel: &mut Panel, failure: Failure, tx: &mut Tx) {
    fail_with(panel, failure.say());
    check(panel, tx);
}

fn fail_with(panel: &mut Panel, error: String) {
    panel.busy = Busy::Idle;
    panel.error = Some(error);
}

fn get(capture: String, request_id: String) -> QuickCaptureGetMessage {
    QuickCaptureGetMessage {
        request_id: Some(request_id),
        capture_id: capture,
        ..QuickCaptureGetMessage::new()
    }
}

fn found(answer: Answer) -> Result<Option<QuickCaptureRecord>, Failure> {
    match result(answer) {
        Ok(result) => Ok(result.record),
        Err(Failure::Refused { code, .. }) if code == "quick_capture_not_found" => Ok(None),
        Err(failure) => Err(failure),
    }
}

fn check(panel: &mut Panel, tx: &mut Tx) {
    if !(panel.draft.uncertain && panel.busy == Busy::Idle && panel.connected()) {
        return;
    }
    panel.busy = Busy::Checking;
    let capture = panel.draft.id.clone();
    panel.ask(
        |request_id| get(capture, request_id),
        |panel, answer, tx| {
            panel.busy = Busy::Idle;
            match found(answer) {
                Ok(Some(record)) => accept(panel, record, false, tx),
                Ok(None) => {
                    panel.draft.uncertain = false;
                    panel.error =
                        Some("Not yet saved. You can edit or send this draft again.".into());
                }
                Err(failure) => panel.error = Some(failure.say()),
            }
        },
        tx,
    );
}

fn accept(panel: &mut Panel, record: QuickCaptureRecord, hide: bool, tx: &mut Tx) {
    if !panel.draft.sent_as(&record) {
        panel.draft.apart_from(&record);
        return fail_with(panel, SENT_ELSEWHERE.into());
    }
    let _ = panel.draft.empty();
    panel.busy = Busy::Idle;
    panel.error = None;
    panel.saved_for = record.mailbox.member_id.clone();
    history::sent(panel, tx);
    if hide && panel.shown {
        panel.hide();
    }
}

pub(crate) fn discard(panel: &mut Panel, tx: &mut Tx) {
    if panel.busy != Busy::Idle {
        return;
    }
    if panel.draft.uncertain {
        panel.error = Some(
            "Resolve this submission before discarding it. Use Retry to check whether it was saved."
                .into(),
        );
        return;
    }
    panel.error = None;
    for file in panel.draft.empty() {
        forget_file(panel, &file, tx);
    }
    tx.focus_and_reveal(view::BACK, false);
}

pub(crate) fn remove(panel: &mut Panel, id: &str, tx: &mut Tx) {
    if !panel.editable() {
        return;
    }
    if let Some(at) = panel.draft.files.iter().position(|file| file.id == id) {
        let removed = panel.draft.files.remove(at);
        forget_file(panel, &removed, tx);
    }
    tx.focus_and_reveal(view::MESSAGE, false);
}

fn forget_file(panel: &mut Panel, file: &File, tx: &mut Tx) {
    let profile = panel.draft.profile().to_owned();
    let_go::<Draft>(panel, &profile, file, tx);
}

pub(crate) fn pick(panel: &mut Panel, mailbox: String, tx: &mut Tx) {
    if !panel.editable() {
        return;
    }
    panel.draft.mailbox = mailbox;
    panel.picking = None;
    panel.edited();
    tx.focus_and_reveal(view::MESSAGE, false);
}

pub(crate) fn toggle_picker(panel: &mut Panel, tx: &mut Tx) {
    if !panel.editable() {
        return;
    }
    tx.focus_and_reveal(view::MESSAGE, false);
    panel.face = Face::Compose;
    panel.picking = match panel.picking {
        Some(_) => None,
        None => {
            let mailbox = panel.mailbox();
            Some(
                panel
                    .roster()
                    .iter()
                    .position(|m| m.id == mailbox)
                    .unwrap_or(0),
            )
        }
    };
}

pub(crate) fn on_picker_key(panel: &mut Panel, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let mods = ev.mods;
    if let (Some(at), false) = (panel.picking, mods.cmd || mods.ctrl || mods.alt) {
        let count = panel.roster().len();
        let step = |by: usize| (at + by) % count.max(1);
        match &ev.key {
            Key::Down => panel.picking = Some(step(1)),
            Key::Up => panel.picking = Some(step(count.max(1) - 1)),
            Key::Home => panel.picking = Some(0),
            Key::End => panel.picking = Some(count.saturating_sub(1)),
            Key::Enter | Key::Text(_)
                if ev.key == Key::Enter || ev.key == Key::Text(" ".into()) =>
            {
                if let Some(m) = panel.roster().get(at) {
                    pick(panel, m.id.clone(), tx);
                }
            }
            Key::Tab => panel.picking = None,
            Key::Escape => panel.picking = None,
            _ => return false,
        }
        return true;
    }
    false
}

fn on_key(panel: &mut Panel, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let mods = ev.mods;
    if on_picker_key(panel, ev, tx) || shortcut(panel, ev, tx) || text_size(panel, ev, tx) {
        return true;
    }
    if ev.key == Key::Escape {
        match panel.face {
            Face::Recent => history::close(panel, tx),
            Face::Compose => panel.hide(),
        }
        return true;
    }
    if panel.face == Face::Recent && !(mods.cmd || mods.ctrl || mods.alt || mods.shift) {
        match ev.key {
            Key::Up => history::step(panel, -1),
            Key::Down => history::step(panel, 1),
            _ => return false,
        }
        return true;
    }
    false
}

fn text_size(panel: &mut Panel, ev: &KeyEvent, tx: &mut Tx) -> bool {
    use crate::keymap::{self, Focus, Keymap, Press};
    use crate::keys::{follow_leader, start_leader};
    let setting = panel
        .facts
        .settings
        .get(keymap::SETTING)
        .map(String::as_str);
    let keymap = Keymap::from_setting(setting, attn_ui::platform());
    if let Some(second) = follow_leader(&mut panel.leader, &keymap, ev, tx) {
        if let Some(action) = second {
            size_text(panel, &action);
        }
        return true;
    }
    let focus = Focus {
        field: tx.text_focused(),
        ..Focus::default()
    };
    match keymap.press(ev, tx, focus) {
        Press::Action(action) => size_text(panel, &action),
        Press::Leader { chord, sequences } => {
            let sequences: Vec<_> = sequences
                .into_iter()
                .filter(|(action, _)| sizes_text(action))
                .collect();
            if sequences.is_empty() {
                return false;
            }
            start_leader(&mut panel.leader, chord, sequences, tx);
            true
        }
        Press::Unbound | Press::Scoped(_) | Press::Held(_) => false,
    }
}

fn sizes_text(action: &crate::action::Action) -> bool {
    use crate::action::Action;
    matches!(
        action,
        Action::UiIncreaseFontSize | Action::UiDecreaseFontSize | Action::UiResetFontSize
    )
}

fn size_text(panel: &Panel, action: &crate::action::Action) -> bool {
    if !sizes_text(action) {
        return false;
    }
    if let Some(message) = crate::settings::appearance::ui_scale_step(&panel.facts.settings, action)
    {
        let _ = panel.daemon.send(&message);
    }
    true
}

fn shortcut(panel: &mut Panel, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let only_cmd = ev.mods.cmd && !ev.mods.alt && !ev.mods.shift;
    if let Key::Command(typed) = ev.key
        && only_cmd
    {
        if let Some(digit @ 1..=4) = typed.to_digit(10) {
            if let Some(m) = panel.roster().get(digit as usize - 1) {
                pick(panel, m.id.clone(), tx);
            }
            panel.picking = None;
            return true;
        }
        if typed == 'k' {
            toggle_picker(panel, tx);
            return true;
        }
        if typed == 'w' {
            panel.hide();
            return true;
        }
    }
    false
}

pub(crate) fn on_message_key(panel: &mut Panel, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if on_key(panel, ev, tx) {
        return true;
    }
    if ev.key == Key::Enter && !ev.mods.shift && !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt {
        send(panel, tx);
        return true;
    }
    false
}

fn answer(panel: &mut Panel, tx: &mut Tx) -> bool {
    let mut changed = false;
    for reply in std::mem::take(&mut panel.requests.inbox) {
        if let Some(then) = panel.requests.answered_by(&reply) {
            then(panel, Answer::Reply(reply), tx);
            changed = true;
        }
    }
    changed
}

fn poll(panel: &mut Panel, now: f64, tx: &mut Tx) -> bool {
    let today = crate::calendar::local_day(panel.wall.now_ms());
    let mut changed = std::mem::replace(&mut panel.today, today) != today;
    changed |= answer(panel, tx);
    changed |= keeping::poll(panel, now, tx);
    changed | previews::follow(panel, tx)
}
