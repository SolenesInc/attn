#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;

use attn_protocol::{ChatStopMessage, DraftUpdatedMessage, Session, SessionID, SessionState};
use attn_testworld::{App, HeldAnswer, Pause, Reply, World, called, said};
use serde_json::{Value, json};

use crate::attnx_agents::{await_agent, spawns};
use crate::attnx_server::{says, told, with_server};
use crate::bot_worker_rules::{closes, reopens};
use crate::connections::idle_attnx_chat;
use crate::returned_words::draft_reads;

/// What is killed without a word at the moment that a test is about.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Killed {
    Server,
    Attn,
    Both,
}

macro_rules! for_each_killed {
    ($($crash:ident)*) => {$(
        mod $crash {
            use super::Killed;

            #[test]
            fn of_the_server() {
                super::$crash(Killed::Server);
            }

            #[test]
            fn of_attn() {
                super::$crash(Killed::Attn);
            }

            #[test]
            fn of_both() {
                super::$crash(Killed::Both);
            }
        }
    )*};
}

for_each_killed! {
    a_crash_as_an_agent_starts_leaves_one_agent_that_reports_once
    a_crash_as_an_answer_is_stored_shows_and_counts_it_once
    a_crash_as_a_program_starts_never_runs_its_command_twice
    a_crash_as_a_chat_closes_leaves_it_closed_until_it_is_resumed
    a_crash_as_unread_words_return_gives_them_back_once
}

/// A profile with two chats, one of which is at work on something else when the other meets the crash.
struct Crash {
    w: World,
    app: App,
    killed: Killed,
    chat: Session,
    beside: Session,
    rest: HeldAnswer,
}

impl Crash {
    fn prepare(killed: Killed) -> Crash {
        let mut w = World::with_attnx_server();
        let app = with_server(&mut w);
        let (begun, rest) = Reply::held(said("Three"));
        let replies = vec![begun, Reply::Whole(said("Three tables."))];
        w.model().answers("name the tables", replies);
        let (chat, beside) = (idle_attnx_chat(&w, &app), idle_attnx_chat(&w, &app));
        says(&app, &beside, "name the tables");
        w.model().await_asked("name the tables", 1);
        Crash {
            w,
            app,
            killed,
            chat,
            beside,
            rest,
        }
    }

    /// Lets what waits at the pause point go on only if its attn lives.
    fn kill_at(&mut self, moment: Pause) {
        let held = moment.held();
        moment.disarm();
        self.kill();
        drop(held);
    }

    fn kill(&mut self) {
        let server = self.w.attnx_server();
        if self.killed != Killed::Server {
            self.w.kill();
        }
        if self.killed != Killed::Attn {
            server.kill();
        }
        if self.killed != Killed::Server {
            self.w.start();
            self.app = self.w.app();
        }
    }

    /// The rows of the chat once it has said the words and rests.
    fn rows_at_rest(&self, chat: &SessionID, last: &str) -> Vec<Value> {
        let mut screen = self.app.watch_chat(chat.as_str());
        screen.await_row(|row| row["text"] == last);
        let idle = |s: &Session| s.state == SessionState::Idle;
        let rested = self.app.await_session(chat.as_str(), idle);
        assert!(rested.failure.is_none(), "{:?}", self.killed);
        screen.rows_once(|row| row["text"] == last)
    }

    fn says_once(&self, chat: &SessionID, texts: &[&str]) {
        let rows = self.rows_at_rest(chat, texts.last().unwrap());
        for text in texts {
            let said = rows.iter().filter(|row| row["text"] == *text).count();
            assert_eq!(said, 1, "{text}, {:?}: {rows:?}", self.killed);
        }
    }

    /// Each answer that the chat got has cost one token in and one out.
    fn has_paid_for(&self, chat: &SessionID, answers: i64) {
        self.w.settle();
        let open = self.w.client().query();
        let chat = open.iter().find(|s| s.id == *chat).unwrap();
        let usage = chat.usage.as_ref().unwrap();
        assert_eq!(usage.total_tokens, 2 * answers, "{:?}", self.killed);
        assert!(!usage.has_unpriced_usage, "{:?}: {usage:?}", self.killed);
    }

    /// The words are in the draft of the chat, where they can have been before the app came.
    fn has_back(&self, chat: &SessionID, words: &str) {
        let drafts = self.app.initial.drafts.iter().flatten();
        let mut drafts = drafts.filter(|draft| draft.owner.id == chat.as_str());
        let held = drafts.next().and_then(|draft| draft.chat.as_ref());
        match held {
            Some(held) => assert_eq!(held.markdown.as_deref(), Some(words)),
            None => drop(draft_reads(&self.app, chat.as_str(), words)),
        }
        self.w.settle();
        for changed in self.app.take_events::<DraftUpdatedMessage>("draft_updated") {
            let held = changed.draft.chat.unwrap();
            assert_eq!(held.markdown.as_deref(), Some(words), "{:?}", self.killed);
        }
    }

    fn the_other_chat_went_on(self) {
        self.rest.finish(said(" tables."));
        let beside = self.beside.id.clone();
        let mut screen = self.app.watch_chat(beside.as_str());
        let ends = |row: &Value| row["_tag"] == "turn";
        let rows = screen.rows_once(ends);
        let answers: Vec<_> = rows.iter().filter(|r| r["_tag"] == "assistant").collect();
        assert!(!answers.is_empty(), "{:?}: {rows:?}", self.killed);
        let asked = self.w.model().times_asked("name the tables");
        assert_eq!(asked, 1 + usize::from(self.killed != Killed::Attn));
    }
}

