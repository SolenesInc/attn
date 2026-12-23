mod attach;
pub mod automation;
pub(crate) mod draft;
mod history;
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
    AttachmentResultMessage, QuickCaptureGetMessage, QuickCaptureMailbox, QuickCaptureRecord,
    QuickCaptureResultMessage, QuickCaptureSendMessage,
};
use rune::{AppSpec, Key, KeyEvent, TextEdit, Tx};
use serde::Serialize;

use crate::State;
use crate::requests::{Answer, Requests};

pub(crate) use attach::Attachment;
use draft::{Folder, Stored, StoredFile};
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
    Saving,
    Checking,
}

#[derive(Default)]
pub(crate) struct Draft {
    pub profile: String,
    pub id: String,
    pub text: TextEdit,
    pub mailbox: String,
    pub files: Vec<Attachment>,
    pub uncertain: bool,
    pub restored: bool,
}

impl Draft {
    fn fresh(profile: &str) -> Draft {
        Draft {
            profile: profile.to_owned(),
            id: uuid::Uuid::new_v4().to_string(),
            mailbox: CHIEF.to_owned(),
            restored: true,
            ..Draft::default()
        }
    }

    fn stored(&self) -> Stored {
        Stored {
            id: self.id.clone(),
            text: self.text.text.clone(),
            mailbox: self.mailbox.clone(),
            files: self
                .files
                .iter()
                .filter(|f| f.ready())
                .map(|f| StoredFile {
                    id: f.id.clone(),
                    name: f.name.clone(),
                })
                .collect(),
            uncertain: self.uncertain,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mailbox {
    pub id: String,
    pub name: String,
    pub in_session: bool,
}

#[derive(Clone, Copy, Debug)]
struct Due {
    first: f64,
    at: f64,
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
    save: Option<Due>,
    copies: Vec<attach::Copy>,
    after_staging: Option<fn(&mut Panel, &mut Tx)>,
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
    .union(Slices::CAPTURE_READS);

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
    pub fn copying(&self) -> bool {
        self.copies.iter().any(attach::Copy::running)
    }

    fn replace_draft(&mut self, mut next: Draft) -> Draft {
        let mut field = std::mem::take(&mut self.draft.text);
        let replaced = TextEdit::new(field.text.clone());
        field.replace_text(std::mem::take(&mut next.text.text));
        next.text = field;
        let mut previous = std::mem::replace(&mut self.draft, next);
        previous.text = replaced;
        previous
    }

    pub(crate) fn connected(&self) -> bool {
        self.facts.connection == Connection::Connected && !self.facts.profiles.selected.is_empty()
    }

    pub(crate) fn roster(&self) -> Vec<Mailbox> {
        let profile = &self.facts.profiles.selected;
        let mut members: Vec<_> = self
            .facts
            .crew
            .iter()
            .filter(|m| &m.profile_id == profile)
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

    pub(crate) fn editable(&self) -> bool {
        self.draft.restored && !self.draft.uncertain && self.busy == Busy::Idle
    }

    pub(crate) fn can_send(&self) -> bool {
        self.draft.restored
            && self.busy == Busy::Idle
            && self.draft.files.iter().all(Attachment::ready)
            && (!self.draft.text.text.trim().is_empty() || !self.draft.files.is_empty())
    }

    fn ask(
        &mut self,
        command: impl FnOnce(String) -> Message,
        then: impl FnOnce(&mut Panel, Answer, &mut Tx) + 'static,
        tx: &mut Tx,
    ) {
        let id = format!("native-{}", uuid::Uuid::new_v4());
        let mut message = command(id.clone());
        message.set_profile(&self.draft.profile);
        let sent = match &message {
            Message::Send(m) => self.daemon.send(m),
            Message::Get(m) => self.daemon.send(m),
            Message::List(m) => self.daemon.send(m),
            Message::Put(m) => self.daemon.send(m),
            Message::Discard(m) => self.daemon.send(m),
            Message::Open(m) => self.daemon.send(m),
        };
        match sent {
            Ok(()) => self
                .requests
                .wait(id, &message, attn_client::Reach::Home, Box::new(then)),
            Err(_) => then(self, Answer::NotSent, tx),
        }
    }

    fn folder(&self) -> Result<Folder, String> {
        Folder::of(&self.data_dir, &self.draft.profile)
    }

    pub(crate) fn edited(&mut self, tx: &mut Tx) {
        self.saved_for = None;
        let now = tx.clock();
        let first = self.save.map_or(now, |due| due.first);
        let at = now + (5.0 - (now - first)).clamp(0.0, 1.0);
        self.save = Some(Due { first, at });
        tx.wake_at(at);
    }

    fn write(&mut self) -> Result<(), String> {
        self.save = None;
        self.folder()?.write(&self.draft.stored())
    }

    pub(crate) fn flush(&mut self) {
        if self.save.is_some()
            && let Err(why) = self.write()
        {
            self.error = Some(format!("Draft could not be saved: {why}"));
        }
    }

    pub(crate) fn take_keys(&self) {
        if let Some(window) = &self.window {
            window.take_keys();
        }
    }

    pub(crate) fn hide(&mut self) {
        self.flush();
        if let Some(window) = &self.window {
            self.hand_back = Some(window.hide(self.key_window));
        }
        hidden(self);
    }
}

#[derive(Serialize)]
#[serde(untagged)]
enum Message {
    Send(QuickCaptureSendMessage),
    Get(QuickCaptureGetMessage),
    List(attn_protocol::QuickCaptureListMessage),
    Put(attn_protocol::AttachmentPutMessage),
    Discard(attn_protocol::AttachmentDiscardMessage),
    Open(attn_protocol::FileOpenMessage),
}

impl Message {
    fn set_profile(&mut self, profile: &str) {
        let field = match self {
            Message::Send(m) => &mut m.profile_id,
            Message::Get(m) => &mut m.profile_id,
            Message::List(m) => &mut m.profile_id,
            Message::Put(m) => &mut m.profile_id,
            Message::Discard(m) => &mut m.profile_id,
            Message::Open(_) => return,
        };
        *field = Some(profile.to_owned());
    }
}

pub(crate) fn result(answer: Answer) -> Result<attn_protocol::QuickCaptureResult, Failure> {
    let reply = replied(answer)?;
    match reply.parse::<QuickCaptureResultMessage>() {
        Some(m) => outcome(m.success, m.error_code, m.error, m.result),
        None => Err(unreadable(&reply)),
    }
}

pub(crate) fn attachment_result(
    answer: Answer,
) -> Result<attn_protocol::AttachmentResult, Failure> {
    let reply = replied(answer)?;
    match reply.parse::<AttachmentResultMessage>() {
        Some(m) => outcome(m.success, m.error_code, m.error, m.result),
        None => Err(unreadable(&reply)),
    }
}

fn replied(answer: Answer) -> Result<Reply, Failure> {
    match answer {
        Answer::Reply(reply) => Ok(reply),
        Answer::NotSent | Answer::Dropped => Err(Failure::Lost),
    }
}

fn outcome<R: Default>(
    success: bool,
    code: Option<String>,
    error: Option<String>,
    result: Option<R>,
) -> Result<R, Failure> {
    if success {
        return Ok(result.unwrap_or_default());
    }
    Err(Failure::Refused {
        code: code.unwrap_or_default(),
        error: error
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| "Quick capture request failed".into()),
    })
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
            Failure::Lost => "Quick Capture is not connected. Your draft is retained.".into(),
            Failure::Refused { error, .. } => error.clone(),
        }
    }
}

fn follow(panel: &mut Panel, tx: &mut Tx) {
    let profile = panel.facts.profiles.selected.clone();
    if !profile.is_empty() && profile != panel.draft.profile {
        panel.flush();
        restore(panel, &profile, tx);
    }
    if !panel.connected() {
        attach::disconnected(panel);
        for then in panel.requests.unanswerable(attn_client::Reach::Home) {
            then(panel, Answer::Dropped, tx);
        }
    }
    check(panel, tx);
    attach::stage(panel, tx);
    history::follow(panel, tx);
}

fn restore(panel: &mut Panel, profile: &str, tx: &mut Tx) {
    drop(panel.requests.unanswerable(attn_client::Reach::Home));
    panel.previews.forget();
    panel.busy = Busy::Idle;
    panel.after_staging = None;
    panel.replace_draft(Draft::fresh(profile));
    panel.draft.restored = false;
    panel.face = Face::Compose;
    panel.picking = None;
    panel.saved_for = None;
    panel.error = None;
    panel.history = History::default();
    let copying = attach::copying_into(panel, profile);
    match panel
        .folder()
        .and_then(|f| f.read(&copying).map(|d| (f, d)))
    {
        Ok((folder, Some(stored))) => {
            panel.draft.id = stored.id;
            panel.draft.text.replace_text(stored.text);
            panel.draft.mailbox = stored.mailbox;
            panel.draft.uncertain = stored.uncertain;
            panel.draft.restored = true;
            panel.draft.files = attach::restored(panel, &folder, stored.files);
        }
        Ok((_, None)) => panel.draft.restored = true,
        Err(why) => panel.error = Some(format!("Cannot restore draft: {why}")),
    }
    let _ = tx;
}

fn opened(panel: &mut Panel, tx: &mut Tx) {
    panel.shown = true;
    panel.face = Face::Compose;
    panel.picking = None;
    tx.focus(view::MESSAGE, false);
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
        panel.error = Some("Quick Capture is not connected. Your draft is retained.".into());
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
        submit(panel, tx);
    }
}

