#![expect(
    clippy::disallowed_methods,
    reason = "test code reads the logs and the data folder directly"
)]

use std::fs;
use std::time::Duration;

use attn_protocol::{
    ConversationReadMessage, ConversationReadResultMessage, ConversationScope,
    ConversationSearchMessage, ConversationSearchResultMessage, HomeMoveMessage,
    HomeMoveResultMessage, KeptConversationForgetMessage, KeptConversationForgetResult, Profile,
    ProfileActionResultMessage, ProfileCreateMessage, ProfileDeleteMessage, ProfileID,
    ProfileSelectMessage, SaidConversation, SaidMessage, SessionClosedMessage, SessionID,
    SessionSearchResult,
};
use attn_testworld::{App, CLAUDE, CODEX, World, git_repository};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::home_move_wrap_up::install_move_check_shims;
use crate::mcp::{mcp_endpoint, mcp_script_response};
use crate::session_messages::{
    PASSWORD, PRINTED, Place, SETTING, SUMMED_UP, Shown, Stage, analytics, bus_status, marked,
};

const HOUR: Duration = Duration::from_secs(60 * 60);

fn search(world: &World, query: &str) -> SessionSearchResult {
    let args = json!({"query": query});
    world.client().run("session search", args)
}

/// Each conversation with how many of its messages match.
fn found(world: &World, query: &str) -> Vec<(String, i64)> {
    let result = search(world, query);
    let counted = |of: &SaidConversation| (of.session.id.to_string(), of.matches);
    result.conversations.iter().map(counted).collect()
}

fn forget(world: &World, id: &str) -> Result<KeptConversationForgetResult, String> {
    let answer = world.client().answer(&KeptConversationForgetMessage {
        session_id: id.into(),
        ..KeptConversationForgetMessage::new()
    });
    match answer.error {
        Some(err) => Err(err),
        None => Ok(answer.kept_conversation_forget_result.unwrap()),
    }
}

fn forget_from_the_app(app: &App, id: &str) -> Value {
    let asked = KeptConversationForgetMessage {
        session_id: id.into(),
        request_id: Some(format!("forget-{id}")),
        ..KeptConversationForgetMessage::new()
    };
    let answers = |answer: &Value| answer["request_id"] == format!("forget-{id}");
    app.request(&asked, "kept_conversation_forget_result", answers)
}

fn search_from_the_app(
    app: &App,
    query: &str,
    with: impl FnOnce(&mut ConversationSearchMessage),
) -> ConversationSearchResultMessage {
    let mut asked = ConversationSearchMessage {
        request_id: Uuid::new_v4().to_string(),
        query: query.into(),
        scope: ConversationScope::All,
        limit: 60,
        ..ConversationSearchMessage::new()
    };
    with(&mut asked);
    app.request(
        &asked,
        "conversation_search_result",
        |r: &ConversationSearchResultMessage| r.request_id == asked.request_id,
    )
}

fn read_from_the_app(
    app: &App,
    session: &str,
    query: Option<&str>,
) -> ConversationReadResultMessage {
    let asked = ConversationReadMessage {
        request_id: Uuid::new_v4().to_string(),
        session_id: SessionID::new(session),
        query: query.map(String::from),
        ..ConversationReadMessage::new()
    };
    app.request(
        &asked,
        "conversation_read_result",
        |r: &ConversationReadResultMessage| r.request_id == asked.request_id,
    )
}

fn is_closed(of: &SaidConversation) -> bool {
    of.session.closed_at.is_some()
}

#[test]
fn what_a_closed_conversation_said_is_found_once_while_it_stays_closed() {
    for place in [Place::Home, Place::Outpost] {
        for (shown, harness) in [
            (Shown::Chat, CLAUDE),
            (Shown::Chat, CODEX),
            (Shown::Terminal, CLAUDE),
            (Shown::Terminal, CODEX),
        ] {
            let stage = Stage::new(place, shown, harness);
            stage.turn("marzipan recipe");
            stage.turn("other things");
            stage.close_until_the_last_read();
            stage.settle();
            for query in ["marzipan recipe", "the RECIPES", "\"marzipan recipe\""] {
                let result = search(&stage.home, query);
                let [conversation] = &result.conversations[..] else {
                    panic!("{query} in {place:?}, {shown:?}, {harness}: {result:?}");
                };
                assert_eq!(conversation.session.id.as_str(), stage.session);
                assert_eq!((conversation.matches, result.total_messages), (2, 2));
                assert_eq!(conversation.best.who, "user");
                assert_eq!(conversation.best.text, "marzipan recipe");
                assert!(result.has_every_word && is_closed(conversation));
            }
            assert_eq!(found(&stage.home, "\"recipe marzipan\""), []);
        }
    }
}

