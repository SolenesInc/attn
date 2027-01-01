//! `ui.ask` in a module's screen: the ask it names drawn in place, with the one draft and the one
//! answer that the Asks panel has for it, and a chat's card for an ask with the answer in it.

use std::collections::BTreeMap;

use attn_protocol::{
    Ask, AskAnswerResultMessage, AskReadMessage, AsksUpdatedMessage, InitialStateMessage,
    ModuleScreen, ModuleSourceEvent, ProfileID,
};
use attn_testkit::{Daemon, Target, World, message};
use rune::Key;
use serde_json::{Value, json};

use super::asks::{
    ask, cache_store, checked, click, copied, disabled, has, name, open_sheet, picked, prose,
    question, recommending, replied, sent_answers, type_into, update_asks,
};
use super::bots::{the_bots_module, with_bots};
use super::chat_tile::{COMPOSER, chat_session, emit, focused, idle, press, start_with, timeline};
use super::copy_ids::takes_copied;
use super::terminal_ids::sessions_shown;

const CARD: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		return ui.col({ key = "choice" }, {
			ui.ask({ key = "choice.ask", ask = attn.subject().ask }),
		})
	end,
}
"#;

const LINE: &str = "Asked you: How early should I warn you?";
const ANSWER: &str = "3 days before";