fn submit(panel: &mut Panel, tx: &mut Tx) {
    panel.draft.uncertain = false;
    if let Err(why) = panel.write() {
        return fail_with(panel, format!("Draft could not be saved: {why}"));
    }
    if !attach::staged(panel) {
        return attach::stage_then(panel, tx, submit);
    }
    panel.draft.uncertain = true;
    if let Err(why) = panel.write() {
        panel.draft.uncertain = false;
        return fail_with(panel, format!("Draft could not be saved: {why}"));
    }
    let draft = &panel.draft;
    let message = QuickCaptureSendMessage {
        capture_id: draft.id.clone(),
        mailbox: QuickCaptureMailbox {
            kind: "crew_member".into(),
            member_id: Some(panel.mailbox()),
            session_id: None,
        },
        content: draft.text.text.clone(),
        attachment_ids: draft.files.iter().map(|f| f.id.clone()).collect(),
        ..QuickCaptureSendMessage::new()
    };
    panel.ask(
        |request_id| {
            Message::Send(QuickCaptureSendMessage {
                request_id: Some(request_id),
                ..message
            })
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

fn get(capture: String, request_id: String) -> Message {
    Message::Get(QuickCaptureGetMessage {
        request_id: Some(request_id),
        capture_id: capture,
        ..QuickCaptureGetMessage::new()
    })
}

fn found(answer: Answer) -> Result<Option<QuickCaptureRecord>, Failure> {
    match result(answer) {
        Ok(result) => Ok(result.record),
        Err(Failure::Refused { code, .. }) if code == "quick_capture_not_found" => Ok(None),
        Err(failure) => Err(failure),
    }
}

fn check(panel: &mut Panel, tx: &mut Tx) {
    if !(panel.draft.restored
        && panel.draft.uncertain
        && panel.busy == Busy::Idle
        && panel.connected())
    {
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
                    if let Err(why) = panel.write() {
                        panel.error = Some(format!("Draft could not be saved: {why}"));
                    } else {
                        panel.error =
                            Some("Not yet saved. You can edit or send this draft again.".into());
                    }
                }
                Err(failure) => panel.error = Some(failure.say()),
            }
        },
        tx,
    );
}