#[test]
fn a_restart_between_two_saves_loses_and_repeats_nothing() {
    for (shown, harness) in [(Shown::Chat, CLAUDE), (Shown::Terminal, CLAUDE)] {
        let mut stage = Stage::new(Place::Home, shown, harness);
        stage.turn("marzipan one");
        let (words, held) = stage.ask_held();
        stage.home.kill();
        stage.let_go(held);
        stage.home.start_into_crash("conversation-search-saved");
        stage.start();
        if shown == Shown::Chat {
            stage.await_answer(&words);
        }
        stage.settle();
        let session = stage.session.clone();
        assert_eq!(found(&stage.home, "two"), [(session.clone(), 2)]);
        assert_eq!(found(&stage.home, "marzipan"), [(session, 2)]);
    }
}

#[test]
fn a_result_has_the_best_message_and_says_when_none_has_every_word() {
    let stage = Stage::new(Place::Home, Shown::Terminal, CLAUDE);
    stage.turn("marzipan");
    stage.claude_writes(
        "assistant",
        json!([{"type": "text", "text": "nougat comes first"}]),
        false,
    );
    stage.claude_writes(
        "assistant",
        json!([{"type": "text", "text": "nougat comes last"}]),
        false,
    );
    stage.close();

    let result = search(&stage.home, "What nougat did you choose?");
    assert!(result.has_every_word);
    let best = &result.conversations[0].best;
    assert_eq!((&*best.who, &*best.text), ("final", "nougat comes last"));
    let marks: Vec<_> = best.marks.iter().map(|m| (m.start, m.end)).collect();
    assert_eq!(marks, [(0, 6)]);

    let result = search(&stage.home, "nougat first brittle");
    assert!(!result.has_every_word);
    assert_eq!(result.total_messages, 1);
    assert_eq!(result.conversations[0].best.text, "nougat comes first");

    let transcript: Value = stage.home.client().run(
        "session transcript",
        json!({"id": stage.session, "before": result.conversations[0].best.cursor}),
    );
    assert!(
        transcript.to_string().contains("nougat comes first"),
        "{transcript}"
    );
}

#[test]
fn agents_and_terminals_get_the_best_64_words_and_the_app_the_whole_message() {
    let stage = Stage::new(Place::Home, Shown::Terminal, CLAUDE);
    let filler = |from: usize| (from..from + 90).map(|n| format!("w{n}"));
    let table = "\n\n| Sweet | From |\n|---|---|\n| nougat | `Turin \\| Alba` |\n\n";
    let words = |from| filler(from).collect::<Vec<_>>().join(" ");
    let whole = format!("{}{table}{}", words(0), words(90));
    stage.turn("marzipan");
    let said = json!([{"type": "text", "text": whole}]);
    stage.claude_writes("assistant", said, false);
    stage.turn("fudge");

    let cut = search(&stage.home, "nougat").conversations.remove(0).best;
    assert!(cut.text.starts_with('…') && cut.text.ends_with('…'));
    let words = cut.text.split(|c: char| !c.is_alphanumeric());
    assert_eq!(words.filter(|word| !word.is_empty()).count(), 64);

    let (addr, auth) = mcp_endpoint(stage.run.as_ref().unwrap());
    let script = r#"return session_search({query: "nougat"}).conversations[0].best.text"#;
    let told = mcp_script_response(&addr, &auth, "attn_record", script).to_string();
    assert!(
        told.contains(&*cut.text.chars().skip(1).take(40).collect::<String>()),
        "{told}"
    );
    assert!(!told.contains("w0 w1"), "{told}");

    let best = search_from_the_app(&stage.app, "nougat", |_| {});
    let best = best.result.unwrap().conversations.remove(0).best;
    assert_eq!(best.text, whole);
    let at = whole.find("nougat").unwrap() as i64;
    let marks: Vec<_> = best.marks.iter().map(|m| (m.start, m.end)).collect();
    assert_eq!(marks, [(at, at + 6)]);
}

