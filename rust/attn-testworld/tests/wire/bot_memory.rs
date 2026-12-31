use std::path::PathBuf;
use std::time::Duration;

use attn_protocol::{
    AskAnswer, AskAnswerMessage, AskAnswerResultMessage, AsksUpdatedMessage, BotFact,
    BotMemoryChangeResult, BotMemoryGetMessage, BotMemoryListResult, BotMemoryMessage,
    BotMemorySearchResult,
};
use attn_testworld::{App, CLAUDE, CODEX, Client, World, queried_session};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde_json::{Value, json};
use uuid::Uuid;

use super::bot_branches::a_bot_and_its_routine;

const RENT: &str = "The most I can pay is 3 500 a month, and we need three bedrooms.";

struct Flats<'a> {
    w: &'a World,
    app: &'a App,
    cli: &'a Client,
    bot: String,
    chat: String,
}

impl Flats<'_> {
    /// The user writes to the chat, whose agent answers. Gives what the agent read.
    fn hears_in(&self, chat: &str, words: &str) -> String {
        let rested = queried_session(self.cli, chat);
        self.app.say_to_chat(chat, words);
        let working = self
            .app
            .await_state_after(&rested, |s| s.state == attn_protocol::SessionState::Working);
        self.app
            .await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);
        self.w.advance(Duration::from_secs(1));
        self.w.await_chat_prompt(words)
    }

    fn hears(&self, words: &str) -> String {
        self.hears_in(&self.chat, words)
    }

    fn changes(&self, command: &str, args: Value) -> BotMemoryChangeResult {
        self.cli.run_as(&self.chat, command, args)
    }

    /// Sends what the bot's page or a card in its chat runs. The error is why the home refused it.
    fn user(&self, cmd: &str, args: Value) -> Result<(), String> {
        let request = Uuid::new_v4().to_string();
        let mut message = json!({"cmd": cmd, "request_id": request, "bot": self.bot});
        let args = args.as_object().unwrap().clone();
        message.as_object_mut().unwrap().extend(args);
        let answered = |ended: &Value| ended["request_id"] == request[..];
        let ended: Value = self.app.request(&message, "command_outcome", answered);
        match ended["reason"].as_str() {
            Some(why) => Err(why.to_owned()),
            None => Ok(()),
        }
    }

    /// The user answers a question in their own words, and the agent that waits for it reads them.
    fn answers(&self, ask: &str, question: &str, words: &str) {
        let answer = AskAnswerMessage {
            ask_id: ask.into(),
            answers: vec![AskAnswer {
                key: question.into(),
                other: Some(words.into()),
                ..AskAnswer::default()
            }],
            request_id: question.into(),
            ..AskAnswerMessage::default()
        };
        let given = |given: &AskAnswerResultMessage| given.request_id == question;
        let given: AskAnswerResultMessage = self.app.request(&answer, "ask_answer_result", given);
        assert!(given.success, "{given:?}");
        self.w.await_chat_prompt(words);
    }

    fn shown(&self) -> Vec<BotFact> {
        let get = BotMemoryGetMessage {
            bot: self.bot.clone(),
            ..BotMemoryGetMessage::new()
        };
        let read: BotMemoryMessage = self.app.request(&get, "bot_memory", |_| true);
        read.facts
    }

    /// The lines that the chat shows of what the bot remembers, once there are so many.
    fn lines(&self, count: usize) -> Vec<String> {
        let of_memory = |rows: &[Value]| -> Vec<String> {
            let cards = rows.iter().filter(|row| row["_tag"] == "card");
            let cards = cards.filter(|card| card["subject"]["what"] == "memory");
            cards
                .map(|card| card["text"].as_str().unwrap().to_owned())
                .collect()
        };
        let mut screen = self.app.watch_chat(&self.chat);
        of_memory(&screen.await_rows(|rows| of_memory(rows).len() >= count))
    }
}

fn a_bot<'a>(w: &'a World, app: &'a App, cli: &'a Client) -> (Flats<'a>, String) {
    let [chat, routine] = a_bot_and_its_routine(w, app, cli);
    let bot: Value = cli.run("bot show", json!({"bot": "Ledger"}));
    let bot = bot["id"].as_str().unwrap().to_owned();
    let flats = Flats {
        w,
        app,
        cli,
        bot,
        chat,
    };
    (flats, routine)
}

/// A time zone where it is another day than in UTC.
fn zone_of_another_day() -> &'static str {
    match TimeZone::UTC.to_datetime(Timestamp::now()).hour() {
        ..10 => "Pacific/Pago_Pago",
        _ => "Pacific/Kiritimati",
    }
}

