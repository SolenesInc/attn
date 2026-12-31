use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::channel;
use std::thread;

use attn_protocol::{
    AttachmentOwner, AttachmentPutMessage, AttachmentResultMessage, ChatContinueMessage,
    ChatDismissFailureMessage, ChatFailure, ChatModelMessage, ChatResultMessage, ChatRowsMessage,
    ChatSendMessage, ChatStopMessage, ChatTree, ChatTreeMessage, ChatTreePlace, SessionKind,
    SessionState, SetSettingMessage, SettingsUpdatedMessage,
};
use attn_test_programs::write_program;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::daemon::kill_chat_hosts;
use crate::watched::HANG_GUARD;
use crate::{App, CLAUDE, World};

pub const AGY: &str = "agy";
pub const CODEX: &str = "codex";
pub const OPENCODE: &str = "opencode";
pub const PI: &str = "pi";
const ATTNX: &str = "attnx";
const GO_MODEL: &str = "opencode-go/deepseek-v4.1-flash";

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

    /// Holds each new session of the chats' stand-in agents until it opens, or goes with [`Gate::remove`].
    pub fn for_new_sessions(world: &World) -> Gate {
        let gate = Gate::new(world, "new-sessions");
        let program = world.data().join("bin/acp-session-new-gate");
        std::os::unix::fs::symlink(&gate.0, program).unwrap();
        gate
    }

    pub fn remove(self) {
        fs::remove_file(self.0).unwrap();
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

/// A chat's session file replaced on disk by an unreadable entry until restored.
#[must_use = "the chat log stays unreadable until restored"]
pub struct UnreadableChatLog {
    path: PathBuf,
    kept: Vec<(PathBuf, PathBuf)>,
}

impl UnreadableChatLog {
    pub fn restore(self) {
        fs::remove_dir(&self.path).unwrap();
        for (original, kept) in self.kept {
            fs::rename(&kept, &original).unwrap();
        }
    }
}

/// Stand-ins for the hosts of the agents of chats, which refuse all that the daemon asks.
#[must_use = "the hosts refuse until they are let go"]
pub struct RefusingHosts(Vec<PathBuf>);

impl RefusingHosts {
    pub fn let_go(self) {
        for socket in self.0 {
            fs::rename(socket.with_extension("away"), socket).unwrap();
        }
    }
}

fn refuse(connection: UnixStream) {
    let mut answers = connection.try_clone().unwrap();
    for asked in BufReader::new(connection).lines().map_while(Result::ok) {
        let asked: Value = serde_json::from_str(&asked).unwrap();
        let why = json!({"code": "io_error", "message": "the agent cannot be stopped"});
        let refused = json!({"type": "res", "id": asked["id"], "ok": false, "error": why});
        if writeln!(answers, "{refused}").is_err() {
            return;
        }
    }
}

impl World {
    /// Has each host of a chat's agent refuse whatever is asked of it anew. What follows its agent already goes on.
    pub fn refuse_for_chat_hosts(&self) -> RefusingHosts {
        let hosts = fs::read_dir(self.data().join("harness-hosts")).unwrap();
        let folders = hosts.map(|host| host.unwrap().path().join("sock"));
        let folders = folders.filter(|folder| folder.exists());
        let sockets = folders.flat_map(|folder| fs::read_dir(folder).unwrap());
        let sockets: Vec<_> = sockets.map(|socket| socket.unwrap().path()).collect();
        assert!(!sockets.is_empty(), "no chat has a host");
        for socket in &sockets {
            fs::rename(socket, socket.with_extension("away")).unwrap();
            let host = UnixListener::bind(socket).unwrap();
            thread::spawn(move || host.incoming().flatten().for_each(refuse));
        }
        RefusingHosts(sockets)
    }

    /// Ends the hosts of the agents of chats, and with them the agents.
    pub fn kill_chat_hosts(&self) {
        kill_chat_hosts(&self.data());
    }

    /// Has every agent that a chat starts from now on fail, for want of its program, and answers where that would be.
    /// The setting is the harness's own, such as `codex_chat_executable`.
    pub fn lose_chat_program(&self, app: &App, setting: &str) -> PathBuf {
        let gone = self.data().join("gone-program");
        write_program(&gone, "#!/bin/sh\n", 0o755);
        app.set(setting, gone.to_str().unwrap());
        fs::remove_file(&gone).unwrap();
        gone
    }

    /// A chat on the stand-in Codex that waits for its first words.
    pub fn codex_chat(&self, app: &App) -> String {
        self.chat_on(CODEX, "", app)
    }

    /// A chat on the stand-in Agy that waits for its first words.
    pub fn agy_chat(&self, app: &App) -> String {
        self.chat_on(AGY, "", app)
    }

    /// A chat on the stand-in OpenCode that waits for its first words.
    pub fn opencode_chat(&self, app: &App) -> String {
        self.chat_on(OPENCODE, "", app)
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

    pub fn chat_on(&self, harness: &str, model: &str, app: &App) -> String {
        app.set("chat_agents_enabled", "true");
        let chat = self.spawn(app, harness, &self.path("shop"), |m| {
            m.kind = Some(SessionKind::Chat);
            m.model = Some(model.to_string()).filter(|model| !model.is_empty());
        });
        app.await_session(&chat, |s| s.state == SessionState::Idle);
        chat
    }

    /// A chat on the stand-in Attnx, on a model of OpenCode Go, that waits for its first words.
    pub fn attnx_chat(&self, app: &App) -> String {
        app.set("chat_agents_enabled", "true");
        app.set("attnx_chat_enabled", "true");
        app.set("attnx.opencode_key", "sk-opencode");
        let chat = self.spawn(app, ATTNX, &self.path("shop"), |m| {
            m.kind = Some(SessionKind::Chat);
            m.model = Some(GO_MODEL.into());
        });
        app.await_session(&chat, |s| s.state == SessionState::Idle);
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

    /// Replaces a closed session file with a directory so opening it fails until restored.
    pub fn hide_chat_log(&self, chat: &str) -> UnreadableChatLog {
        let path = self.chat_log(chat);
        assert!(path.exists(), "no chat log {path:?}");
        let mut kept = Vec::new();
        for suffix in ["", "-wal", "-shm"] {
            let original = PathBuf::from(format!("{}{suffix}", path.display()));
            if original.exists() {
                let saved = PathBuf::from(format!("{}{suffix}.kept", path.display()));
                fs::rename(&original, &saved).unwrap();
                kept.push((original, saved));
            }
        }
        fs::create_dir(&path).unwrap();
        UnreadableChatLog { path, kept }
    }

    /// How many sessions of the stand-in Codex and OpenCode have the words in them.
    pub fn agent_sessions_with(&self, words: &str) -> usize {
        let files = fs::read_dir(self.data().join("bin")).unwrap();
        let files = files.map(|file| file.unwrap());
        let sessions = files.filter(|file| {
            let name = file.file_name();
            name.to_str().unwrap().starts_with("acp-session-")
        });
        let said = sessions.map(|file| fs::read_to_string(file.path()).unwrap());
        said.filter(|said| said.contains(words)).count()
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
            session_id: attn_protocol::SessionID::new(chat),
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
            session_id: attn_protocol::SessionID::new(chat),
            harness: Some(harness.into()),
            model: model.into(),
            ..ChatModelMessage::new()
        };
        let answers = |result: &ChatResultMessage| result.request_id == pick.request_id;
        let picked = self.request(&pick, "chat_result", answers);
        assert!(picked.success, "pick {model}: {:?}", picked.failure);
    }

    /// Presses Retry, or Continue, in the chat.
    pub fn continue_chat(&self, chat: &str) {
        self.ask_chat("continue", |request_id| ChatContinueMessage {
            request_id,
            session_id: attn_protocol::SessionID::new(chat),
            ..ChatContinueMessage::new()
        });
    }

    /// Why the chat does not go on when the person presses Retry, or Continue.
    pub fn refused_continue(&self, chat: &str) -> String {
        let told = self.try_chat(|request_id| ChatContinueMessage {
            request_id,
            session_id: attn_protocol::SessionID::new(chat),
            ..ChatContinueMessage::new()
        });
        assert!(!told.success, "the chat went on");
        let failure = told.failure.unwrap();
        failure.details.unwrap_or(failure.text)
    }

    /// Pastes a picture into the message box of the chat, in a trusted app, and answers its id.
    pub fn paste_into_chat(&self, chat: &str, base64: &str) -> String {
        let (id, result) = self.try_paste_into_chat(chat, base64);
        assert!(result.success, "paste a picture: {:?}", result.error);
        id
    }

    pub fn try_paste_into_chat(
        &self,
        chat: &str,
        base64: &str,
    ) -> (String, AttachmentResultMessage) {
        let id = Uuid::new_v4().to_string();
        let put = AttachmentPutMessage {
            request_id: Some(request_id("paste")),
            attachment_id: id.clone(),
            data_base64: base64.into(),
            r#final: true,
            name: "Screenshot.png".into(),
            owner: AttachmentOwner {
                id: chat.into(),
                kind: attn_protocol::AttachmentOwnerKind::Chat,
            },
            ..AttachmentPutMessage::new()
        };
        let answers = |put_result: &AttachmentResultMessage| {
            put.request_id.as_ref() == Some(&put_result.request_id)
        };
        let pasted = self.request(&put, "attachment_result", answers);
        (id, pasted)
    }

    pub fn open_attachment(&self, id: &str) -> attn_protocol::FileOpenResultMessage {
        let request = request_id("file-open");
        let open = attn_protocol::FileOpenMessage {
            request_id: request.clone(),
            address: attn_protocol::FileAddress {
                attachment: Some(attn_protocol::AttachmentAddress { id: id.into() }),
                ..attn_protocol::FileAddress::default()
            },
            ..attn_protocol::FileOpenMessage::new()
        };
        self.request(
            &open,
            "file_open_result",
            |r: &attn_protocol::FileOpenResultMessage| r.request_id == request,
        )
    }

    pub fn read_attachment(&self, id: &str) -> Vec<u8> {
        use std::io::{Read, Write};
        let opened = self.open_attachment(id);
        assert!(opened.success, "open attachment {id}: {:?}", opened.error);
        let file = opened.file.expect("opened attachment missing file");
        let mut stream = std::net::TcpStream::connect(&self.server).unwrap();
        let req = format!(
            "GET /file/{} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            file.ticket, self.server
        );
        stream.write_all(req.as_bytes()).unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();
        let sep = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("http response without header terminator");
        let head = std::str::from_utf8(&raw[..sep]).unwrap();
        assert!(
            head.starts_with("HTTP/1.1 200 "),
            "reading attachment {id} answered: {head}"
        );
        let body = raw[sep + 4..].to_vec();
        assert_eq!(
            body.len() as i64,
            file.bytes,
            "attachment {id} length mismatch"
        );
        body
    }

    pub fn stop_chat_with(&self, chat: &str, request_id: &str) {
        let stop = ChatStopMessage {
            request_id: request_id.into(),
            session_id: attn_protocol::SessionID::new(chat),
            ..ChatStopMessage::new()
        };
        let told: ChatResultMessage =
            self.request(&stop, "chat_result", |r: &ChatResultMessage| {
                r.request_id == request_id
            });
        assert!(told.success, "stop {request_id}: {:?}", told.failure);
    }

    /// Closes the failure that the chat stands on.
    pub fn dismiss_failure(&self, chat: &str) {
        self.ask_chat("dismiss", |request_id| ChatDismissFailureMessage {
            request_id,
            session_id: attn_protocol::SessionID::new(chat),
            ..ChatDismissFailureMessage::new()
        });
    }

    /// Stops the run of the chat.
    pub fn stop_chat(&self, chat: &str) {
        self.ask_chat("stop", |request_id| ChatStopMessage {
            request_id,
            session_id: attn_protocol::SessionID::new(chat),
            ..ChatStopMessage::new()
        });
    }

    /// Says words that go on from an earlier message of the chat, from its start when `place` is 0, and from its newest
    /// when `place` is none.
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
        self.try_say_with(chat, words, |m| m.place = place)
    }

    /// The daemon's answer to a customized chat_send message.
    pub fn try_say_with(
        &self,
        chat: &str,
        words: &str,
        with: impl FnOnce(&mut ChatSendMessage),
    ) -> ChatResultMessage {
        self.try_chat(|request_id| {
            let mut m = ChatSendMessage {
                request_id,
                session_id: attn_protocol::SessionID::new(chat),
                text: words.into(),
                ..ChatSendMessage::new()
            };
            with(&mut m);
            m
        })
    }

    fn ask_chat<T: Serialize>(&self, what: &str, message: impl FnOnce(String) -> T) {
        let told = self.try_chat(message);
        assert!(told.success, "{what}: {:?}", told.failure);
    }

    fn try_chat<T: Serialize>(&self, message: impl FnOnce(String) -> T) -> ChatResultMessage {
        let request = request_id("chat");
        let answers = |result: &ChatResultMessage| result.request_id == request;
        self.request(&message(request.clone()), "chat_result", answers)
    }

    pub fn pick_model(&self, chat: &str, model: &str) {
        let pick = ChatModelMessage {
            request_id: format!("pick-{model}"),
            session_id: attn_protocol::SessionID::new(chat),
            model: model.into(),
            effort: Some(String::new()),
            ..ChatModelMessage::default()
        };
        let picked = self.request(&pick, "chat_result", |result: &ChatResultMessage| {
            result.request_id == pick.request_id
        });
        assert!(picked.success, "pick {model}: {:?}", picked.failure);
    }

    /// Sends words without waiting for the daemon's answer.
    pub fn send_to_chat(&self, chat: &str, words: &str) {
        self.send(&words_for(chat, words));
    }

    /// Sends words that go on after the message that said `place`. It does not wait for the daemon's answer.
    pub fn go_back_in_chat(&self, chat: &str, place: &str, words: &str) {
        self.send(&ChatSendMessage {
            place: Some(self.place_in_chat(chat, place)),
            ..words_for(chat, words)
        });
    }

    /// Picks a harness without waiting for the daemon's answer.
    pub fn send_harness_pick(&self, chat: &str, harness: &str) {
        self.send(&pick_of(chat, harness));
    }

    pub fn pick_harness(&self, chat: &str, harness: &str) {
        let pick = pick_of(chat, harness);
        let answers = |result: &ChatResultMessage| result.request_id == pick.request_id;
        let picked = self.request(&pick, "chat_result", answers);
        assert!(picked.success, "pick {harness}: {:?}", picked.failure);
    }

    /// What the chat shows, as the kind of each row and its text, or why a run failed. The notices that have words to give back
    /// end with them.
    pub fn chat_shows(&self, chat: &str) -> Vec<String> {
        let request = request_id("rows");
        let asked = ChatRowsMessage {
            request_id: Some(request.clone()),
            session_id: attn_protocol::SessionID::new(chat),
            ..ChatRowsMessage::new()
        };
        let page: Rows = self.page(&asked, &request);
        shown(page.rows)
    }

    /// What the chat shows once it has a row that begins like that.
    pub fn await_chat_row(&self, chat: &str, start: &str) -> Vec<String> {
        let has_it = |rows: &[String]| rows.iter().any(|row| row.starts_with(start));
        self.watch_chat(chat).await_shown(has_it)
    }
}

pub(crate) fn shown(rows: Vec<Row>) -> Vec<String> {
    let rows = rows.iter().filter(|row| row.kind != "turn");
    rows.map(Row::shown).collect()
}

fn pick_of(chat: &str, harness: &str) -> ChatModelMessage {
    ChatModelMessage {
        request_id: request_id("pick"),
        session_id: attn_protocol::SessionID::new(chat),
        harness: Some(harness.into()),
        ..ChatModelMessage::new()
    }
}

#[derive(Deserialize)]
struct Rows {
    rows: Vec<Row>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Row {
    #[serde(rename = "_tag")]
    kind: String,
    text: String,
    withdrawn: Vec<Withdrawn>,
    failure: Option<ChatFailure>,
}

#[derive(Deserialize)]
struct Withdrawn {
    text: String,
}

impl Row {
    fn shown(&self) -> String {
        let given_back = self.withdrawn.iter().map(|words| &words.text);
        let given_back: String = given_back.map(|words| format!(" [{words}]")).collect();
        let failure = self.failure.as_ref();
        let failure = failure.map(|failure| {
            let details = failure.details.as_deref().unwrap_or_default();
            format!("{} {details}", failure.kind)
        });
        let failure = failure.unwrap_or_default();
        format!("{}: {}{failure}{given_back}", self.kind, self.text)
    }
}

fn words_for(chat: &str, words: &str) -> ChatSendMessage {
    ChatSendMessage {
        request_id: request_id("words"),
        session_id: attn_protocol::SessionID::new(chat),
        text: words.into(),
        ..ChatSendMessage::new()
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