#[test]
fn a_search_keeps_out_what_must_not_be_saved() {
    let word = "marzipan";
    let asked = "pistachio";
    let chat = Stage::new(Place::Home, Shown::Chat, CODEX);
    chat.app.set("analytics.enabled", "true");
    chat.turn(&format!("{word} password={PASSWORD}"));
    chat.app.say_to_chat(&chat.session, "call 2");
    chat.await_rest(|_| true);
    chat.app.say_to_chat(&chat.session, "compact 900 100");
    chat.await_rest(|_| true);
    let (called, summary) = ("\"read a file\"", "objective");

    let terminal = Stage::new(Place::Home, Shown::Terminal, CLAUDE);
    terminal.app.set("analytics.enabled", "true");
    terminal.turn(&format!("{word} password={PASSWORD}"));
    let calls =
        json!([{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "x"}}]);
    let printed = json!([{"type": "tool_result", "tool_use_id": "t1", "content": PRINTED}]);
    terminal.claude_writes("assistant", calls, false);
    terminal.claude_writes("user", printed, false);
    terminal.claude_writes("user", json!(SUMMED_UP), true);
    let at_the_end = json!([{"type": "text", "text": format!("{word} at the end")}]);
    terminal.claude_writes("assistant", at_the_end, false);

    for (stage, matches) in [(chat, 2), (terminal, 3)] {
        stage.close_until_the_last_read();
        stage.settle();
        assert_eq!(found(&stage.home, word), [(stage.session.clone(), matches)]);
        for kept_out in [PASSWORD, PRINTED, SUMMED_UP, called, summary] {
            assert_eq!(found(&stage.home, kept_out), [], "{kept_out}");
        }
        assert_eq!(found(&stage.home, asked), []);
        let (status, records) = (bus_status(&stage.app), analytics(&stage.app));
        for (place, text) in [("attn bus", status), ("analytics", records)] {
            assert!(!text.contains(asked), "{place} has the query: {text}");
        }
        for name in ["daemon.log", "daemon.stderr"] {
            let log = fs::read_to_string(stage.home.data().join(name)).unwrap_or_default();
            assert!(!log.contains(asked), "{name} has the query: {log}");
            assert!(!log.contains(word), "{name} has the words: {log}");
        }
    }
}

#[test]
fn nothing_is_saved_and_nothing_is_found_while_the_setting_is_off() {
    let stage = Stage::with_setting(Place::Home, Shown::Terminal, CLAUDE, "false");
    stage.turn("marzipan");
    stage.close();
    let refused = stage
        .home
        .client()
        .refusal("session search", json!({"query": "marzipan"}));
    assert_eq!(refused.code, "search_off");
    assert!(!stage.home.data().join("said").exists());
    stage.app.set(SETTING, "true");
    stage.settle();
    assert_eq!(found(&stage.home, "marzipan"), []);
}

/// An app that shows a new profile.
fn app_in_new_profile(stage: &mut Stage, name: &str) -> (App, Profile) {
    let profile = create_profile(&stage.app, name);
    let app = stage.home.app();
    let asked = ProfileSelectMessage {
        profile_id: profile.id.clone(),
        request_id: Uuid::new_v4().to_string(),
        ..ProfileSelectMessage::new()
    };
    let selected = app.request(
        &asked,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == asked.request_id,
    );
    assert!(selected.success, "{selected:?}");
    (app, profile)
}

fn create_profile(app: &App, name: &str) -> Profile {
    let asked = ProfileCreateMessage {
        name: name.into(),
        request_id: Uuid::new_v4().to_string(),
        ..ProfileCreateMessage::new()
    };
    let created = app.request(
        &asked,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == asked.request_id,
    );
    created.profile.expect("created profile")
}