#[test]
fn a_bot_remembers_with_the_users_words_corrects_and_doubts_and_the_chat_shows_each_change() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    let (flats, _) = a_bot(&w, &app, &cli);
    flats.hears(RENT);

    flats.hears("> You need 95 square metres\nNo, 7.5 metres of shelves.");
    for never in [
        "my limit is 3 500",
        "The most I can pay is 3 50",
        "need three bed",
        "75 metres of shelves",
        "95 square metres",
    ] {
        let invented = json!({"text": "The rent limit is 3 500 a month", "quote": never});
        let refused = cli.refusal_as(&flats.chat, "bot memory save", invented);
        assert_eq!(refused.code, "quote_not_found", "{never:?}");
    }
    let rent = json!({"text": "The rent limit is 3 500 a month", "quote": "“the most I can pay is 3500 a month”"});
    assert_eq!(flats.changes("bot memory save", rent).fact, 1);
    let bedrooms =
        json!({"text": "The flat needs three bedrooms", "quote": "we need three bedrooms"});
    assert_eq!(flats.changes("bot memory save", bedrooms).fact, 2);

    flats.hears("I got the raise, 4 000 is fine. Two bedrooms and a study would do.");
    let raise =
        json!({"text": "The rent limit is 4 000 a month", "quote": "4 000 is fine", "fact": 1});
    let raised = flats.changes("bot memory save", raise);
    assert_eq!((raised.fact, raised.version), (1, 2));
    let study = json!({"fact": 2, "quote": "Two bedrooms and a study would do"});
    flats.changes("bot memory doubt", study);

    let listed: BotMemoryListResult = cli.run_as(&flats.chat, "bot memory ls", json!({}));
    let [rent, bedrooms] = &listed.facts[..] else {
        panic!("{listed:?}");
    };
    let [now, before] = &rent.versions[..] else {
        panic!("{rent:?}");
    };
    assert_eq!(before.text, "The rent limit is 3 500 a month");
    assert_eq!(
        before.quote.as_ref().unwrap().words,
        "The most I can pay is 3 500 a month"
    );
    assert_eq!(now.quote.as_ref().unwrap().words, "4 000 is fine");
    let doubt = bedrooms.versions[0].doubt.as_ref().unwrap();
    assert_eq!(doubt.words, "Two bedrooms and a study would do");
    assert_eq!(bedrooms.versions[0].text, "The flat needs three bedrooms");
    assert_eq!(
        flats.lines(4),
        [
            "Remembered: The rent limit is 3 500 a month",
            "Remembered: The flat needs three bedrooms",
            "Changed in memory: The rent limit is 4 000 a month",
            "Not sure: The flat needs three bedrooms",
        ]
    );
}

#[test]
fn the_user_reverts_edits_and_settles_what_a_bot_remembers() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    let (flats, _) = a_bot(&w, &app, &cli);
    flats.hears(RENT);
    let rent = json!({"text": "The rent limit is 3 500 a month", "quote": "3 500 a month"});
    flats.changes("bot memory save", rent.clone());
    let mut wrong = rent.clone();
    wrong["text"] = json!("The rent is 3 500 a month");
    wrong["fact"] = json!(1);
    flats.changes("bot memory save", wrong);

    let late = flats.user("bot_memory_revert", json!({"fact": 1, "version": 1}));
    assert!(late.unwrap_err().contains("not the newest"));
    flats
        .user("bot_memory_revert", json!({"fact": 1, "version": 2}))
        .unwrap();
    assert_eq!(
        flats.shown()[0].versions[0].text,
        "The rent limit is 3 500 a month"
    );

    flats.changes(
        "bot memory doubt",
        json!({"fact": 1, "quote": "three bedrooms"}),
    );
    flats.user("bot_memory_keep", json!({"fact": 1})).unwrap();
    assert!(flats.shown()[0].versions[0].doubt.is_none());

    flats
        .user(
            "bot_memory_set",
            json!({"text": "Vera starts school in August"}),
        )
        .unwrap();
    let vera = &flats.shown()[1].versions[0];
    assert!(vera.quote.is_none() && !vera.removed);
    flats.user("bot_memory_remove", json!({"fact": 2})).unwrap();
    flats
        .user("bot_memory_set", json!({"fact": 2, "text": "Vera is six"}))
        .unwrap_err();
    flats.user("bot_memory_revert", json!({"fact": 2})).unwrap();
    let vera = &flats.shown()[1].versions[0];
    assert_eq!(
        (&*vera.text, vera.removed),
        ("Vera starts school in August", false)
    );
    assert_eq!(
        flats.lines(8)[2..],
        [
            "Restored in memory: The rent limit is 3 500 a month",
            "Not sure: The rent limit is 3 500 a month",
            "Still right: The rent limit is 3 500 a month",
            "Remembered: Vera starts school in August",
            "Removed from memory: Vera starts school in August",
            "Restored in memory: Vera starts school in August",
        ]
    );
}

