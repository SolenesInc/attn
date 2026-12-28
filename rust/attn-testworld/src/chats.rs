use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::channel;
use std::thread;

use attn_protocol::go_values::STATE_IDLE;
use attn_protocol::{
    ChatModelMessage, ChatResultMessage, ChatSendMessage, ChatTree, ChatTreeMessage, ChatTreePlace, ReloadSessionMessage, ReloadSessionResultMessage, SetSettingMessage, SettingsUpdatedMessage,
};
use rusqlite::Connection;

use crate::watched::HANG_GUARD;
use crate::{App, CLAUDE, World};

pub const CODEX: &str = "codex";
pub const PI: &str = "pi";

/// A run of the stand-in Codex chat that goes on once this opens.
pub struct Gate(PathBuf);

impl Gate {
    pub fn new(world: &World, name: &str) -> Gate {
        let path = world.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        make_fifo(&path);
        Gate(path)
    }

    pub fn words(&self) -> String {
        format!("gate {}", self.0.display())
    }

    pub fn failure_words(&self) -> String {
        format!("fail {}", self.0.display())
    }

    /// An attnx that reads these loses its session, and the next one refuses to open it once the gate opens.
    pub fn loss_words(&self) -> String {
        format!("lose {}", self.0.display())
    }

    /// Returns once the agent has gone on.
    pub fn open(&self) {
        drop(once_read(&self.0));
    }
}

/// A file that another program is rewriting in place: it is empty to whoever reads it now.
#[must_use = "the file stays empty until it is filled"]
pub struct FileBeingRewritten {
    path: PathBuf,
    written: PathBuf,
}

impl FileBeingRewritten {
    fn empty(path: PathBuf) -> FileBeingRewritten {
        let written = path.with_extension("written");
        fs::rename(&path, &written).unwrap();
        make_fifo(&path);
        FileBeingRewritten { path, written }
    }

    /// Returns once somebody has read the file empty, with the file whole again.
    pub fn fill_once_read(self) {
        let reader = once_read(&self.path);
        fs::rename(&self.written, &self.path).unwrap();
        drop(reader);
    }
}

fn make_fifo(path: &Path) {
    let named = CString::new(path.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(named.as_ptr(), 0o600) }, 0);
}

/// Waits until somebody reads the FIFO. That read goes on until the file is dropped.
fn once_read(fifo: &Path) -> File {
    let (path, (told, opened)) = (fifo.to_path_buf(), channel());
    thread::spawn(move || told.send(OpenOptions::new().write(true).open(path)));
    let opened = opened.recv_timeout(HANG_GUARD);
    let opened = opened.unwrap_or_else(|_| panic!("nobody reads {}", fifo.display()));
    opened.unwrap()
}

/// The disk under the chat log, which reads what it holds and refuses each write, across restarts of the daemon.
#[must_use = "the disk fails until it is mended"]
pub struct FailingChatLog(PathBuf);

impl FailingChatLog {
    pub fn mend(self) {
        run(&self.0, "DROP TRIGGER disk_fails");
    }
}

impl World {
    /// A chat on the stand-in Codex that waits for its first words.
    pub fn codex_chat(&self, app: &App) -> String {
        self.chat_on(CODEX, "", app)
    }

    /// A chat on the stand-in Pi that waits for its first words.
    pub fn pi_chat(&self, app: &App) -> String {
        self.chat_on(PI, "", app)
    }

    /// A chat on the stand-in Claude that waits for its first words. An empty model names none.
    pub fn claude_chat(&self, app: &App, model: &str) -> String {
        self.chat_on(CLAUDE, model, app)
    }

    /// Names the model that Claude runs when nobody names one, as the user does in Claude's own settings.
    pub fn set_claude_default(&self, model: &str) {
        let folder = self.data().join("toolhome/.claude");
        fs::create_dir_all(&folder).unwrap();
        let settings = serde_json::json!({"model": model}).to_string();
        fs::write(folder.join("settings.json"), settings).unwrap();
    }

    /// Empties the map in which pi-acp names the file of each session, as pi-acp does before it fills it again.
    pub fn rewrite_pi_sessions(&self) -> FileBeingRewritten {
        FileBeingRewritten::empty(self.home().join(".pi/pi-acp/session-map.json"))
    }

    fn chat_on(&self, harness: &str, model: &str, app: &App) -> String {
        app.set("chat_agents_enabled", "true");
        let chat = self.spawn(app, harness, &self.path("shop"), |m| {
            m.kind = Some("chat".into());
            m.model = Some(model.to_string()).filter(|model| !model.is_empty());
        });
        app.await_session(&chat, |s| s.state == STATE_IDLE);
        chat
    }

    pub fn fail_chat_log(&self, chat: &str) -> FailingChatLog {
        let log = self.chat_log(chat);
        let fails = "BEGIN SELECT abs(-9223372036854775807 - 1); END";
        run(
            &log,
            &format!("CREATE TRIGGER disk_fails BEFORE INSERT ON document_contents {fails}"),
        );
        FailingChatLog(log)
    }

    /// Leaves no readable chat log behind a stopped daemon.
    pub fn ruin_chat_log(&self, chat: &str) {
        let log = self.chat_log(chat);
        assert!(log.exists(), "no chat log {log:?}");
        for suffix in ["-wal", "-shm"] {
            let _ = fs::remove_file(format!("{}{suffix}", log.display()));
        }
        fs::write(log, "no database ".repeat(1000)).unwrap();
    }

    fn chat_log(&self, chat: &str) -> PathBuf {
        self.data().join(format!("chat-sessions/{chat}.db"))
    }