fn say_in(stage: &Stage, app: &App, profile: &ProfileID, words: &str) -> String {
    let session = stage
        .home
        .spawn(app, CLAUDE, &stage.home.path("work"), |m| {
            m.profile_id = profile.clone()
        });
    let run = stage.home.launched(&session);
    app.type_line(&session, words);
    run.prompted();
    run.reply(&marked("heard"));
    stage.settle();
    session
}

#[test]
fn an_agent_finds_only_what_was_said_in_its_own_profile() {
    let mut stage = Stage::new(Place::Home, Shown::Terminal, CLAUDE);
    stage.turn("marzipan here");
    let (work, own) = app_in_new_profile(&mut stage, "Work");
    let there = say_in(&stage, &work, &own.id, "marzipan there");

    let cli = stage.home.client();
    let all = |of: SessionSearchResult| -> Vec<String> {
        let of = of.conversations.into_iter();
        of.map(|of| of.session.id.into_inner()).collect()
    };
    for (caller, other) in [
        (&stage.session, "Work"),
        (&there, &*stage.app.selected_profile()),
    ] {
        let own = cli.run_in(caller, "session search", json!({"query": "marzipan"}));
        assert_eq!(all(own), [caller.as_str()]);
        let args = json!({"query": "marzipan", "profile": other});
        assert_eq!(all(cli.run_in(caller, "session search", args)), [""; 0]);
    }
    assert_eq!(found(&stage.home, "marzipan").len(), 1);
}

#[test]
fn words_go_when_the_days_after_the_close_run_out_and_with_their_profile() {
    let mut stage = Stage::new(Place::Home, Shown::Terminal, CLAUDE);
    stage.turn("marzipan that stays");
    let here = stage.app.clone();
    let (there, own) = app_in_new_profile(&mut stage, "Work");
    let work = say_in(&stage, &there, &own.id, "nougat of the deleted");
    let kept = ProfileID::new(here.selected_profile());
    let closed = say_in(&stage, &here, &kept, "marzipan that goes");
    stage.app.set("conversation_search_days", "2");
    let close = |app: &App, session: &str| {
        stage.home.client().unregister(session);
        app.await_event("session_closed", |m: &SessionClosedMessage| {
            m.session_ledger_entry.id.as_str() == session
        });
    };
    close(&here, &closed);
    stage.home.advance(47 * HOUR);
    close(&there, &work);
    let cli = stage.home.client();
    let said_in = |profile: &ProfileID, query: &str| -> i64 {
        let args = json!({"query": query, "profile": profile});
        let result: SessionSearchResult = cli.run("session search", args);
        result.total_messages
    };
    assert_eq!((said_in(&kept, "marzipan"), said_in(&kept, "goes")), (3, 1));
    assert_eq!(said_in(&own.id, "nougat"), 1);

    let listed = there.initial.profiles.clone().unwrap();
    let revision = listed.iter().find(|p| p.id == own.id).unwrap().revision;
    let asked = ProfileDeleteMessage {
        profile_id: own.id.clone(),
        expected_revision: revision,
        request_id: Uuid::new_v4().to_string(),
        ..ProfileDeleteMessage::new()
    };
    let deleted = stage.app.request(
        &asked,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == asked.request_id,
    );
    assert!(deleted.success, "{deleted:?}");
    assert_eq!(said_in(&own.id, "nougat"), 1);

    stage.home.advance(2 * HOUR);
    assert_eq!((said_in(&kept, "marzipan"), said_in(&kept, "goes")), (2, 0));
    assert_eq!(said_in(&own.id, "nougat"), 0);
}

#[test]
fn a_forgotten_conversation_is_found_again_only_by_what_is_said_later() {
    for shown in [Shown::Chat, Shown::Terminal] {
        let stage = Stage::new(Place::Home, shown, CLAUDE);
        stage.turn("marzipan before");
        let forgotten = forget(&stage.home, &stage.session).unwrap();
        assert_eq!(forgotten.deleted_messages, Some(2));
        assert_eq!(forgotten.had_no_copy, Some(true));
        assert_eq!(found(&stage.home, "marzipan"), []);

        stage.home.advance(HOUR / 60);
        stage.turn("marzipan after");
        let again = search(&stage.home, "marzipan");
        assert_eq!(again.total_messages, 2, "{shown:?} {again:?}");
        assert_eq!(found(&stage.home, "\"marzipan before\""), []);

        stage.close();
        let forgotten = forget_from_the_app(&stage.app, &stage.session);
        assert_eq!(forgotten["success"], true, "{forgotten}");
        assert_eq!(found(&stage.home, "marzipan"), []);
    }
}