#[test]
fn a_conversation_gets_all_that_the_bot_remembers_at_its_start_and_after_a_compaction_and_what_others_change()
 {
    let zone = zone_of_another_day();
    let mut w = World::with_env(&[CODEX], &[("TZ", zone)]);
    let (app, cli) = (w.app(), w.client());
    let (flats, routine) = a_bot(&w, &app, &cli);
    let nothing_yet = flats.hears(RENT);
    assert!(!nothing_yet.contains("memory"), "{nothing_yet}");
    let rent = json!({"text": "The rent limit is 3 500 a month", "quote": "The most I can pay is 3 500 a month"});
    flats.changes("bot memory save", rent);
    let own_change = flats.hears("Thanks.");
    assert!(!own_change.contains("memory"), "{own_change}");

    let day = w.now().in_tz(zone).unwrap().date();
    let line = format!(
        "1. The rent limit is 3 500 a month (the user said “The most I can pay is 3 500 a month” on {day})"
    );
    let of_routine = flats.hears_in(&routine, "It needs a balcony too.");
    assert!(of_routine.contains(&line), "{of_routine}");
    let bedrooms =
        json!({"text": "The flat needs three bedrooms", "quote": "we need three bedrooms"});
    let _: Value = cli.run_as(&routine, "bot memory save", bedrooms);
    flats
        .user(
            "bot_memory_set",
            json!({"text": "Vera starts school in August"}),
        )
        .unwrap();

    let told = flats.hears("What is new?");
    let bedrooms = format!(
        "2. The flat needs three bedrooms (the user said “we need three bedrooms” on {day})"
    );
    let vera = format!("3. Vera starts school in August (the user wrote this on {day})");
    assert!(told.contains(&format!("{bedrooms}\n{vera}\n")), "{told}");
    assert!(!told.contains(&line), "{told}");
    let again = flats.hears("And now?");
    assert!(!again.contains("memory"), "{again}");

    flats.user("bot_memory_remove", json!({"fact": 3})).unwrap();
    let removed = flats.hears("Forget the school.");
    assert!(removed.contains("\n3. Removed.\n"), "{removed}");

    flats.hears("/compact");
    let after = flats.hears("Where were we?");
    assert!(after.contains(&format!("{line}\n{bedrooms}\n")), "{after}");
    let settled = flats.hears("Good.");
    assert!(!settled.contains("memory"), "{settled}");

    let balcony = json!({"text": "The flat needs a balcony", "quote": "needs a balcony"});
    let saved: BotMemoryChangeResult = cli.run_as(&routine, "bot memory save", balcony);
    assert_eq!(saved.fact, 4);
}

#[test]
fn a_conversation_gets_the_newest_facts_of_a_long_memory_and_the_bot_finds_the_others() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    let (flats, _) = a_bot(&w, &app, &cli);
    flats.hears(RENT);
    let says = |fact: Value| flats.user("bot_memory_set", fact).unwrap();
    says(json!({"text": "The user bakes with brown sugar"}));
    says(json!({"text": "The user swims twice a week"}));
    let long = "x".repeat(400);
    for shelf in 1..=60 {
        says(json!({"text": format!("Shelf {shelf} holds {long}")}));
    }
    says(json!({"text": "The user swims in the sea", "fact": 2}));

    flats.hears("/compact");
    let told = flats.hears("Where were we?");
    assert!(told.contains("\n2. The user swims in the sea"), "{told}");
    assert!(told.contains("\n62. Shelf 60 holds"), "{told}");
    assert!(!told.contains("brown sugar"), "{told}");
    let given = told.matches(&long).count() + 1;
    assert!((30..60).contains(&given), "{given}");
    assert!(told.contains("holds 62 facts"), "{told}");
    assert!(told.contains(&format!("only the {given} ")), "{told}");
    assert_eq!(flats.shown().len(), 62);

    let search = |query: &str| -> BotMemorySearchResult {
        cli.run_as(&flats.chat, "bot memory search", json!({"query": query}))
    };
    let baking = search("cookies \"baking\" sugar*");
    assert!(baking.facts[0].starts_with("1. The user bakes with brown sugar (the user wrote this"));
    assert_eq!((baking.facts.len(), baking.matched), (1, 1));
    let shelves = search("shelf");
    assert_eq!((shelves.facts.len(), shelves.matched), (20, 60));
    assert!(search("piano").facts.is_empty() && search("?").facts.is_empty());

    let twice = json!({"text": "The most the user pays for sugar is 3 500", "quote": "The most I can pay is 3 500"});
    let similar = flats.changes("bot memory save", twice).similar.unwrap();
    assert!(similar[0].starts_with("1. The user bakes"), "{similar:?}");
    flats.user("bot_memory_remove", json!({"fact": 1})).unwrap();
    assert_eq!(search("brown sugar").matched, 1);
}