fn accept(panel: &mut Panel, record: QuickCaptureRecord, hide: bool, tx: &mut Tx) {
    let profile = panel.draft.profile.clone();
    panel.replace_draft(Draft::fresh(&profile));
    panel.busy = Busy::Idle;
    panel.error = None;
    if let Err(why) = panel.write() {
        panel.error = Some(format!("Draft could not be saved: {why}"));
    }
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
    let profile = panel.draft.profile.clone();
    let discarded = panel.replace_draft(Draft::fresh(&profile));
    match panel.write() {
        Ok(()) => {
            panel.error = None;
            attach::forget(panel, &discarded, tx);
            tx.focus(view::BACK, false);
        }
        Err(why) => {
            panel.replace_draft(discarded);
            panel.error = Some(format!("Cannot clear draft: {why}"));
        }
    }
}

pub(crate) fn pick(panel: &mut Panel, mailbox: String, tx: &mut Tx) {
    if !panel.editable() {
        return;
    }
    panel.draft.mailbox = mailbox;
    panel.picking = None;
    panel.edited(tx);
    tx.focus(view::MESSAGE, false);
}

pub(crate) fn toggle_picker(panel: &mut Panel, tx: &mut Tx) {
    if !panel.editable() {
        return;
    }
    tx.focus(view::MESSAGE, false);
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
    let keymap = Keymap::from_setting(setting, rune::KeyPlatform::current());
    if let Some(second) = follow_leader(&mut panel.leader, &keymap, ev, tx) {
        if let Some(action) = second {
            size_text(panel, &action);
        }
        return true;
    }
    let focus = Focus {
        field: tx.in_text_field(),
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
    if panel.save.is_some_and(|due| now >= due.at) {
        panel.flush();
        changed = true;
    }
    if let Some(due) = panel.save {
        tx.wake_at(due.at);
    }
    changed | previews::follow(panel, tx)
}
