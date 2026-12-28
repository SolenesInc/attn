use std::ffi::CString;
use std::fs::{self, OpenOptions};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::channel;
use std::thread;

use attn_protocol::go_values::STATE_IDLE;
use attn_protocol::{
    ChatResultMessage, ChatSendMessage, SetSettingMessage, SettingsUpdatedMessage,
};
use rusqlite::Connection;

use crate::watched::HANG_GUARD;
use crate::{App, World};

pub const CODEX: &str = "codex";

/// A run of the stand-in Codex chat that goes on once this opens.
pub struct Gate(PathBuf);

impl Gate {
    pub fn new(world: &World, name: &str) -> Gate {
        let path = world.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let named = CString::new(path.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(named.as_ptr(), 0o600) }, 0);
        Gate(path)
    }

    pub fn words(&self) -> String {
        format!("gate {}", self.0.display())
    }

    pub fn failure_words(&self) -> String {
        format!("fail {}", self.0.display())
    }

    /// Returns once the agent has gone on.
    pub fn open(&self) {
        let (path, (told, opened)) = (self.0.clone(), channel());
        thread::spawn(move || told.send(OpenOptions::new().write(true).open(path).map(drop)));
        let opened = opened.recv_timeout(HANG_GUARD);
        opened.expect("no agent waits at the gate").unwrap();
    }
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
        app.set("chat_agents_enabled", "true");
        let chat = self.spawn(app, CODEX, &self.path("shop"), |m| {
            m.kind = Some("chat".into());
        });
        app.await_session(&chat, |s| s.state == STATE_IDLE);
        chat
    }

    pub fn fail_chat_log(&self, chat: &str) -> FailingChatLog {
        let write = match self.keeps_chats_in_sessions() {
            true => "INSERT ON document_contents",
            false => "UPDATE ON chat",
        };
        let log = self.chat_log(chat);
        let fails = "BEGIN SELECT abs(-9223372036854775807 - 1); END";
        run(
            &log,
            &format!("CREATE TRIGGER disk_fails BEFORE {write} {fails}"),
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
        self.data().join(match self.keeps_chats_in_sessions() {
            true => format!("chat-sessions/{chat}.db"),
            false => "chatlog.db".into(),
        })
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
        let request = format!("set-{key}");
        let setting = SetSettingMessage {
            request_id: Some(request.clone()),
            key: key.into(),
            value: value.into(),
            ..SetSettingMessage::new()
        };
        let set = |told: &SettingsUpdatedMessage| told.request_id.as_ref() == Some(&request);
        let told = self.request(&setting, "settings_updated", set);
        assert_eq!(told.success, Some(true), "set {key}: {:?}", told.error);
    }

    pub fn say_to_chat(&self, chat: &str, words: &str) {
        static SAID: AtomicU32 = AtomicU32::new(0);
        let request = format!("words-{}", SAID.fetch_add(1, Ordering::Relaxed));
        let send = ChatSendMessage {
            request_id: request.clone(),
            session_id: chat.into(),
            text: words.into(),
            ..ChatSendMessage::new()
        };
        let answers = |result: &ChatResultMessage| result.request_id == request;
        let sent = self.request(&send, "chat_result", answers);
        assert!(sent.success, "say {words:?}: {:?}", sent.failure);
    }
}

fn run(database: &Path, change: &str) {
    Connection::open(database)
        .unwrap()
        .execute_batch(change)
        .unwrap();
}