#[test]
fn only_a_bots_own_agent_changes_what_it_remembers() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    let (flats, _) = a_bot(&w, &app, &cli);
    let other = w.codex_chat(&app);
    let said = json!({"text": "The rent limit is 1", "quote": "1"});
    let refused = cli.refusal_as(&other, "bot memory save", said);
    assert_eq!(refused.code, "no_bot");
    let listed = w.attn(&["bot", "memory", "ls", "--bot", "Ledger"], "");
    assert_eq!(listed.stdout, "nothing remembered\n");
    assert!(flats.shown().is_empty());
}

#[test]
fn a_bot_remembers_what_the_user_answered_to_its_workers_question_and_not_what_the_worker_said() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    let (flats, _) = a_bot(&w, &app, &cli);
    let worker = cli.delegate(&flats.chat, CODEX, "chat", &w.path("shop"), "Find flats");
    let worker = worker.session_id.as_str();
    app.await_session(worker, |s| s.state == attn_protocol::SessionState::Idle);
    let markdown =
        ":::question rooms\nHow many rooms, two or three bedrooms?\n- [ ] Two\n- [ ] Three\n:::\n";
    let asked: Value = cli.run_as(
        worker,
        "ask",
        json!({"markdown": markdown, "base_dir": "/"}),
    );
    let ask = asked["id"].as_str().unwrap();
    w.await_chat_prompt("How many rooms, two or three bedrooms?");
    app.await_event("asks_updated", |now: &AsksUpdatedMessage| {
        now.asks.iter().any(|shown| shown.id == ask)
    });

    flats.answers(ask, "rooms", "Three, and a study if it costs nothing more");

    let fact = |quote: &str| json!({"text": "The flat needs three bedrooms", "quote": quote});
    let workers = fact("two or three bedrooms");
    let refused = cli.refusal_as(&flats.chat, "bot memory save", workers);
    assert_eq!(refused.code, "quote_not_found");
    let saved = flats.changes("bot memory save", fact("Three, and a study"));
    assert_eq!((saved.fact, saved.version), (1, 1));
}

#[test]
fn a_bot_remembers_what_the_user_answered_to_its_question_and_not_what_it_asked() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    let (flats, _) = a_bot(&w, &app, &cli);
    let markdown = ":::question area\nIs Solna the area to look in?\n- [ ] Yes\n- [ ] No\n:::\n";
    let asked: Value = cli.run_as(
        &flats.chat,
        "ask",
        json!({"markdown": markdown, "base_dir": "/"}),
    );
    flats.answers(
        asked["id"].as_str().unwrap(),
        "area",
        "Only near the school",
    );

    let fact = |quote: &str| json!({"text": "The flat is near the school", "quote": quote});
    let refused = cli.refusal_as(&flats.chat, "bot memory save", fact("Solna the area"));
    assert_eq!(refused.code, "quote_not_found");
    let saved = flats.changes("bot memory save", fact("near the school"));
    assert_eq!(saved.fact, 1);
}

#[test]
fn claude_code_keeps_no_hidden_notes_for_a_bot_or_for_its_workers_in_the_bots_folder() {
    const OFF: &str = "CLAUDE_CODE_DISABLE_AUTO_MEMORY";
    let mut w = World::new(&[CLAUDE, CODEX]);
    let (app, cli) = (w.app(), w.client());
    let [ledger, _] = a_bot_and_its_routine(&w, &app, &cli);
    app.set("new_chat_harness", CLAUDE);
    let bot: Value = cli.run("bot new", json!({"name": "Iris"}));
    let chat = bot["session_id"].as_str().unwrap();
    app.await_session(chat, |s| s.state == attn_protocol::SessionState::Idle);
    app.say_to_chat(chat, "hello Iris");
    assert_eq!(w.await_chat_turn("hello Iris").env(OFF), Some("1"));

    let other = w.claude_chat(&app, "");
    app.say_to_chat(&other, "hello there");
    assert_eq!(w.await_chat_turn("hello there").env(OFF), None);

    let shown: Value = cli.run("bot show", json!({"bot": "Ledger"}));
    let home = PathBuf::from(shown["folder"].as_str().unwrap());
    for (folder, off) in [(home, Some("1")), (w.path("shop"), None)] {
        cli.delegate(&ledger, CLAUDE, "terminal", &folder, "Count the flats");
        let run = w.next_launched();
        assert_eq!(run.env(OFF), off, "a worker in {folder:?}");
    }
}
