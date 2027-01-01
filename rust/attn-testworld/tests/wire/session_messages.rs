#![expect(
    clippy::disallowed_methods,
    reason = "test code reads the event log, the logs and writes transcripts directly"
)]

use std::cell::RefCell;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Write as _;
use std::time::Duration;

use attn_protocol::{
    BusStatusGetMessage, ListAnalyticsRecordsMessage, Session, SessionClosedMessage,
    SessionExitedMessage, SessionKind, SessionState,
};
use attn_testworld::{App, CLAUDE, CODEX, Gate, HeldChatTurn, PairedOutpost, Run, World};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

pub(super) const SETTING: &str = "conversation_search_enabled";

const ADDED: &str = "session.message.added";

/// Set anew once the messages that waited are home, or could not be sent.
const DELIVERY: &str = "bus-deliver:session-messages-to-home";

/// Longer than the wait between two looks at a transcript, and too short for a bridge to miss a heartbeat.
const A_LOOK: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Place {
    Home,
    Outpost,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shown {
    Chat,
    Terminal,
}

/// One agent on the home or on an outpost, and the home's event log.
pub(super) struct Stage {
    pub(super) home: World,
    pub(super) outpost: Option<(World, PairedOutpost)>,
    pub(super) app: App,
    pub(super) harness: &'static str,
    pub(super) session: String,
    pub(super) run: Option<Run>,
    /// The conversation that a terminal's agent took its last prompt in.
    conversation: RefCell<String>,
    /// The chat as it last rested.
    rested: RefCell<Option<Session>>,
}

impl Stage {
    pub(super) fn new(place: Place, shown: Shown, harness: &'static str) -> Stage {
        let stage = Stage::with_setting(place, shown, harness, "true");
        stage.settle();
        stage
    }

    pub(super) fn with_setting(
        place: Place,
        shown: Shown,
        harness: &'static str,
        collects: &str,
    ) -> Stage {
        let mut home = World::new(&[harness]);
        let app = home.app();
        app.set("chat_agents_enabled", "true");
        app.set(SETTING, collects);
        let outpost = (place == Place::Outpost).then(|| {
            let world = World::new(&[harness]);
            let paired = home.pair_outpost(&app, "studio", &world);
            (world, paired)
        });
        let host = outpost.as_ref().map(|(_, paired)| paired.id.clone());
        let runner = outpost.as_ref().map_or(&home, |(world, _)| world);
        if shown == Shown::Terminal && harness == CODEX {
            runner.set_codex_folder_trust(&runner.path("shop"), "trusted");
        }
        let session = home.spawn(&app, harness, &runner.path("shop"), |m| {
            m.host = host;
            m.kind = (shown == Shown::Chat).then_some(SessionKind::Chat);
        });
        let rested = (shown == Shown::Chat)
            .then(|| app.await_shown(&session, |s| s.state == SessionState::Idle));
        let run = match shown {
            Shown::Chat => None,
            Shown::Terminal => Some(runner.launched_in(app.terminal(&session).as_str())),
        };
        Stage {
            home,
            outpost,
            app,
            harness,
            session,
            run,
            conversation: RefCell::default(),
            rested: RefCell::new(rested),
        }
    }

    pub(super) fn runner(&self) -> &World {
        self.outpost.as_ref().map_or(&self.home, |(world, _)| world)
    }

    pub(super) fn runner_mut(&mut self) -> &mut World {
        match &mut self.outpost {
            Some((world, _)) => world,
            None => &mut self.home,
        }
    }

    pub(super) fn settle(&self) {
        self.runner().settle();
        self.home.settle();
    }

    pub(super) fn ask(&self, words: &str) {
        match &self.run {
            None => self.app.say_to_chat(&self.session, words),
            Some(run) => {
                self.app.type_line(&self.session, words);
                let (_, conversation) = run.prompted_conversation();
                self.conversation.replace(conversation);
            }
        }
    }

    pub(super) fn turn(&self, words: &str) {
        self.ask(words);
        self.finish(words);
    }

    /// The stand-in of a chat answers on its own, and a terminal's when it is told.
    pub(super) fn finish(&self, words: &str) {
        match &self.run {
            None => {
                self.await_answer(words);
                self.await_rest(|_| true);
            }
            Some(run) => run.reply(&marked(&self.answer(words))),
        }
        self.settle();
    }

    /// Ends the turn of a terminal with an answer that only its transcript tells of.
    fn finish_unheard(&self, words: &str) {
        let answer = marked(&self.answer(words));
        let run = self.run.as_ref().unwrap();
        match self.harness {
            CODEX => {
                let server = self.runner().codex_server();
                server.reply_thread_unheard(&self.conversation.borrow(), &answer);
            }
            _ => run.reply_unheard(&answer),
        }
    }

    /// Adds a line to the transcript of a Claude Code terminal that no hook and no look at the transcript tells of.
    pub(super) fn claude_writes(&self, role: &str, content: Value, sums_up: bool) {
        let conversation = self.conversation.borrow();
        let runner = self.runner();
        let transcript = runner.claude_transcript(&runner.path("shop"), &conversation);
        let line = json!({
            "type": role,
            "uuid": uuid::Uuid::new_v4().to_string(),
            "sessionId": *conversation,
            "timestamp": "2026-12-31T12:00:00Z",
            "isCompactSummary": sums_up,
            "message": {"role": role, "content": content},
        });
        let mut file = File::options().append(true).open(&transcript.path).unwrap();
        writeln!(file, "{line}").unwrap();
    }

    /// Waits until the chat rests again after its last rest.
    pub(super) fn await_rest(&self, as_it_should: impl Fn(&Session) -> bool) {
        let last = self.rested.borrow().clone().unwrap();
        let rests = |s: &Session| s.state == SessionState::Idle && as_it_should(s);
        let rested = self.app.await_state_after(&last, rests);
        self.rested.replace(Some(rested));
    }

    pub(super) fn await_answer(&self, words: &str) {
        let answers = self.answers(words);
        let row = format!("assistant: {}", answers.last().unwrap());
        self.app.await_chat_row(&self.session, &row);
    }

    /// What the agent answers to the words.
    fn answer(&self, words: &str) -> String {
        match (&self.run, self.harness) {
            (None, CLAUDE) => format!("done: {words}"),
            _ => format!("you said: {words}"),
        }
    }

    /// The messages that the agent says after the words. The stand-in Codex says two around a gate.
    pub(super) fn answers(&self, words: &str) -> Vec<String> {
        match words.starts_with("gate ") {
            true => vec!["before the gate".into(), "after the gate".into()],
            false => vec![self.answer(words)],
        }
    }

    /// Asks an agent that answers only once it is let go, and returns the words.
    pub(super) fn ask_held(&self) -> (String, Held) {
        match (&self.run, self.harness) {
            (None, CLAUDE) => {
                self.runner().hold_chat_turns();
                self.app.send_to_chat(&self.session, "two");
                ("two".into(), Held::Turn(self.runner().next_chat_turn()))
            }
            (None, _) => {
                let gate = Gate::new(self.runner(), "gate");
                let words = gate.words();
                self.app.send_to_chat(&self.session, &words);
                let prompt = |nth| self.runner().await_acp_read_nth("session/prompt", nth);
                assert_eq!(prompt(1).0, words);
                (words, Held::Gate(gate))
            }
            (Some(_), _) => {
                self.ask("two");
                ("two".into(), Held::Terminal)
            }
        }
    }

    pub(super) fn let_go(&self, held: Held) {
        match held {
            Held::Turn(turn) => turn.answer(&self.answer("two")),
            Held::Gate(gate) => gate.open(),
            Held::Terminal => self.finish_unheard("two"),
        }
    }

    /// Expects one event for each of the words and one for the answer to them.
    fn expect_turns(&self, turns: &[&str]) {
        assert_eq!(self.told(), self.messages_of(turns));
    }

    fn messages_of(&self, turns: &[&str]) -> Vec<(String, String)> {
        let mut expected = Vec::new();
        for words in turns {
            expected.push(("user".to_string(), words.to_string()));
            let answers = self.answers(words).into_iter();
            expected.extend(answers.map(|answer| ("agent".into(), answer)));
        }
        expected
    }

    pub(super) fn close(&self) {
        self.home.client().unregister(&self.session);
        self.app
            .await_event("session_closed", |m: &SessionClosedMessage| {
                m.session_ledger_entry.id.as_str() == self.session
            });
        self.settle();
    }

    /// Closes the session, and waits for the last read of a chat's log, which comes once its agent's process has ended.
    pub(super) fn close_until_the_last_read(&self) {
        let of_chat = self.run.is_none();
        let last_read = of_chat.then(|| self.runner().pause_at("chat-agent-end-handled"));
        self.close();
        if let Some(last_read) = last_read {
            last_read.held().release();
        }
    }

    /// Ends the daemon that runs the agent as it stands.
    fn kill(&mut self) {
        match &mut self.outpost {
            Some((world, paired)) => paired.crash(&self.app, world),
            None => self.home.kill(),
        }
    }

    /// Starts the daemon that runs the agent again, with its app when it is the home.
    pub(super) fn start(&mut self) {
        match &mut self.outpost {
            Some((world, paired)) => paired.reconnect(&self.app, world),
            None => {
                self.home.start();
                self.app = self.home.app();
            }
        }
    }

    /// The messages that the home was told of, in their order, once nothing is on its way any more.
    pub(super) fn told(&self) -> Vec<(String, String)> {
        self.runner().elapse(A_LOOK);
        self.settle();
        let armings = self.runner().clock_armings();
        self.runner().fire(DELIVERY);
        self.runner().await_timer_since(DELIVERY, armings);
        self.settle();
        said(&self.home, &self.session)
    }
}

/// What keeps an agent from its answer.
pub(super) enum Held {
    Turn(HeldChatTurn),
    Gate(Gate),
    Terminal,
}

pub(super) fn marked(answer: &str) -> String {
    format!("{answer} <!-- attn:state=idle -->")
}

fn events_of(world: &World) -> Vec<(String, Value)> {
    let path = world.data().join("home.db");
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut query = db
        .prepare("SELECT subject, payload FROM bus_events WHERE name = ? ORDER BY seq")
        .unwrap();
    let rows = query.query_map([ADDED], |row| {
        let payload: String = row.get(1)?;
        Ok((row.get(0)?, serde_json::from_str(&payload).unwrap()))
    });
    rows.unwrap().map(|row| row.unwrap()).collect()
}

fn said(world: &World, session: &str) -> Vec<(String, String)> {
    let of_session = events_of(world)
        .into_iter()
        .filter(|(subject, _)| subject == session);
    let mut cursors = HashSet::new();
    let shown = of_session.map(|(_, message)| {
        let cursor = message["cursor"].as_str().unwrap().to_string();
        assert!(!cursor.is_empty() && cursors.insert(cursor), "{message}");
        assert_ne!(message["at"], "", "{message}");
        let text = message["text"].as_str().unwrap();
        let text = text.split(" <!--").next().unwrap();
        (message["who"].as_str().unwrap().into(), text.into())
    });
    shown.collect()
}

fn every_message_of_a_run(place: Place, shown: Shown, harness: &'static str) {
    let stage = Stage::new(place, shown, harness);
    stage.turn("one");
    stage.turn("two");
    stage.expect_turns(&["one", "two"]);
}

fn a_close_right_after_a_reply(place: Place, shown: Shown, harness: &'static str) {
    let stage = Stage::new(place, shown, harness);
    stage.ask("one");
    match &stage.run {
        None => stage.await_answer("one"),
        Some(run) => run.reply(&marked(&stage.answer("one"))),
    }
    stage.close_until_the_last_read();
    stage.expect_turns(&["one"]);
}

/// The agent answers while no daemon runs, and the next one dies at the point while it tells of the answer.
fn a_crash_at(point: &str, place: Place, shown: Shown, harness: &'static str) {
    let mut stage = Stage::new(place, shown, harness);
    stage.turn("one");
    let (words, held) = stage.ask_held();
    stage.kill();
    stage.let_go(held);
    stage.runner_mut().start_into_crash(point);
    stage.start();
    if shown == Shown::Chat {
        stage.await_answer(&words);
    }
    stage.expect_turns(&["one", &words]);
}

fn a_crash_before_the_messages_are_saved(place: Place, shown: Shown, harness: &'static str) {
    a_crash_at("session-messages-read", place, shown, harness);
}

fn a_crash_after_the_messages_are_saved(place: Place, shown: Shown, harness: &'static str) {
    a_crash_at("session-messages-saved", place, shown, harness);
}

fn an_agent_that_goes_on_while_attn_is_down(place: Place, shown: Shown, harness: &'static str) {
    let mut stage = Stage::new(place, shown, harness);
    stage.turn("one");
    let (words, held) = stage.ask_held();
    stage.kill();
    stage.let_go(held);
    stage.start();
    if shown == Shown::Chat {
        stage.await_answer(&words);
    }
    stage.expect_turns(&["one", &words]);
}

/// The daemon dies while it takes an answer into the log of a chat.
fn a_crash_at_a_commit(step: &str, place: Place, harness: &'static str) {
    let mut stage = Stage::new(place, Shown::Chat, harness);
    stage.turn("one");
    let (words, held) = stage.ask_held();
    stage.settle();
    let batch = match harness {
        CLAUDE => "stream-json-batch",
        _ => "chat-batch",
    };
    let pause = stage.runner().pause_at(&format!("{batch}-{step}"));
    stage.let_go(held);
    let commit = pause.held();
    stage.kill();
    pause.disarm();
    drop(commit);
    stage.start();
    stage.await_answer(&words);
    stage.expect_turns(&["one", &words]);
}

fn a_failed_run(place: Place, shown: Shown, harness: &'static str) {
    let stage = Stage::new(place, shown, harness);
    stage.turn("one");
    let mut expected = stage.messages_of(&["one"]);
    match (&stage.run, harness) {
        (Some(run), _) => {
            stage.ask("two");
            run.exit(1);
            stage
                .app
                .await_event("session_exited", |m: &SessionExitedMessage| {
                    m.session_id.as_str() == stage.session
                });
            expected.push(("user".into(), "two".into()));
        }
        (None, CLAUDE) => {
            let fails = json!({"failure": "the model is away"});
            stage.runner().claude_answers_json("two", vec![fails]);
            stage.ask("two");
            stage.await_rest(|s| s.failure.is_some());
            expected.push(("user".into(), "two".into()));
        }
        (None, _) => {
            stage.ask("recorded");
            stage.await_rest(|s| s.failure.is_some());
            expected.push(("user".into(), "recorded".into()));
        }
    }
    stage.settle();
    assert_eq!(stage.told(), expected);
}

fn a_stopped_run(place: Place, shown: Shown, harness: &'static str) {
    let stage = Stage::new(place, shown, harness);
    stage.turn("one");
    let mut expected = stage.messages_of(&["one"]);
    match (&stage.run, harness) {
        (Some(run), _) => {
            stage.ask("two");
            run.halt();
            expected.push(("user".into(), "two".into()));
        }
        (None, CLAUDE) => {
            stage.ask("hold on");
            stage.runner().await_chat_turn_nth(1);
            stage.app.stop_chat(&stage.session);
            stage.await_rest(|_| true);
            expected.push(("user".into(), "hold on".into()));
        }
        (None, _) => {
            let (words, _held) = stage.ask_held();
            stage.app.stop_chat(&stage.session);
            stage.await_rest(|_| true);
            expected.push(("user".into(), words));
            expected.push(("agent".into(), "before the gate".into()));
        }
    }
    stage.settle();
    assert_eq!(stage.told(), expected);
}

/// The agent answers while its outpost is away for more than an hour, so the answer waits in the outpost's event log.
fn an_outpost_that_was_away(shown: Shown, harness: &'static str) {
    let mut stage = Stage::new(Place::Outpost, shown, harness);
    stage.turn("one");
    let (words, held) = stage.ask_held();
    stage.settle();
    let (outpost, paired) = stage.outpost.as_ref().unwrap();
    paired.drop_link(&stage.app);
    let answer = ("agent".into(), stage.answers(&words).pop().unwrap());
    let mut armings = outpost.clock_armings();
    match &stage.run {
        Some(run) => run.reply(&marked(&stage.answer("two"))),
        None => stage.let_go(held),
    }
    while !said(outpost, &stage.session).contains(&answer) {
        outpost.await_timer_since(DELIVERY, armings);
        armings = outpost.clock_armings();
    }
    outpost.pass_retention(1);
    assert!(said(outpost, &stage.session).contains(&answer));
    assert!(!said(&stage.home, &stage.session).contains(&answer));

    paired.restore_link(&stage.app);
    let sent = outpost.pause_at("session-message-sent-home");
    outpost.fire(DELIVERY);
    let sent_once = sent.held();
    stage.kill();
    sent.disarm();
    drop(sent_once);
    stage.start();
    stage.expect_turns(&["one", &words]);

    stage.runner().pass_retention(1);
    assert_eq!(said(stage.runner(), &stage.session), []);
    stage.home.pass_retention(1);
    assert_eq!(said(&stage.home, &stage.session), []);
}

#[test]
fn a_claude_chat_on_an_outpost_that_was_away() {
    an_outpost_that_was_away(Shown::Chat, CLAUDE);
}

#[test]
fn a_codex_chat_on_an_outpost_that_was_away() {
    an_outpost_that_was_away(Shown::Chat, CODEX);
}

#[test]
fn a_claude_terminal_on_an_outpost_that_was_away() {
    an_outpost_that_was_away(Shown::Terminal, CLAUDE);
}

#[test]
fn a_codex_terminal_on_an_outpost_that_was_away() {
    an_outpost_that_was_away(Shown::Terminal, CODEX);
}

#[test]
fn nothing_is_told_before_the_setting_is_on_and_then_all_that_was_said() {
    for (shown, harness) in [(Shown::Chat, CODEX), (Shown::Terminal, CLAUDE)] {
        let stage = Stage::with_setting(Place::Home, shown, harness, "false");
        stage.settle();
        stage.turn("one");
        stage.turn("two");
        assert_eq!(stage.told(), []);
        stage.app.set(SETTING, "true");
        stage.expect_turns(&["one", "two"]);
    }
}

#[test]
fn a_terminal_that_closes_tells_what_no_hint_told_of() {
    for place in [Place::Home, Place::Outpost] {
        let stage = Stage::new(place, Shown::Terminal, CLAUDE);
        stage.turn("one");
        let more = json!([{"type": "text", "text": "one more thing"}]);
        stage.claude_writes("assistant", more, false);
        stage.close();
        let mut expected = stage.messages_of(&["one"]);
        expected.push(("agent".into(), "one more thing".into()));
        assert_eq!(stage.told(), expected);
    }
}

#[test]
fn a_chat_that_closes_untold_keeps_its_log_until_it_has_been_read() {
    let mut stage = Stage::with_setting(Place::Home, Shown::Chat, CODEX, "false");
    stage.turn("one");
    stage.home.stop();
    let log = stage
        .home
        .data()
        .join(format!("chat-sessions/{}.db", stage.session));
    let hidden = stage.home.hide_chat_log(&stage.session);
    stage.start();
    stage.app.set(SETTING, "true");
    stage.close();
    assert_eq!(stage.told(), []);

    stage.home.stop();
    hidden.restore();
    let ended = stage.home.pause_at("chat-agent-end-handled");
    stage.start();
    ended.held().release();
    stage.expect_turns(&["one"]);
    assert!(!log.exists(), "{log:?} is still there");
}

/// All that `attn bus` is told.
pub(super) fn bus_status(app: &App) -> String {
    let asked = BusStatusGetMessage {
        request_id: "bus-status".into(),
        ..BusStatusGetMessage::new()
    };
    let answers = |answer: &Value| answer["request_id"] == "bus-status";
    app.request(&asked, "bus_status_result", answers)
        .to_string()
}

pub(super) fn analytics(app: &App) -> String {
    let asked = ListAnalyticsRecordsMessage {
        request_id: Some("records".into()),
        limit: 1000,
        ..ListAnalyticsRecordsMessage::new()
    };
    let answers = |answer: &Value| answer["request_id"] == "records";
    app.request(&asked, "list_analytics_records_result", answers)
        .to_string()
}

pub(super) const PASSWORD: &str = "hunter2hunter2";

pub(super) const PRINTED: &str = "printed-by-a-tool";

pub(super) const SUMMED_UP: &str = "summed-up-by-the-harness";

#[test]
fn secrets_tool_output_and_summaries_stay_out_of_the_events_and_words_out_of_logs_and_analytics() {
    let word = "marzipan";
    let chat = Stage::new(Place::Home, Shown::Chat, CODEX);
    chat.app.set("analytics.enabled", "true");
    chat.settle();
    chat.turn(&format!("{word} password={PASSWORD}"));
    chat.app.say_to_chat(&chat.session, "call 2");
    chat.await_rest(|_| true);
    chat.app.say_to_chat(&chat.session, "compact 900 100");
    chat.settle();

    let terminal = Stage::new(Place::Home, Shown::Terminal, CLAUDE);
    terminal.app.set("analytics.enabled", "true");
    terminal.turn(&format!("{word} password={PASSWORD}"));
    let calls =
        json!([{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "x"}}]);
    let printed = json!([{"type": "tool_result", "tool_use_id": "t1", "content": PRINTED}]);
    let at_the_end = json!([{"type": "text", "text": format!("{word} at the end")}]);
    terminal.claude_writes("assistant", calls, false);
    terminal.claude_writes("user", printed, false);
    terminal.claude_writes("user", json!(SUMMED_UP), true);
    terminal.claude_writes("assistant", at_the_end, false);

    for stage in [chat, terminal] {
        let told = stage.told();
        let texts: Vec<_> = told.iter().map(|(_, text)| text.as_str()).collect();
        assert!(texts[0].starts_with(word), "{texts:?}");
        let events = format!("{:?}", events_of(&stage.home));
        for kept_out in [PASSWORD, PRINTED, SUMMED_UP] {
            assert!(!events.contains(kept_out), "{kept_out} is in {events}");
        }
        if stage.run.is_some() {
            assert_eq!(*texts.last().unwrap(), format!("{word} at the end"));
        }
        let (status, records) = (bus_status(&stage.app), analytics(&stage.app));
        assert!(records.contains(ADDED), "{records}");
        for (place, text) in [("attn bus", status), ("analytics", records)] {
            assert!(!text.contains(word), "{place} has the words: {text}");
        }
        for name in ["daemon.log", "daemon.stderr"] {
            let log = fs::read_to_string(stage.home.data().join(name)).unwrap_or_default();
            assert!(!log.contains(word), "{name} has the words: {log}");
        }
    }
}