#[test]
fn an_open_seed_keeps_the_copy_of_a_forgotten_conversation_and_not_its_words() {
    for from_the_app in [false, true] {
        let stage = Stage::new(Place::Home, Shown::Terminal, CLAUDE);
        let cli = stage.home.client();
        let planted: Value =
            cli.run_as(&stage.session, "seed plant", json!({"title": "Open work"}));
        let _: Value = cli.run_as(&stage.session, "seed tend", json!({"seed": planted["id"]}));
        stage.turn("marzipan");
        stage.close();
        let refusal = match from_the_app {
            true => forget_from_the_app(&stage.app, &stage.session)["error"].to_string(),
            false => forget(&stage.home, &stage.session).unwrap_err(),
        };
        assert!(refusal.contains("kept by open seeds"), "{refusal}");
        assert!(refusal.contains("messages are deleted"), "{refusal}");
        assert_eq!(found(&stage.home, "marzipan"), []);
    }
}

#[test]
fn a_chat_that_closes_before_its_words_are_saved_is_found_and_a_forgotten_one_is_not() {
    for forgets in [false, true] {
        let stage = Stage::new(Place::Home, Shown::Chat, CLAUDE);
        let saving = stage.home.pause_every("conversation-search-saving");
        stage.ask("marzipan");
        stage.await_answer("marzipan");
        let save = saving.held();
        stage.home.client().unregister(&stage.session);
        stage
            .app
            .await_event("session_closed", |m: &SessionClosedMessage| {
                m.session_ledger_entry.id.as_str() == stage.session
            });
        if forgets {
            forget(&stage.home, &stage.session).unwrap();
        }
        save.release();
        saving.held().release();
        stage.settle();
        let expected = match forgets {
            true => vec![],
            false => vec![(stage.session.clone(), 2)],
        };
        assert_eq!(found(&stage.home, "marzipan"), expected);
    }
}

#[test]
fn what_was_said_on_an_outpost_that_was_away_is_found_once_it_is_back() {
    for (shown, forgets) in [
        (Shown::Chat, false),
        (Shown::Chat, true),
        (Shown::Terminal, false),
        (Shown::Terminal, true),
    ] {
        let stage = Stage::new(Place::Outpost, shown, CLAUDE);
        let (outpost, paired) = stage.outpost.as_ref().unwrap();
        let (words, held) = stage.ask_held();
        stage.settle();
        paired.drop_link(&stage.app);
        stage.let_go(held);
        outpost.settle();
        paired.restore_link(&stage.app);
        stage.close_until_the_last_read();
        paired.drop_link(&stage.app);
        let answer = stage.answers(&words).remove(0);
        let query = format!("\"{answer}\"");
        assert_eq!(found(&stage.home, &query), [], "{shown:?}");
        if forgets {
            forget(&stage.home, &stage.session).unwrap();
        }
        paired.restore_link(&stage.app);
        assert_eq!(stage.told().last(), Some(&("agent".into(), answer)));
        let expected = match forgets {
            true => vec![],
            false => vec![(stage.session.clone(), 1)],
        };
        assert_eq!(found(&stage.home, &query), expected, "{shown:?}");
    }
}

#[test]
fn an_agent_searches_from_a_script_only_while_the_setting_is_on_and_the_log_has_no_query() {
    let stage = Stage::new(Place::Home, Shown::Terminal, CLAUDE);
    stage.turn("marzipan");
    let (addr, auth) = mcp_endpoint(stage.run.as_ref().unwrap());
    let script = r#"return session_search({query: "marzipan"}).total_messages"#;
    let searched = || mcp_script_response(&addr, &auth, "attn_record", script).to_string();
    assert!(searched().contains("\\n2\\n"), "{}", searched());
    let log = fs::read_to_string(stage.home.data().join("daemon.log")).unwrap();
    assert!(log.contains("agent tools: session_search"), "{log}");
    assert!(!log.contains("marzipan"), "{log}");

    stage.app.set(SETTING, "false");
    assert!(!searched().contains("\\n2\\n"), "{}", searched());
}

