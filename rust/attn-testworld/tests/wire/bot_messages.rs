use attn_protocol::{
    Bot, BotExchange, BotExchangesGetMessage, BotExchangesMessage, BotMsgResult,
    BotsUpdatedMessage, SessionState,
};
use attn_test_programs::write_program;
use attn_testworld::{App, CLAUDE, ChatTurn, HeldChatTurn, World};
use serde_json::json;

use super::mcp::mcp_tool_call;

const COST_QUESTION: &str =
    "What can a home cost a month?\nIt is for \"Mill Lane 12\" & its garage.";
const NO_WORDS: &str = "";

struct BotPair {
    w: World,
    app: App,
    ledger: Bot,
    iris: Bot,
}

impl BotPair {
    fn start() -> BotPair {
        let mut w = World::new(&[CLAUDE]);
        w.hold_chat_turns();
        let (app, cli) = (w.app(), w.client());
        for key in ["chat_agents_enabled", "modules_enabled", "bots_enabled"] {
            app.set(key, "true");
        }
        app.set("new_chat_harness", CLAUDE);
        let ledger: Bot = cli.run("bot new", json!({"name": "Ledger"}));
        app.await_session(&ledger.session_id, |s| s.state == SessionState::Idle);
        w.await_resting_agent();
        let iris: Bot = cli.run("bot new", json!({"name": "Iris"}));
        app.await_session(&iris.session_id, |s| s.state == SessionState::Idle);
        BotPair {
            w,
            app,
            ledger,
            iris,
        }
    }

    fn break_bot(&self) {
        let ended = self.w.pause_at("chat-agent-end-handled");
        let broken = self.w.data().join("broken-claude");
        write_program(&broken, "#!/bin/sh\nexit 1\n", 0o755);
        self.app
            .set("claude_chat_executable", broken.to_str().unwrap());
        ended.held().release();
    }

    fn writes(&self, from: &ChatTurn, to: &Bot, text: &str) -> String {
        let (addr, path, auth) = claude_mcp_endpoint(from);
        let raw = mcp_tool_call(
            &addr,
            &path,
            &auth,
            "bot_msg",
            json!({"bot": to.name, "text": text}),
        );
        let sent: BotMsgResult = serde_json::from_str(&raw)
            .unwrap_or_else(|err| panic!("bot_msg answered {raw:?}: {err}"));
        assert!(
            sent.id.starts_with("bm-"),
            "bot_msg answered {raw:?}, want a bm- id"
        );
        sent.id
    }

    fn reads(&self, from: &Bot, message: &str, answer: &str, text: &str) -> HeldChatTurn {
        let note = self.w.next_chat_turn();
        let want = format!(
            "<attn-note kind=\"bot-message\" from=\"{}\" message=\"{message}\" answer=\"{answer}\">\n{text}\n</attn-note>",
            from.name
        );
        assert!(
            note.turn.prompt.ends_with(&want),
            "the bot was handed {:?}, want suffix {want:?}",
            note.turn.prompt
        );
        note
    }

    fn exchange(&self, id: &str) -> BotExchange {
        let get = BotExchangesGetMessage {
            exchange: id.into(),
            ..BotExchangesGetMessage::new()
        };
        let read: BotExchangesMessage =
            self.app
                .request(&get, "bot_exchanges", |m: &BotExchangesMessage| {
                    m.exchange == id
                });
        assert_eq!(
            read.exchanges.len(),
            1,
            "the exchange {id} reads as {:?}, want it alone",
            read.exchanges
        );
        assert_eq!(read.exchanges[0].id, id);
        read.exchanges.into_iter().next().unwrap()
    }

    fn await_read(&self, bots: &App, message: &str) {
        loop {
            bots.await_event::<BotsUpdatedMessage>("bots_updated", |_| true);
            if self.exchange(message).messages[0].error.is_none() {
                return;
            }
        }
    }

    fn ask_while_ledger_cannot_start(&self) -> (HeldChatTurn, String) {
        self.app
            .say_to_chat(&self.iris.session_id, "What can we pay?");
        let writing = self.w.next_chat_turn();
        self.break_bot();
        let asked = self.writes(&writing.turn, &self.ledger, COST_QUESTION);
        self.app
            .watch_chat(&self.ledger.session_id)
            .await_row(|row| row["_tag"] == "end" && row["notStarted"] == true);
        self.w.settle();
        self.app.set("claude_chat_executable", "");
        (writing, asked)
    }
}

