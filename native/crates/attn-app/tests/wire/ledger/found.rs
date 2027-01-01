use std::collections::BTreeMap;
use std::time::Duration;

use attn_app::Action;
use attn_protocol::{
    ConversationReadResultMessage, ConversationSearchResultMessage, KeptConversation,
    KeptConversationForgetResult, KeptConversationForgetResultEvent, KeptConversationListResult,
    KeptConversationListResultEvent, KeptConversationRow, KeptConversationSeed, SaidConversation,
    SaidMessage, SessionID, SessionLedgerEntry, SessionSearchResult, TextMark,
};
use attn_testkit::{Daemon, Request, Target, World, message};
use rune::{Key, KeyEvent, Mods};

use super::{
    click, closed, closed_docs, desktop, entry, has, hold, ledger_daemon, live_api, name, open,
    pane, plain, rows, selected, session, shown_session, state, text_in, type_query,
};

const PAUSE: Duration = Duration::from_millis(120);

fn searching_daemon(on: bool) -> Daemon {
    let mut initial = state(
        vec![session("api", "waiting_input")],
        vec![desktop("d1", "a", "One", vec![pane("d1", "p1", "api")])],
    );
    let setting = ("conversation_search_enabled".to_owned(), on.to_string());
    initial.settings = Some(BTreeMap::from([setting]));
    let daemon = ledger_daemon(initial, vec![live_api(), closed_docs()]);
    daemon.on("conversation_search", |r| match r["query"].as_str() {
        Some("lantern") => found(
            r,
            vec![
                conversation(closed_lamp(), 2, 1),
                conversation(live_api(), 1, 0),
            ],
        ),
        Some("broken") => message(ConversationSearchResultMessage {
            request_id: id_of(r),
            error: Some("the store is busy".into()),
            ..ConversationSearchResultMessage::new()
        }),
        _ => found(r, vec![]),
    });
    daemon.on("conversation_read", |r| {
        let messages = match r["session_id"].as_str() {
            Some("lamp") => lamp_messages(),
            _ => vec![said(0, "assistant", "One lantern is left.")],
        };
        message(ConversationReadResultMessage {
            request_id: id_of(r),
            success: true,
            messages,
            ..ConversationReadResultMessage::new()
        })
    });
    daemon
}

fn world() -> World {
    World::start(searching_daemon(true))
}