#[test]
fn the_command_finds_by_scope_repository_and_limit() {
    let stage = Stage::new(Place::Home, Shown::Terminal, CLAUDE);
    stage.turn("marzipan in the shop");
    let profile = ProfileID::new(stage.app.selected_profile());
    let work = git_repository(&stage.home, "work");
    let other = say_in(&stage, &stage.app, &profile, "marzipan at work");
    stage.close();
    let searched = |flags: &[&str]| -> Vec<String> {
        let args = [&["session", "search", "marzipan", "--json"], flags].concat();
        let ran = stage.home.attn(&args, "");
        assert!(ran.accepted, "{}", ran.stderr);
        let result: SessionSearchResult = serde_json::from_str(&ran.stdout).unwrap();
        let of = result.conversations.into_iter();
        let mut ids: Vec<_> = of.map(|of| of.session.id.to_string()).collect();
        ids.sort();
        ids
    };
    let closed = vec![stage.session.clone()];
    let live = vec![other];
    let mut both = [closed.clone(), live.clone()].concat();
    both.sort();
    assert_eq!(searched(&[]), both);
    assert_eq!(searched(&["--closed"]), closed);
    assert_eq!(searched(&["--live"]), live);
    assert_eq!(searched(&["--repository", work.to_str().unwrap()]), live);
    assert_eq!(searched(&["--limit", "1"]).len(), 1);

    let shown = stage
        .home
        .attn(&["session", "search", "\"in the shop\""], "");
    assert!(
        shown.stdout.contains("marzipan in the shop"),
        "{}",
        shown.stdout
    );
    let forgotten = stage
        .home
        .attn(&["conversation", "forget", &stage.session], "");
    assert!(
        forgotten.stdout.contains("deleted 2 saved messages"),
        "{}",
        forgotten.stdout
    );
    assert_eq!(searched(&["--closed"]), [""; 0]);
}

#[test]
fn the_app_finds_by_every_filter_of_sessions_before_the_limit_and_the_totals() {
    let stage = Stage::new(Place::Home, Shown::Terminal, CLAUDE);
    stage.turn("marzipan");
    let profile = ProfileID::new(stage.app.selected_profile());
    let work = git_repository(&stage.home, "work");
    stage.close();
    stage.home.advance(HOUR);
    let between = stage.home.wall().to_string();
    stage.home.advance(HOUR);
    let at_work = "marzipan among many more words that make it rank below the other one";
    let there = say_in(&stage, &stage.app, &profile, at_work);
    let here = stage.session.clone();

    let searched = |with: &dyn Fn(&mut ConversationSearchMessage)| {
        let answer = search_from_the_app(&stage.app, "marzipan", |m| {
            m.limit = 1;
            with(m);
        });
        assert!(answer.success, "{answer:?}");
        let result = answer.result.unwrap();
        let [best] = &result.conversations[..] else {
            panic!("{result:?}");
        };
        (best.session.id.to_string(), result.total_conversations)
    };
    let folder = work.to_str().unwrap();
    assert_eq!(searched(&|_| {}), (here.clone(), 2));
    for (narrow, only) in [
        (
            &(|m: &mut ConversationSearchMessage| m.scope = ConversationScope::Closed)
                as &dyn Fn(&mut ConversationSearchMessage),
            &here,
        ),
        (&|m| m.scope = ConversationScope::Live, &there),
        (&|m| m.repository = Some(folder.into()), &there),
        (&|m| m.directory = Some(folder.into()), &there),
        (&|m| m.since = Some(between.clone()), &there),
        (&|m| m.until = Some(between.clone()), &here),
    ] {
        assert_eq!(searched(narrow), (only.clone(), 1));
    }
    let start_of_a_name = folder.trim_end_matches('k');
    let none = search_from_the_app(&stage.app, "marzipan", |m| {
        m.directory = Some(start_of_a_name.into());
    });
    assert_eq!(none.result.unwrap().total_messages, 0);
}