    /// Makes the journal of the world's one chat unreadable, so that the chat cannot follow its agent nor see its end.
    pub fn spoil_journal(&self) {
        let below = |folders: Vec<PathBuf>, name: &str| -> Vec<PathBuf> {
            let named = folders.iter().map(|folder| folder.join(name));
            let listed = named
                .filter_map(|folder| fs::read_dir(folder).ok())
                .flatten();
            listed.map(|entry| entry.unwrap().path()).collect()
        };
        let agents = below(below(vec![self.data()], "harness-hosts"), "agents");
        let [agent] = &agents[..] else {
            panic!("one chat's agent, not {agents:?}");
        };
        let journal = agent.join("journal");
        fs::rename(&journal, agent.join("journal.kept")).unwrap();
        fs::create_dir(&journal).unwrap();
        fs::write(journal.join("entry"), "").unwrap();
    }
}

impl App {
    pub fn set(&self, key: &str, value: &str) {
        let told = self.try_set(key, value);
        assert_eq!(told.success, Some(true), "set {key}: {:?}", told.error);
    }

    /// The daemon's answer to a setting that it may refuse.
    pub fn try_set(&self, key: &str, value: &str) -> SettingsUpdatedMessage {
        let request = format!("set-{key}-{value}");
        let setting = SetSettingMessage {
            request_id: Some(request.clone()),
            key: key.into(),
            value: value.into(),
            ..SetSettingMessage::new()
        };
        let set = |told: &SettingsUpdatedMessage| told.request_id.as_ref() == Some(&request);
        self.request(&setting, "settings_updated", set)
    }

    /// The messages of the chat that others can go on from, on every branch.
    pub fn places_in_chat(&self, chat: &str) -> Vec<ChatTreePlace> {
        let request = request_id("tree");
        self.send(&ChatTreeMessage {
            request_id: request.clone(),
            session_id: chat.into(),
            ..ChatTreeMessage::default()
        });
        self.await_page::<ChatTree>(&request).places
    }

    /// The place in the chat of the person's message with the words.
    pub fn place_in_chat(&self, chat: &str, words: &str) -> i64 {
        let places = self.places_in_chat(chat);
        let said = places.iter().find(|place| place.said == words);
        said.unwrap_or_else(|| panic!("nobody said {words:?} in {places:?}"))
            .entry
    }

    pub fn say_to_chat(&self, chat: &str, words: &str) {
        self.say_from(chat, None, words);
    }

    /// Picks a model, of another harness too, for what the chat says next.
    pub fn pick_for_chat(&self, chat: &str, harness: &str, model: &str) {
        let pick = ChatModelMessage {
            request_id: format!("pick-{harness}-{model}"),
            session_id: chat.into(),
            harness: Some(harness.into()),
            model: model.into(),
            ..ChatModelMessage::new()
        };
        let answers = |result: &ChatResultMessage| result.request_id == pick.request_id;
        let picked = self.request(&pick, "chat_result", answers);
        assert!(picked.success, "pick {model}: {:?}", picked.failure);
    }

    /// Ends the chat's agent, so that what the chat says next starts another.
    pub fn reload_chat(&self, chat: &str) {
        let reload = ReloadSessionMessage {
            id: chat.into(),
            cols: 80,
            rows: 24,
            ..ReloadSessionMessage::new()
        };
        let answers = |result: &ReloadSessionResultMessage| result.id == *chat;
        let reloaded = self.request(&reload, "reload_session_result", answers);
        assert!(reloaded.success, "reload the chat: {:?}", reloaded.error);
    }

    /// Says words that go on from an earlier message of the chat, and from its newest when `place` is none.
    pub fn say_from(&self, chat: &str, place: Option<i64>, words: &str) {
        let sent = self.try_say_from(chat, place, words);
        assert!(sent.success, "say {words:?}: {:?}", sent.failure);
    }

    /// Why the chat does not take the words. Words that it takes fail the test.
    pub fn refused_words(&self, chat: &str, words: &str) -> String {
        let sent = self.try_say_from(chat, None, words);
        assert!(!sent.success, "the chat took {words:?}");
        let failure = sent.failure.unwrap();
        failure.details.unwrap_or(failure.text)
    }

    /// The daemon's answer to words that it may refuse.
    pub fn try_say_from(&self, chat: &str, place: Option<i64>, words: &str) -> ChatResultMessage {
        let request = request_id("words");
        let send = ChatSendMessage {
            request_id: request.clone(),
            session_id: chat.into(),
            text: words.into(),
            place,
            ..ChatSendMessage::new()
        };
        let answers = |result: &ChatResultMessage| result.request_id == request;
        self.request(&send, "chat_result", answers)
    }

    pub fn pick_model(&self, chat: &str, model: &str) {
        let pick = ChatModelMessage {
            request_id: format!("pick-{model}"),
            session_id: chat.into(),
            model: model.into(),
            effort: Some(String::new()),
            ..ChatModelMessage::default()
        };
        let picked = self.request(&pick, "chat_result", |result: &ChatResultMessage| {
            result.request_id == pick.request_id
        });
        assert!(picked.success, "pick {model}: {:?}", picked.failure);
    }
}

fn request_id(kind: &str) -> String {
    static ASKED: AtomicU32 = AtomicU32::new(0);
    format!("{kind}-{}", ASKED.fetch_add(1, Ordering::Relaxed))
}

fn run(database: &Path, change: &str) {
    Connection::open(database)
        .unwrap()
        .execute_batch(change)
        .unwrap();
}