fn a_crash_as_an_agent_starts_leaves_one_agent_that_reports_once(killed: Killed) {
    let mut crash = Crash::prepare(killed);
    let (counts, held) = Reply::held(said("For"));
    let helper = vec![counts, Reply::Whole(said("Forty."))];
    crash.w.model().answers("count the shelves", helper);
    let main = vec![
        spawns("spawn", "Counter", "count the shelves"),
        Reply::Whole(said("Asked.")),
        Reply::Whole(said("There are forty.")),
    ];
    crash.w.model().answers("ask a helper", main);
    let named = crash.w.pause_at("attnx-agent-named");
    says(&crash.app, &crash.chat, "ask a helper");
    let agent = await_agent(&crash.app, &crash.chat, "Counter");
    crash.kill_at(named);
    crash.w.model().await_asked("count the shelves", 1);
    held.finish(said("ty."));

    crash.says_once(&crash.chat.id, &["Asked.", "There are forty."]);
    let open = crash.w.client().query();
    let agents = open.iter().filter(|s| s.label == "Counter");
    assert_eq!(agents.map(|s| &s.id).collect::<Vec<_>>(), [&agent.id]);
    crash.the_other_chat_went_on();
}

fn a_crash_as_an_answer_is_stored_shows_and_counts_it_once(killed: Killed) {
    let mut crash = Crash::prepare(killed);
    let (begun, rest) = Reply::held(vec![]);
    let replies = vec![begun, Reply::Whole(said("Forty."))];
    crash.w.model().answers("count the rows", replies);
    says(&crash.app, &crash.chat, "count the rows");
    crash.w.model().await_asked("count the rows", 1);
    crash.w.settle();
    let storing = crash.w.pause_at("chat-batch-committing");
    rest.finish(said("Forty."));
    crash.kill_at(storing);
    crash.says_once(&crash.chat.id, &["count the rows", "Forty."]);
    crash.has_paid_for(&crash.chat.id, 1);
    crash.the_other_chat_went_on();
}

fn a_crash_as_a_program_starts_never_runs_its_command_twice(killed: Killed) {
    let mut crash = Crash::prepare(killed);
    let command = "echo ran >> ran; mkfifo go; echo started; read x < go; printf '%s-%s' all over";
    let replies = vec![
        Reply::Whole(called("count", "bash", &json!({"command": command}))),
        Reply::Whole(said("That was it.")),
    ];
    crash.w.model().answers("count the rows", replies);
    let shop = crash.w.path("shop");
    let mut screen = crash.app.watch_chat(crash.chat.id.as_str());
    says(&crash.app, &crash.chat, "count the rows");
    screen.await_row(|row| row["output"]["text"] == "started");
    crash.kill();
    let was_cut = crash.killed != Killed::Attn;
    if !was_cut {
        fs::write(shop.join("go"), "on\n").unwrap();
    }

    crash.says_once(&crash.chat.id, &["count the rows", "That was it."]);
    assert_eq!(fs::read_to_string(shop.join("ran")).unwrap(), "ran\n");
    let asked = crash.w.model().await_asked("count the rows", 2).body;
    let has_ended = asked.to_string().contains("all-over");
    assert_eq!(has_ended, !was_cut, "{killed:?}: {asked}");
    crash.has_paid_for(&crash.chat.id, 2);
    crash.the_other_chat_went_on();
}

fn a_crash_as_a_chat_closes_leaves_it_closed_until_it_is_resumed(killed: Killed) {
    let mut crash = Crash::prepare(killed);
    let (begun, _never) = Reply::held(said("For"));
    crash.w.model().answers("count the rows", vec![begun]);
    says(&crash.app, &crash.chat, "count the rows");
    crash.w.model().await_asked("count the rows", 1);
    closes(&crash.app, crash.chat.id.as_str());
    crash.kill();
    crash.w.settle();
    let open = crash.w.client().query();
    assert!(open.iter().all(|s| s.id != crash.chat.id), "{killed:?}");
    assert_eq!(crash.w.model().times_asked("count the rows"), 1);

    reopens(&crash.app, crash.chat.id.as_str());
    let idle = |s: &Session| s.state == SessionState::Idle;
    let chat = crash.app.await_session(crash.chat.id.as_str(), idle);
    told(&crash.app, &chat, "and now?", "Fine.");
    let asked = crash.w.model().await_asked("and now?", 1).body.to_string();
    assert!(asked.contains("count the rows"), "{killed:?}: {asked}");
    crash.the_other_chat_went_on();
}

fn a_crash_as_unread_words_return_gives_them_back_once(killed: Killed) {
    let mut crash = Crash::prepare(killed);
    let (begun, _never) = Reply::held(said("For"));
    crash.w.model().answers("count the rows", vec![begun]);
    says(&crash.app, &crash.chat, "count the rows");
    crash.w.model().await_asked("count the rows", 1);
    let chat = crash.chat.id.clone();
    crash.app.say_to_chat(chat.as_str(), "and the columns");
    crash.w.settle();
    let returning = crash.w.pause_at("chat-batch-committing");
    let stop = ChatStopMessage {
        session_id: chat.clone(),
        request_id: "stop".into(),
        ..ChatStopMessage::new()
    };
    crash.app.send(&stop);
    crash.kill_at(returning);

    crash.has_back(&chat, "and the columns");
    crash.w.settle();
    let rows = crash
        .app
        .watch_chat(chat.as_str())
        .await_rows(|rows| !rows.is_empty());
    assert!(
        rows.iter().all(|row| row["text"] != "and the columns"),
        "{killed:?}"
    );
    assert_eq!(crash.w.model().times_asked("and the columns"), 0);
    crash.the_other_chat_went_on();
}