#[test]
fn the_app_reads_a_whole_conversation_of_its_profile_with_the_matches_marked() {
    let mut stage = Stage::new(Place::Home, Shown::Terminal, CLAUDE);
    stage.turn("🍬 marzipan, and marzipans again");
    for text in ["nougat", "nougat and brittle"] {
        let said = json!([{"type": "text", "text": text}]);
        stage.claude_writes("assistant", said, false);
    }
    stage.close();
    stage.settle();
    let read = |query: Option<&str>| -> Vec<(String, Vec<(i64, i64)>)> {
        let answer = read_from_the_app(&stage.app, &stage.session, query);
        assert!(answer.success, "{answer:?}");
        let marks = |of: &SaidMessage| of.marks.iter().map(|m| (m.start, m.end)).collect();
        let said = answer.messages.iter();
        said.map(|of| (of.text.clone(), marks(of))).collect()
    };
    let marked = read(Some("marzipan"));
    assert_eq!(marked.len(), 4, "{marked:?}");
    assert_eq!(
        marked[0],
        (
            "🍬 marzipan, and marzipans again".into(),
            vec![(2, 10), (16, 25)]
        )
    );
    assert_eq!(marked[2], ("nougat".into(), vec![]));
    let none_has_every_word = read(Some("nougat brittle truffle"));
    assert_eq!(none_has_every_word[2].1, []);
    assert_eq!(none_has_every_word[3].1, [(0, 6), (11, 18)]);
    assert!(read(None).iter().all(|(_, marks)| marks.is_empty()));

    let found = search_from_the_app(&stage.app, "nougat", |_| {});
    let best = found.result.unwrap().conversations.remove(0);
    assert_eq!(best.opening, best.best.text);
    let whole = read_from_the_app(&stage.app, &stage.session, Some("nougat"));
    assert!(
        whole
            .messages
            .iter()
            .any(|of| of.cursor == best.best.cursor)
    );

    let (there, _) = app_in_new_profile(&mut stage, "Work");
    let elsewhere = search_from_the_app(&there, "marzipan", |_| {});
    assert_eq!(elsewhere.result.unwrap().total_messages, 0);
    let refused = read_from_the_app(&there, &stage.session, None);
    assert!(
        !refused.success && refused.messages.is_empty(),
        "{refused:?}"
    );

    stage.app.set(SETTING, "false");
    assert!(!search_from_the_app(&stage.app, "marzipan", |_| {}).success);
    assert!(!read_from_the_app(&stage.app, &stage.session, None).success);
}

#[test]
fn what_was_said_moves_with_the_home_and_is_still_there_after_a_rollback() {
    let mut home = World::new(&[CLAUDE]);
    let mut target = World::new(&[CLAUDE]);
    for machine in [&home, &target] {
        install_move_check_shims(machine);
    }
    let app = home.app();
    app.set("chat_agents_enabled", "true");
    app.set(SETTING, "true");
    let paired = home.pair_outpost(&app, "studio", &target);
    let back = target.lay_road("oldhome", &home);

    let session = home.spawn(&app, CLAUDE, &home.path("work"), |_| {});
    let run = home.launched(&session);
    app.type_line(&session, "marzipan");
    run.prompted();
    run.reply(&marked("marzipan is sweet"));
    home.settle();
    home.client().unregister(&session);
    home.settle();
    let said = vec![(session, 2)];
    assert_eq!(found(&home, "marzipan"), said);

    app.send(&HomeMoveMessage {
        machine: "studio".into(),
        via: Some("oldhome".into()),
        request_id: Some("move".into()),
        ..HomeMoveMessage::new()
    });
    let moved = app.await_event("home_move_result", |m: &HomeMoveResultMessage| {
        m.request_id == "move"
    });
    assert!(moved.success, "{moved:?}");
    home.await_stopped();
    target.await_stopped();
    paired.close_road();
    back.close();

    target.start();
    assert_eq!(found(&target, "marzipan"), said);

    home.start();
    let rolled_back = home.attn(&["home", "rollback"], "");
    assert!(rolled_back.accepted, "{}", rolled_back.stderr);
    home.await_stopped();
    home.start();
    let released = home.attn(&["home", "rollback"], "");
    assert!(released.accepted, "{}", released.stderr);
    assert_eq!(found(&home, "marzipan"), said);
}
