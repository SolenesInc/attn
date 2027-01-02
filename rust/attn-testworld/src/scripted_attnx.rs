use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;

use attn_test_programs::write_program;
use serde_json::{Value, json};

use crate::door::{Door, send_line};
use crate::watched::Watched;
use crate::{World, pinned_attnx};

/// Stands in for the server of an attnx, and for nothing else of it, so that a test can have it do what the real one does
/// only when something is wrong with it. It answers each command at once, and its model never says a word.
pub struct ScriptedAttnx {
    pub program: PathBuf,
    state: Arc<Watched<State>>,
    _door: Door,
}

#[derive(Default)]
struct State {
    connection: Option<UnixStream>,
    received: Vec<Value>,
    chats: BTreeMap<i64, Value>,
    ignores_stops: bool,
    refuses_stops: Option<String>,
}

impl World {
    pub fn scripted_attnx(&self) -> ScriptedAttnx {
        let folder = self.path("scripted-attnx");
        std::fs::create_dir_all(&folder).unwrap();
        let (socket, program) = (folder.join("socket"), folder.join("attnx"));
        let script = format!(
            "#!/bin/sh\n[ \"$1 $2\" = 'serve --socket' ] || exec '{}' \"$@\"\nln -s '{}' \"$3\"\nexec sleep 100000\n",
            pinned_attnx(),
            socket.display()
        );
        write_program(&program, script, 0o700);
        let state = Arc::new(Watched::<State>::default());
        let serving = state.clone();
        ScriptedAttnx {
            program,
            state,
            _door: Door::open(&socket, move |conn| serve(&serving, &conn)),
        }
    }
}

impl ScriptedAttnx {
    /// Has it leave every stop without an answer, until the test says otherwise.
    pub fn ignores_stops(&self, ignores: bool) {
        self.state.change(|state| state.ignores_stops = ignores);
    }

    /// Has it answer every stop that it cannot, for that reason.
    pub fn refuses_stops(&self, why: &str) {
        self.state
            .change(|state| state.refuses_stops = Some(why.into()));
    }

    /// Closes the connection, as a server that ends does.
    pub fn hang_up(&self) {
        self.state.change(|state| {
            let connection = state.connection.take().expect("a connection");
            connection.shutdown(Shutdown::Both).unwrap();
        });
    }

    /// How many commands of that kind it got.
    pub fn times_told(&self, kind: &str) -> usize {
        self.state.change(|state| {
            let received = state.received.iter();
            received.filter(|command| command["type"] == kind).count()
        })
    }

    /// Has the conversation store another entry.
    pub fn stores_an_entry(&self, conversation: i64) {
        self.state.change(|state| {
            let work = state.chats.get_mut(&conversation).expect("a conversation");
            work["lastEntry"] = (work["lastEntry"].as_i64().unwrap_or_default() + 1).into();
            let registry = state.registry(false);
            state.say(&registry).expect("a connection");
        });
    }

    pub fn says(&self, message: &Value) {
        self.state
            .change(|state| state.say(message).expect("a connection"));
    }

    /// The first command of that kind, or that operation on a conversation, after so many others of it.
    pub fn await_command(&self, kind: &str, nth: usize) -> Value {
        self.state.wait(
            |state| format!("command {nth} of {kind}; it got {:?}", state.received),
            |state| {
                let mut received = state.received.iter();
                let mut of_kind = received
                    .by_ref()
                    .filter(|command| command["type"] == kind || command["op"] == kind);
                of_kind.nth(nth - 1).cloned()
            },
        )
    }

    /// The conversation of the chat with that session.
    pub fn conversation(&self, session: &str) -> i64 {
        self.state.wait(
            |state| format!("a conversation of {session}; there are {:?}", state.chats),
            |state| {
                let mut chats = state.chats.iter();
                let found = chats.find(|(_, work)| work["session"] == session);
                found.map(|(id, _)| *id)
            },
        )
    }
}

fn serve(state: &Watched<State>, conn: &UnixStream) {
    state.change(|state| state.connection = Some(conn.try_clone().unwrap()));
    for line in BufReader::new(conn).lines() {
        let Ok(line) = line else { return };
        let command: Value = serde_json::from_str(&line).unwrap();
        state.change(|state| {
            for answer in state.answer(&command) {
                let _ = state.say(&answer);
            }
            state.received.push(command);
        });
    }
}

impl State {
    fn say(&self, message: &Value) -> std::io::Result<()> {
        send_line(self.connection.as_ref().unwrap(), message)
    }

    fn answer(&mut self, command: &Value) -> Vec<Value> {
        let kind = command["type"].as_str().unwrap();
        match kind {
            "hello" => vec![json!({"type": "ready", "protocol": 2, "models": []})],
            "subscribeProfile" => vec![self.registry(true)],
            "create" => {
                let conversation = 2 + i64::try_from(self.chats.len()).unwrap();
                let subject = json!({"conversation": conversation});
                let session = &command["actor"]["session"];
                let work = json!({
                    "subject": subject, "root": conversation, "owner": conversation, "session": session, "title": "main",
                    "phase": "idle", "archived": false,
                });
                self.chats.insert(conversation, work);
                let request = &command["request"];
                vec![
                    json!({"type": "created", "request": request, "conversation": conversation}),
                    self.registry(false),
                ]
            }
            "follow" => {
                let subject = json!({"conversation": command["conversation"]});
                let works =
                    self.chats[&command["conversation"].as_i64().unwrap()]["phase"] == "working";
                [
                    json!({"type": "skills", "skills": []}),
                    json!({"type": "status", "working": works}),
                ]
                .map(|frame| json!({"type": "stream", "subject": subject, "frame": frame}))
                .into()
            }
            "work" => self.work(command),
            _ => Vec::new(),
        }
    }

    fn work(&mut self, command: &Value) -> Vec<Value> {
        let (subject, request) = (&command["subject"], &command["request"]);
        let receipt =
            json!({"type": "receipt", "subject": subject, "request": request, "accepted": true});
        let op = command["op"].as_str().unwrap();
        if let Some(why) = self.refuses_stops.as_ref().filter(|_| op == "stop") {
            return vec![json!({
                "type": "receipt", "subject": subject, "request": request, "accepted": false, "reason": why,
            })];
        }
        let phase = match op {
            "submit" => "working",
            "stop" if self.ignores_stops => return Vec::new(),
            "stop" => "idle",
            _ => return vec![receipt],
        };
        let conversation = subject["conversation"].as_i64().unwrap();
        if let Some(work) = self.chats.get_mut(&conversation) {
            work["phase"] = phase.into();
        }
        let status = json!({"type": "status", "working": phase == "working"});
        vec![
            receipt,
            self.registry(false),
            json!({"type": "stream", "subject": subject, "frame": status}),
        ]
    }

    fn registry(&self, full: bool) -> Value {
        let changed: Vec<_> = self.chats.values().collect();
        json!({"type": "registry", "full": full, "changed": changed})
    }
}