fn helper(script: &str) -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "helper".into(),
        profile_id: ProfileID::new("work"),
        version: 1,
        files: BTreeMap::from([("choice.luau".to_owned(), script.to_owned())]),
        screens: vec![ModuleScreen {
            name: "choice".into(),
            place: attn_protocol::ModulePlace::Chat,
            script: Some("choice.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn warning() -> Ask {
    ask(
        "a-warn",
        "sess-chat",
        "Renewal warnings",
        1,
        vec![question(
            "q1",
            "one",
            "How early should I warn you?",
            &["A week before", ANSWER, "The day before"],
        )],
    )
}

fn answered() -> Ask {
    replied(warning(), vec![picked("q1", &[ANSWER])], None)
}

fn card_for(id: &str) -> Value {
    json!({"_tag": "card", "id": "card/k1", "entry": 2, "module": "helper", "screen": "choice",
           "subject": {"ask": id}, "text": LINE})
}

fn answer_row() -> Value {
    json!({"_tag": "user", "id": "u2", "entry": 3, "ask": "a-warn",
           "text": "The user answered \"How early should I warn you?\": 3 days before"})
}

fn part(id: &str, key: &str) -> String {
    format!("choice.ask/{id}.{key}")
}

fn pill(i: usize) -> String {
    part("a-warn", &format!("asks.q.q1.choice.{i}"))
}

/// A chat with `rows`, on a home that holds `asks` in its list and `kept` for who asks by id.
fn open_chat(asks: Vec<Ask>, kept: Vec<Ask>, rows: Value) -> World {
    open_chat_on(CARD, asks, kept, rows)
}

/// [`open_chat`] where `script` draws the cards.
fn open_chat_on(script: &str, asks: Vec<Ask>, kept: Vec<Ask>, rows: Value) -> World {
    let daemon = Daemon::scripted();
    daemon.on("ask_get", move |request| {
        let id = request["ask_id"].as_str().unwrap().to_owned();
        message(AskReadMessage {
            ask: kept.iter().find(|ask| ask.id == id).cloned(),
            ask_id: id,
            ..AskReadMessage::new()
        })
    });
    daemon.on("ask_answer", |request| {
        message(AskAnswerResultMessage {
            request_id: request["request_id"].as_str().unwrap().into(),
            ask_id: request["ask_id"].as_str().unwrap().into(),
            success: true,
            ..AskAnswerResultMessage::new()
        })
    });
    let mut world = start_with(
        daemon,
        chat_session(None),
        |mut state: InitialStateMessage| {
            state.asks = Some(asks);
            state
        },
    );
    world.open_desktop();
    world.daemon.emit(helper(script));
    world.settle();
    emit(&mut world, 1, true, timeline(rows, idle()));
    world
}

fn count(world: &World, words: &str) -> usize {
    (world.screen().descendants(Target::key("tile.c")).iter())
        .filter(|node| {
            node.key.as_deref() != Some("tile.c")
                && [&node.name, &node.value]
                    .into_iter()
                    .flatten()
                    .any(|said| said.contains(words))
        })
        .count()
}

fn says(world: &World, words: &str) -> bool {
    count(world, words) > 0
}

#[test]
fn a_module_draws_an_open_ask_by_its_id_with_the_draft_and_the_one_answer_the_asks_panel_has() {
    let id = "a-cache1";
    let mut world = open_chat(vec![cache_store()], vec![], json!([card_for(id)]));
    world.settle_until("the card draws the ask", |world| {
        has(world, &part(id, "asks.q.q1.choice.0"))
    });
    assert_ne!(
        focused(&world),
        Some(part(id, "asks.q.q1.choice.0")),
        "drawing an ask takes no keyboard"
    );
    assert!(disabled(&world, &part(id, "asks.send")));

    click(&mut world, &part(id, "asks.q.q1.choice.1"));
    click(&mut world, &part(id, "asks.q.q2.text.field"));
    world.gesture(|app| app.type_text("Back soon"));
    world.settle();
    open_sheet(&mut world);
    world.settle();
    assert!(
        checked(&world, "asks.q.q1.choice.1"),
        "the panel has the choice picked in the module's screen"
    );
    assert!(
        super::drawn_words(&world, "asks.ask").is_some_and(|words| words.contains("Back soon")),
        "the panel has the words written in the module's screen"
    );

    click(&mut world, "asks.q.q1.choice.0");
    type_into(&mut world, "asks.q.q2.text.field", " again");
    open_sheet(&mut world);
    world.settle();
    assert!(
        checked(&world, &part(id, "asks.q.q1.choice.0")),
        "the module's screen has the choice picked in the panel"
    );

    click(&mut world, &part(id, "asks.send"));
    world.settle();
    let sent = sent_answers(&world);
    assert_eq!(sent.len(), 1, "one ask has one answer: {sent:?}");
    assert_eq!(sent[0]["ask_id"], id);
    assert_eq!(sent[0]["answers"][0]["picked"], json!(["Postgres"]));
    assert_eq!(sent[0]["answers"][1]["text"], "Back soon again");

    update_asks(
        &mut world,
        vec![replied(
            cache_store(),
            vec![picked("q1", &["Postgres"])],
            None,
        )],
    );
    assert!(
        checked(&world, &part(id, "asks.q.q1.choice.0")) && !has(&world, &part(id, "asks.send")),
        "the answered ask shows its answer and takes no other"
    );
}

#[test]
fn a_press_on_a_choice_answers_a_short_question_once_and_the_card_then_shows_the_choice() {
    let mut world = open_chat(vec![warning()], vec![], json!([card_for("a-warn")]));
    world.settle_until("the card draws the question", |world| has(world, &pill(1)));
    assert_eq!(name(&world, &pill(1)), ANSWER);
    assert!(!has(&world, &part("a-warn", "asks.send")));

    world.gesture(|app| {
        app.click(Target::key(pill(1)));
        app.click(Target::key(pill(1)));
    });
    world.settle();
    let sent = sent_answers(&world);
    assert_eq!(sent.len(), 1, "pressed twice, answered once: {sent:?}");
    assert_eq!(sent[0]["ask_id"], "a-warn");
    assert_eq!(sent[0]["answers"][0]["picked"], json!([ANSWER]));

    click(&mut world, &pill(0));
    world.settle();
    assert_eq!(
        sent_answers(&world).len(),
        1,
        "an answer the home took is not answered again before the ask says so"
    );

    update_asks(&mut world, vec![answered()]);
    assert!(checked(&world, &pill(1)) && disabled(&world, &pill(1)));
    assert!(!checked(&world, &pill(0)) && disabled(&world, &pill(0)));
}

#[test]
fn a_short_question_shows_its_subject_only_where_it_says_more_than_the_question() {
    let mut same = warning();
    same.subject = "How early should I warn you?".into();
    let mut world = open_chat(vec![warning()], vec![], json!([card_for("a-warn")]));
    world.settle_until("the card draws the question", |world| has(world, &pill(1)));
    assert!(says(&world, "Renewal warnings") && says(&world, "How early should I warn you?"));

    let mut world = open_chat(vec![same], vec![], json!([card_for("a-warn")]));
    world.settle_until("the card draws the question", |world| has(world, &pill(1)));
    assert!(
        !has(&world, "asks.subject"),
        "a subject that repeats the question is left out"
    );
}

fn noted_warning() -> Ask {
    let mut ask = warning();
    let part = recommending(ask.parts.remove(0), ANSWER);
    ask.parts.push(part);
    let question = ask.parts[0].question.as_mut().unwrap();
    question.choices[0].description = Some("time to compare prices".into());
    question.choices[1].description = Some("time to cancel".into());
    ask
}

#[test]
fn a_question_with_notes_on_its_choices_shows_them_and_answers_with_one_press() {
    let shows_notes = |world: &World| {
        let choices = part("a-warn", "asks.q.q1.choices");
        let drawn = (world.runtime().elements().iter())
            .find_map(|e| e.key.clone().filter(|key| key.ends_with(&choices)));
        let words = drawn.and_then(|key| super::drawn_words(world, &key));
        words.is_some_and(|words| {
            ["time to compare prices", "time to cancel", "Recommended"]
                .iter()
                .all(|note| words.contains(note))
        })
    };
    let mut world = open_chat(vec![noted_warning()], vec![], json!([card_for("a-warn")]));
    world.settle_until("the card draws the question", |world| has(world, &pill(1)));
    assert!(shows_notes(&world));
    assert!(!has(&world, &part("a-warn", "asks.send")));

    let [x, y, w, h] = world.screen().bounds(Target::key(pill(1))).unwrap();
    let line = y + h / 3.0;
    let (from, to) = ((x + 14.0, line), (x + w - 4.0, line));
    world.gesture(|app| {
        app.drag_from(from, to);
        app.release(to);
    });
    world.settle();
    assert_eq!(copied(&mut world).as_deref(), Some(ANSWER));
    assert!(
        sent_answers(&world).is_empty(),
        "selecting a choice's words answers nothing"
    );

    world.gesture(|app| {
        app.click(Target::key(pill(1)));
        app.click(Target::key(pill(1)));
    });
    world.settle();
    let sent = sent_answers(&world);
    assert_eq!(sent.len(), 1, "pressed twice, answered once: {sent:?}");
    assert_eq!(sent[0]["answers"][0]["picked"], json!([ANSWER]));

    let answered = replied(noted_warning(), vec![picked("q1", &[ANSWER])], None);
    update_asks(&mut world, vec![answered.clone()]);
    assert!(checked(&world, &pill(1)) && !checked(&world, &pill(0)));
    assert!(shows_notes(&world));

    let mut restarted = open_chat(vec![answered], vec![], json!([card_for("a-warn")]));
    restarted.settle_until("the card draws the answer", |world| has(world, &pill(1)));
    assert!(checked(&restarted, &pill(1)) && !has(&restarted, &part("a-warn", "asks.send")));
    assert!(shows_notes(&restarted));
}

#[test]
fn a_question_whose_body_has_more_to_read_or_answer_draws_whole_with_send() {
    let id = "a-cache1";
    let mut world = open_chat(vec![cache_store()], vec![], json!([card_for(id)]));
    world.settle_until("the card draws the ask", |world| {
        has(world, &part(id, "asks.send"))
    });
    click(&mut world, &part(id, "asks.q.q1.choice.0"));
    world.settle();
    assert!(
        sent_answers(&world).is_empty(),
        "with more to answer a choice waits for Send"
    );
}

#[test]
fn a_chat_shows_the_answer_in_the_card_of_its_ask_and_as_a_message_where_no_card_draws_it() {
    let rows = json!([card_for("a-warn"), answer_row(),
        {"_tag": "assistant", "id": "a4", "entry": 4, "text": "Three subscriptions renew."}]);
    let mut world = open_chat(vec![answered()], vec![], rows);
    world.settle_until("the card draws the answer", |world| has(world, &pill(1)));
    assert!(checked(&world, &pill(1)));
    assert!(
        !says(&world, "The user answered"),
        "the card shows the answer, so no message repeats it"
    );
    assert!(says(&world, "Three subscriptions renew."));

    world.daemon.emit(attn_protocol::ModuleRemovedEvent {
        module: "helper".into(),
        profile_id: ProfileID::new("work"),
        ..attn_protocol::ModuleRemovedEvent::new()
    });
    world.settle_until(
        "a card at its text line leaves the answer as a message",
        |world| says(world, LINE) && says(world, "The user answered"),
    );
}

#[test]
fn a_bots_reaction_to_an_answer_shows_on_the_card_of_its_ask() {
    let rows = |answer: Value| timeline(json!([card_for("a-warn"), answer]), idle());
    let mut world = open_chat(
        vec![answered()],
        vec![],
        json!([card_for("a-warn"), answer_row()]),
    );
    world.settle_until("the card draws the answer", |world| has(world, &pill(1)));
    assert!(!says(&world, "👍"));

    let mut answer = answer_row();
    answer["reaction"] = json!("👍");
    emit(&mut world, 2, true, rows(answer));
    world.settle_until("the reaction shows", |world| says(world, "👍"));
    assert!(checked(&world, &pill(1)) && !says(&world, "The user answered"));
}

#[test]
fn a_chat_with_no_card_for_an_ask_shows_its_answer_as_a_message() {
    let mut world = open_chat(vec![answered()], vec![], json!([answer_row()]));
    world.settle();
    assert!(says(&world, "The user answered"));
}

#[test]
fn a_card_whose_screen_does_not_draw_its_ask_leaves_the_answer_as_a_message() {
    let silent = r#"
local ui = require("@rune/ui")
return { render = function() return ui.text("Thanks", { key = "thanks" }) end }
"#;
    let rows = || json!([card_for("a-warn"), answer_row()]);
    let mut world = open_chat_on(silent, vec![answered()], vec![], rows());
    world.settle();
    assert!(
        says(&world, "Thanks") && says(&world, "The user answered"),
        "a screen that never drew the ask"
    );

    let mut world = open_chat(vec![answered()], vec![], rows());
    world.settle_until("the card draws the answer", |world| has(world, &pill(1)));
    world.daemon.emit(ModuleSourceEvent {
        version: 2,
        ..helper(silent)
    });
    world.settle_until("a screen that no longer draws the ask", |world| {
        says(world, "Thanks") && says(world, "The user answered")
    });
}

#[test]
fn words_typed_in_the_panel_right_after_the_card_join_the_words_typed_in_the_card() {
    let id = "a-cache1";
    let field = "asks.q.q2.text.field";
    let mut world = open_chat(vec![cache_store()], vec![], json!([card_for(id)]));
    world.settle_until("the card draws the ask", |world| {
        has(world, &part(id, field))
    });
    click(&mut world, &part(id, field));
    world.gesture(|app| app.type_text("Back"));
    world.settle();
    open_sheet(&mut world);
    world.settle();
    assert_eq!(
        focused(&world).as_deref(),
        Some(field),
        "the panel opens on the field the person was typing in"
    );
    world.gesture(|app| app.type_text(" soon"));
    world.settle();
    world.gesture(|app| app.type_text(" again"));
    world.settle();
    assert!(
        super::drawn_words(&world, "asks.ask").is_some_and(|w| w.contains("Back soon again")),
        "{:?}",
        super::drawn_words(&world, "asks.ask")
    );
}

#[test]
fn a_withdrawn_ask_takes_its_card_back_to_its_text_line_at_once_and_after_a_restart() {
    let mut world = open_chat(vec![warning()], vec![], json!([card_for("a-warn")]));
    world.settle_until("the card draws the question", |world| has(world, &pill(1)));
    assert!(!says(&world, LINE));

    world.deliver_one_frame(AsksUpdatedMessage {
        profile_id: ProfileID::new("work"),
        asks: vec![],
        ..AsksUpdatedMessage::new()
    });
    assert!(
        says(&world, LINE) && !has(&world, &pill(1)),
        "the card goes back to its text line with no empty card between"
    );
    world.settle();
    assert_eq!(world.daemon.sent_of("ask_get")[0]["ask_id"], "a-warn");
    assert!(says(&world, LINE) && !has(&world, &pill(1)));

    let mut restarted = open_chat(vec![], vec![], json!([card_for("a-warn")]));
    restarted.settle();
    assert_eq!(restarted.daemon.sent_of("ask_get").len(), 1);
    assert!(says(&restarted, LINE) && !has(&restarted, &pill(1)));
}

#[test]
fn an_answered_ask_that_left_the_list_still_shows_its_answer_in_its_card() {
    let rows = json!([card_for("a-warn"), answer_row()]);
    let mut world = open_chat(vec![], vec![answered()], rows);
    world.settle_until("the card reads the ask by its id", |world| {
        has(world, &pill(1)) && checked(world, &pill(1))
    });
    assert!(!says(&world, "The user answered") && !says(&world, LINE));
    assert_eq!(world.daemon.sent_of("ask_get").len(), 1);

    world.settle();
    let at_rest = (world.runtime().stats.commits, world.runtime().paint_count());
    world.settle();
    assert_eq!(
        (world.runtime().stats.commits, world.runtime().paint_count()),
        at_rest,
        "an ask in a card draws nothing while idle"
    );
}

#[test]
fn an_answered_ask_draws_only_in_the_screen_whose_subject_names_it() {
    let named = |id: &str| {
        format!(
            r#"
local ui = require("@rune/ui")
return {{
	render = function()
		return ui.col({{}}, {{
			ui.text("Drawn", {{ key = "drawn" }}),
			ui.ask({{ key = "choice.ask", ask = "{id}" }}),
		}})
	end,
}}
"#
        )
    };
    let mut world = open_chat(
        vec![warning(), cache_store()],
        vec![],
        json!([card_for("a-cache1")]),
    );
    world.daemon.emit(ModuleSourceEvent {
        version: 2,
        ..helper(&named("a-warn"))
    });
    world.settle_until("any screen draws an open ask", |world| has(world, &pill(1)));
    update_asks(&mut world, vec![answered(), cache_store()]);
    assert!(
        has(&world, "drawn") && !has(&world, &pill(1)),
        "a screen not opened for the ask draws nothing once it is answered"
    );
}

#[test]
fn escape_from_an_ask_in_a_card_gives_the_composer_the_keyboard() {
    let id = "a-cache1";
    let mut world = open_chat(vec![cache_store()], vec![], json!([card_for(id)]));
    let field = part(id, "asks.q.q2.text.field");
    world.settle_until("the card draws the ask", |world| has(world, &field));
    click(&mut world, &field);
    world.settle();
    press(&mut world, Key::Escape);
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
}

#[test]
fn a_link_in_a_chats_card_opens_where_a_link_of_that_chat_does_while_the_asks_are_closed() {
    let words = "[the plan](/far/plan.md) and [the agent](attn://session/sess-chat)";
    let mut linking = ask("a-links", "sess-chat", "Links", 1, vec![prose(words)]);
    linking.base_dir = "/far".into();
    let mut world = open_chat(vec![linking], vec![], json!([card_for("a-links")]));
    world.settle_until("the card draws the ask", |world| has(world, "/far/plan.md"));
    click(&mut world, COMPOSER);

    click(&mut world, "/far/plan.md");
    world.settle();
    assert_eq!(world.daemon.sent_of("open_markdown").len(), 1);
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
    click(&mut world, "attn://session/sess-chat");
    world.settle();
    assert_eq!(sessions_shown(&world), ["sess-chat"]);

    open_sheet(&mut world);
    assert!(has(&world, "asks.ask") && !has(&world, "asks.panel"));
}

const SEED: &str = "s-cache1";
const TO_SEED: &str = "attn-seed:s-cache1";

fn names_a_seed(mut state: InitialStateMessage) -> InitialStateMessage {
    let settings = state.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "true".into());
    state.seeds = Some(vec![super::garden::seed(SEED, "Cache store migration")]);
    state
}

#[test]
fn an_id_in_the_answered_choices_of_a_card_copies() {
    let choices = [&format!("Ship {SEED}"), "Wait"];
    let asked = ask(
        "a-id",
        "sess-chat",
        "Next",
        1,
        vec![question("q1", "one", "Next?", &choices)],
    );
    let answered = replied(asked, vec![picked("q1", &[choices[1]])], None);
    let mut world = start_with(Daemon::scripted(), chat_session(None), |mut state| {
        state.asks = Some(vec![answered]);
        names_a_seed(state)
    });
    world.open_desktop();
    world.daemon.emit(helper(CARD));
    emit(
        &mut world,
        1,
        true,
        timeline(json!([card_for("a-id")]), idle()),
    );
    world.settle_until("the card draws the ask", |world| has(world, TO_SEED));
    let choice = part("a-id", "asks.q.q1.choice.0");
    assert!(disabled(&world, &choice) && !checked(&world, &choice));
    click(&mut world, TO_SEED);
    assert_eq!(takes_copied(&mut world).as_deref(), Some(SEED));
}

#[test]
fn an_id_in_an_ask_that_the_sidebar_draws_opens_and_is_not_copied() {
    let script = CARD.replace("attn.subject().ask", "\"a-id\"");
    let asked = ask(
        "a-id",
        "sess-chat",
        "Next",
        1,
        vec![prose(&format!("Ship {SEED}?"))],
    );
    let mut world = start_with(Daemon::scripted(), chat_session(None), |mut state| {
        state.asks = Some(vec![asked]);
        let mut state = names_a_seed(state);
        let settings = state.settings.get_or_insert_with(BTreeMap::new);
        settings.insert("sidebar.screen".into(), "helper/choice".into());
        settings.insert("queue_mode_enabled".into(), "true".into());
        state
    });
    let mut module = helper(&script);
    module.screens[0].place = attn_protocol::ModulePlace::Sidebar;
    world.daemon.emit(module);
    world.settle_until("the sidebar draws the ask", |world| has(world, TO_SEED));
    click(&mut world, TO_SEED);
    assert_eq!(takes_copied(&mut world), None);
    assert_eq!(super::markdown_ids::opened_seeds(&world), [SEED]);
}

#[test]
fn a_bots_question_card_answers_with_one_press_and_shows_the_choice_in_place_of_a_message() {
    let daemon = Daemon::scripted();
    daemon.on("ask_answer", |request| {
        message(AskAnswerResultMessage {
            request_id: request["request_id"].as_str().unwrap().into(),
            ask_id: request["ask_id"].as_str().unwrap().into(),
            success: true,
            ..AskAnswerResultMessage::new()
        })
    });
    let mut world = start_with(daemon, chat_session(None), |mut state| {
        state.asks = Some(vec![warning()]);
        with_bots(state, true)
    });
    world.open_desktop();
    world.daemon.emit(the_bots_module());
    world.settle();
    let card = json!({"_tag": "card", "id": "card/k1", "entry": 2, "module": "bots",
        "screen": "question", "subject": {"ask": "a-warn"}, "text": LINE});
    emit(&mut world, 1, true, timeline(json!([card]), idle()));
    let choice = "question.ask/a-warn.asks.q.q1.choice.1";
    world.settle_until("the bot's card draws its question", |world| {
        has(world, choice) && !says(world, LINE)
    });
    click(&mut world, choice);
    world.settle();
    assert_eq!(sent_answers(&world).len(), 1);

    update_asks(&mut world, vec![answered()]);
    emit(
        &mut world,
        2,
        true,
        timeline(json!([card, answer_row()]), idle()),
    );
    assert!(checked(&world, choice) && !says(&world, "The user answered"));
}