fn id_of(request: &Request) -> String {
    request["request_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn closed_lamp() -> SessionLedgerEntry {
    closed(entry("lamp", "Harbor lights", 600), "user")
}

fn lamp_messages() -> Vec<SaidMessage> {
    let filler = (2..40).map(|at| said(at, "assistant", "Still looking at the harbor."));
    [
        said(0, "user", "Which lantern should the pier use?"),
        said(
            1,
            "final",
            "The brass lantern, because salt does not harm it.",
        ),
    ]
    .into_iter()
    .chain(filler)
    .chain([said(40, "user", "Order a second lantern.")])
    .collect()
}

fn said(at: usize, who: &str, text: &str) -> SaidMessage {
    let marks = text.match_indices("lantern").map(|(start, word)| TextMark {
        start: start as i64,
        end: (start + word.len()) as i64,
    });
    SaidMessage {
        who: who.into(),
        at: super::ago(600 - at as i64),
        cursor: format!("m{at}"),
        marks: marks.collect(),
        text: text.into(),
    }
}

fn conversation(session: SessionLedgerEntry, matches: i64, best: usize) -> SaidConversation {
    let best = match session.id.as_str() {
        "lamp" => lamp_messages().remove(best),
        _ => said(0, "assistant", "One lantern is left."),
    };
    SaidConversation {
        opening: best.text.clone(),
        best,
        matches,
        session,
    }
}

fn found(request: &Request, conversations: Vec<SaidConversation>) -> serde_json::Value {
    message(ConversationSearchResultMessage {
        request_id: id_of(request),
        success: true,
        result: Some(SessionSearchResult {
            total_conversations: conversations.len() as i64,
            total_messages: conversations.iter().map(|c| c.matches).sum(),
            conversations,
            has_every_word: true,
        }),
        ..ConversationSearchResultMessage::new()
    })
}

fn search(world: &mut World, query: &str) {
    open(world);
    type_query(world, query);
    world.advance(PAUSE);
}

fn searches(world: &World) -> Vec<String> {
    let sent = world.daemon.sent_of("conversation_search");
    sent.iter()
        .map(|r| r["query"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn said_rows(world: &World) -> Vec<String> {
    let nodes = world.screen().descendants(Target::key("ledger.list"));
    nodes
        .into_iter()
        .filter_map(|n| Some(n.key?.strip_prefix("ledger.row.said.")?.to_owned()))
        .filter(|key| !key.contains('.'))
        .collect()
}

fn enter(world: &mut World, mods: Mods) {
    let key = Key::Enter;
    world.gesture(|app| app.key(KeyEvent { key, mods }));
}

fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

fn command() -> Mods {
    Mods {
        cmd: true,
        logo: attn_testkit::mac(),
        ctrl: !attn_testkit::mac(),
        ..Mods::default()
    }
}

/// Whether the window is idle once the keyboard leaves the field, whose caret blinks, for `row`.
fn draws_nothing_beside(world: &mut World, row: &str) -> bool {
    click(world, row);
    world.advance(Duration::from_millis(150));
    world.comes_to_rest()
}

fn place(world: &World) -> String {
    name(world, "ledger.reader.place")
}

fn in_view(world: &World, key: &str) -> bool {
    let reader = world.screen().bounds(Target::key("ledger.reader"));
    let shown = world.screen().bounds(Target::key(key));
    let (Some(reader), Some(shown)) = (reader, shown) else {
        return false;
    };
    shown[1] >= reader[1] - 1.0 && shown[1] + shown[3] <= reader[1] + reader[3] + 1.0
}

#[test]
fn words_are_searched_once_typing_rests_and_enter_walks_the_matches_of_every_conversation() {
    let mut world = world();
    open(&mut world);
    type_query(&mut world, "lantern");
    world.advance(Duration::from_millis(100));
    assert!(searches(&world).is_empty());
    world.advance(Duration::from_millis(20));
    assert_eq!(searches(&world), ["lantern"]);

    assert_eq!(said_rows(&world), ["lamp", "api"]);
    assert_eq!(
        name(&world, "ledger.said.count"),
        "2 conversations, 3 messages"
    );
    assert_eq!(name(&world, "ledger.counts"), "0 by name");
    assert!(text_in(&world, "ledger.row.said.lamp").contains("The brass lantern"));
    assert_eq!(selected(&world).as_deref(), Some("said.lamp"));
    assert_eq!(place(&world), "2 of 3");
    assert!(in_view(&world, "ledger.reader.message.1"));

    enter(&mut world, Mods::default());
    assert_eq!(place(&world), "3 of 3");
    assert!(in_view(&world, "ledger.reader.message.40"));
    enter(&mut world, shift());
    enter(&mut world, shift());
    assert_eq!(place(&world), "1 of 3");
    assert!(in_view(&world, "ledger.reader.message.0"));
    enter(&mut world, Mods::default());
    enter(&mut world, Mods::default());
    enter(&mut world, Mods::default());

    assert_eq!(selected(&world).as_deref(), Some("said.api"));
    assert_eq!(place(&world), "1 of 1");
    assert_eq!(world.daemon.sent_of("conversation_read").len(), 2);
    assert!(draws_nothing_beside(&mut world, "ledger.row.said.api"));
}

#[test]
fn a_found_conversation_of_a_closed_session_is_read_without_reopening_and_resumed_by_its_key() {
    let mut world = world();
    search(&mut world, "lantern");
    click(&mut world, "ledger.row.said.lamp");
    assert!(text_in(&world, "ledger.reader").contains("Which lantern should the pier use?"));
    assert!(world.daemon.sent_of("session_reopen").is_empty());
    assert!(shown_session(&world).is_empty());

    let reopened = hold(&world, "session_reopen");
    enter(&mut world, command());
    let asked = reopened.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["session_id"], "lamp");
}

#[test]
fn an_answer_to_older_words_is_ignored_and_a_slow_search_says_so_until_its_answer_comes() {
    let mut world = world();
    let held = hold(&world, "conversation_search");
    search(&mut world, "lan");
    type_query(&mut world, "tern");
    assert!(!has(&world, "ledger.said.searching"));
    let older = held.lock().unwrap()[0].clone();
    let answer = found(&older, vec![conversation(live_api(), 1, 0)]);
    world.daemon.reply_to(&older, answer);
    world.settle();
    assert!(said_rows(&world).is_empty());

    world.advance(PAUSE);
    assert!(has(&world, "ledger.said.searching"));
    assert_eq!(searches(&world), ["lan", "lantern"]);
    let newer = held.lock().unwrap()[1].clone();

    let answer = found(&newer, vec![conversation(closed_lamp(), 2, 1)]);
    world.daemon.reply_to(&newer, answer);
    world.settle();
    assert_eq!(said_rows(&world), ["lamp"]);
    assert!(!has(&world, "ledger.said.searching"));
    assert!(draws_nothing_beside(&mut world, "ledger.row.said.lamp"));
}

#[test]
fn a_conversation_read_again_for_other_words_shows_what_the_new_answer_marks() {
    let mut world = world();
    world.daemon.on("conversation_search", |r| {
        found(r, vec![conversation(closed_lamp(), 3, 0)])
    });
    search(&mut world, "lantern");
    let held = hold(&world, "conversation_read");
    type_query(&mut world, " oil");
    world.advance(PAUSE);
    assert!(text_in(&world, "ledger.reader").contains("Which lantern should the pier use?"));

    let asked = held.lock().unwrap().pop().unwrap();
    assert_eq!(asked["query"], "lantern oil");
    let answer = ConversationReadResultMessage {
        request_id: id_of(&asked),
        success: true,
        messages: vec![said(0, "user", "How much oil does a lantern burn?")],
        ..ConversationReadResultMessage::new()
    };
    world.daemon.reply_to(&asked, message(answer));
    world.settle();
    assert_eq!(place(&world), "1 of 1");
    let shown = text_in(&world, "ledger.reader");
    assert!(shown.contains("How much oil does a lantern burn?"));
}

#[test]
fn words_nobody_said_and_a_failed_search_both_say_so_and_leave_the_names() {
    let mut world = world();
    search(&mut world, "docs");
    assert!(has(&world, "ledger.said.none"));
    assert_eq!(rows(&world), ["docs"]);
    assert_eq!(name(&world, "ledger.counts"), "1 by name  ·  1 closed");

    plain(&mut world, Key::Escape);
    type_query(&mut world, "broken");
    world.advance(PAUSE);
    assert!(name(&world, "ledger.said.failed").contains("the store is busy"));
    assert!(!has(&world, "ledger.said.none"));
    assert!(has(&world, "ledger.list"));
}

#[test]
fn the_filters_of_sessions_narrow_the_search_for_messages_too() {
    let mut world = world();
    open(&mut world);
    click(&mut world, "ledger.scope.closed");
    type_query(&mut world, "repo:attn dir:~/boats 7d \"brass lantern\"");
    world.advance(PAUSE);

    let sent = world.daemon.sent_of("conversation_search").pop().unwrap();
    assert_eq!(sent["query"], "\"brass lantern\"");
    assert_eq!(sent["scope"], "closed");
    assert_eq!(sent["repository"], "/Users/victor/projects/attn");
    assert_eq!(sent["directory"], "~/boats");
    assert!(sent["since"].is_string());
    assert!(sent.get("until").is_none());
}

#[test]
fn another_part_of_attn_opens_sessions_on_a_query_and_a_chosen_conversation() {
    let mut world = world();
    world.gesture(|app| {
        app.update(|state, tx| {
            let action = Action::SearchSessions {
                query: "lantern".into(),
                conversation: Some(SessionID::new("api")),
            };
            attn_app::dispatch(state, action, tx);
        })
    });
    world.advance(PAUSE);
    assert_eq!(super::query_text(&world), "lantern");
    assert_eq!(selected(&world).as_deref(), Some("said.api"));
    assert!(text_in(&world, "ledger.reader").contains("One lantern is left."));
}

fn kept(seeds: Vec<KeptConversationSeed>) -> KeptConversationRow {
    KeptConversationRow {
        agent: "claude".into(),
        resume_id: "lamp-claude".into(),
        title: "Harbor lights".into(),
        session_ids: vec![SessionID::new("lamp")],
        kept: Some(KeptConversation::default()),
        seeds,
        ..KeptConversationRow::default()
    }
}

fn answer_forgets(world: &World, seeds: Vec<KeptConversationSeed>, error: Option<&'static str>) {
    world.daemon.on("kept_conversation_list", move |r| {
        message(KeptConversationListResultEvent {
            request_id: Some(id_of(r)),
            success: true,
            kept_conversation_list_result: Some(KeptConversationListResult {
                rows: vec![kept(seeds.clone())],
                ..KeptConversationListResult::default()
            }),
            ..KeptConversationListResultEvent::new()
        })
    });
    world.daemon.on("kept_conversation_forget", move |r| {
        message(KeptConversationForgetResultEvent {
            request_id: Some(id_of(r)),
            success: error.is_none(),
            error: error.map(Into::into),
            kept_conversation_forget_result: error.is_none().then(|| {
                KeptConversationForgetResult {
                    deleted_messages: Some(41),
                    ..KeptConversationForgetResult::default()
                }
            }),
            ..KeptConversationForgetResultEvent::new()
        })
    });
}

fn ask_to_forget(world: &mut World) {
    click(world, "ledger.row.said.lamp.more");
    let screen = world.screen();
    let forget = screen.get(Target::role("menu-item").name("Forget…"));
    click(world, &forget.key.unwrap());
}

#[test]
fn forgetting_a_found_conversation_asks_first_and_then_says_what_was_deleted() {
    let mut world = world();
    answer_forgets(&world, vec![], None);
    search(&mut world, "lantern");
    ask_to_forget(&mut world);
    assert!(text_in(&world, "ledger.inspector").contains("Claude"));
    plain(&mut world, Key::Escape);
    assert!(!has(&world, "ledger.reader.forget"));
    assert!(world.daemon.sent_of("kept_conversation_forget").is_empty());

    ask_to_forget(&mut world);
    click(&mut world, "ledger.reader.forget.now");
    let sent = world.daemon.sent_of("kept_conversation_forget");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["session_id"], "session:lamp");
    assert!(name(&world, "ledger.told").contains("41 saved messages"));
    assert_eq!(searches(&world), ["lantern", "lantern"]);
}

#[test]
fn a_forget_that_an_open_seed_refuses_says_that_the_messages_went_and_the_copy_stays() {
    let mut world = world();
    let seed = KeptConversationSeed {
        id: "s-pier00".into(),
        title: "Light the pier".into(),
        ..KeptConversationSeed::default()
    };
    let refusal = "deleted 41 saved messages. s-pier00 keeps the copy";
    answer_forgets(&world, vec![seed], Some(refusal));
    search(&mut world, "lantern");
    ask_to_forget(&mut world);
    assert!(text_in(&world, "ledger.inspector").contains("seed"));
    click(&mut world, "ledger.reader.forget.now");
    assert_eq!(name(&world, "ledger.told"), refusal);
}

#[test]
fn with_search_off_words_only_filter_the_names() {
    let mut world = World::start(searching_daemon(false));
    search(&mut world, "docs");
    world.advance(Duration::from_secs(1));
    assert!(searches(&world).is_empty());
    assert_eq!(rows(&world), ["docs"]);
    assert!(!has(&world, "ledger.said"));
    assert_eq!(
        name(&world, "ledger.counts"),
        "1 session  ·  1 closed  ·  1 hidden by the query"
    );
    let reopened = hold(&world, "session_reopen");
    enter(&mut world, Mods::default());
    assert!(reopened.lock().unwrap().is_empty());
}