#[test]
fn a_chat_whose_log_lacks_the_answer_at_a_crash() {
    for place in [Place::Home, Place::Outpost] {
        for harness in [CLAUDE, CODEX] {
            a_crash_at_a_commit("committing", place, harness);
        }
    }
}

#[test]
fn a_chat_whose_log_has_the_answer_at_a_crash() {
    for place in [Place::Home, Place::Outpost] {
        for harness in [CLAUDE, CODEX] {
            a_crash_at_a_commit("committed", place, harness);
        }
    }
}

macro_rules! everywhere {
    ($($scenario:ident)*) => {$(
        mod $scenario {
            use super::{CLAUDE, CODEX, Place, Shown};

            #[test]
            fn in_a_claude_chat_on_the_home() {
                super::$scenario(Place::Home, Shown::Chat, CLAUDE);
            }

            #[test]
            fn in_a_codex_chat_on_the_home() {
                super::$scenario(Place::Home, Shown::Chat, CODEX);
            }

            #[test]
            fn in_a_claude_terminal_on_the_home() {
                super::$scenario(Place::Home, Shown::Terminal, CLAUDE);
            }

            #[test]
            fn in_a_codex_terminal_on_the_home() {
                super::$scenario(Place::Home, Shown::Terminal, CODEX);
            }

            #[test]
            fn in_a_claude_chat_on_an_outpost() {
                super::$scenario(Place::Outpost, Shown::Chat, CLAUDE);
            }

            #[test]
            fn in_a_codex_chat_on_an_outpost() {
                super::$scenario(Place::Outpost, Shown::Chat, CODEX);
            }

            #[test]
            fn in_a_claude_terminal_on_an_outpost() {
                super::$scenario(Place::Outpost, Shown::Terminal, CLAUDE);
            }

            #[test]
            fn in_a_codex_terminal_on_an_outpost() {
                super::$scenario(Place::Outpost, Shown::Terminal, CODEX);
            }
        }
    )*};
}

everywhere! {
    every_message_of_a_run
    a_failed_run
    a_stopped_run
    a_close_right_after_a_reply
    a_crash_before_the_messages_are_saved
    a_crash_after_the_messages_are_saved
    an_agent_that_goes_on_while_attn_is_down
}