fn claude_mcp_endpoint(turn: &ChatTurn) -> (String, String, String) {
    let server = &turn.mcp_servers["attn"];
    let url = server["url"].as_str().expect("attn MCP server url");
    let rest = url.strip_prefix("http://").expect("http url");
    let (addr, path) = match rest.find('/') {
        Some(at) => (rest[..at].to_owned(), rest[at..].to_owned()),
        None => (rest.to_owned(), "/mcp".to_owned()),
    };
    let raw_auth = server["headers"]["Authorization"]
        .as_str()
        .expect("Authorization header");
    let auth = match raw_auth
        .strip_prefix("Bearer ${")
        .and_then(|s| s.strip_suffix('}'))
    {
        Some(var) => format!(
            "Bearer {}",
            turn.env(var)
                .unwrap_or_else(|| panic!("missing env {var} in chat turn"))
        ),
        None => raw_auth.to_owned(),
    };
    (addr, path, auth)
}

#[test]
fn a_bot_that_cannot_start_reads_the_message_once_it_does_and_the_writer_is_told_why() {
    let mut p = BotPair::start();
    let (writing, asked) = p.ask_while_ledger_cannot_start();
    writing.answer("I asked Ledger.");
    let told = p.w.next_chat_turn();
    let opens = format!(
        "<attn-note kind=\"bot-not-started\" bot=\"Ledger\" message=\"{asked}\">\nLedger could not start, so it has not read your message yet. It will read the message when it starts. Reason: "
    );
    assert!(
        told.turn.prompt.contains(&opens),
        "the writer was handed {:?}, want it to hold {opens:?}",
        told.turn.prompt
    );
    assert!(
        !p.exchange(&asked).messages[0]
            .error
            .as_deref()
            .unwrap_or_default()
            .is_empty(),
        "the unread message has no error, want why its reader could not start"
    );
    told.answer("I can't say yet.");
    let rows = p
        .app
        .watch_chat(&p.iris.session_id)
        .rows_once(|row| row["text"] == "I can't say yet.");
    let shown: Vec<&str> = rows
        .iter()
        .filter_map(|row| row["text"].as_str())
        .filter(|text| !text.is_empty())
        .collect();
    assert_eq!(
        shown,
        [
            "What can we pay?",
            "I asked Ledger.",
            "Asked Ledger",
            "I can't say yet."
        ],
        "Iris's chat shows {shown:?}"
    );
    p.app.say_to_chat(&p.ledger.session_id, "Are you there?");
    p.w.next_chat_turn().answer("I am.");
    let reading = p.reads(&p.iris, &asked, "wanted", COST_QUESTION);
    let bots = p.w.app();
    reading.answer(NO_WORDS);
    p.await_read(&bots, &asked);
    assert_eq!(
        p.exchange(&asked).messages[0].error,
        None,
        "the message still has an error after its reader read it"
    );
}

#[test]
fn a_retry_of_the_bot_that_did_not_start_has_it_read_the_message_once() {
    let mut p = BotPair::start();
    let (writing, asked) = p.ask_while_ledger_cannot_start();
    writing.answer("I asked Ledger.");
    p.w.next_chat_turn().answer(NO_WORDS);
    p.app.continue_chat(&p.ledger.session_id);
    let reading = p.reads(&p.iris, &asked, "wanted", COST_QUESTION);
    let copies = reading.turn.prompt.matches(COST_QUESTION).count();
    assert_eq!(
        copies, 1,
        "the prompt has the message {copies} times, want once: {:?}",
        reading.turn.prompt
    );
    let bots = p.w.app();
    reading.answer(NO_WORDS);
    p.await_read(&bots, &asked);
    assert_eq!(
        p.exchange(&asked).messages[0].error,
        None,
        "the message still has an error after its reader read it"
    );
    p.app.say_to_chat(&p.ledger.session_id, "Are you there?");
    let task = p.w.next_chat_turn();
    assert_eq!(
        task.turn.prompt, "Are you there?",
        "after it read the message the bot was handed {:?}, want the user's words alone",
        task.turn.prompt
    );
    task.answer("I am.");
    p.app
        .watch_chat(&p.ledger.session_id)
        .await_row(|row| row["text"] == "I am.");
}
