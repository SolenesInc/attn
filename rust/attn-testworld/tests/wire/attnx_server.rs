#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::time::Duration;

use attn_protocol::{
    AttachResultMessage, AttachSessionMessage, ChatApprovalChoice, ChatApproveMessage,
    ChatResultMessage, ChatStatus, DraftUpdatedMessage, Profile, ProfileID, Session,
    SessionExitedMessage, SessionKind, SessionState,
};
use attn_test_programs::write_program;
use attn_testworld::{
    App, CLAUDE, ChatScreen, PairedOutpost, Reply, ScriptedAttnx, World, called, pinned_attnx,
    released_attnx, said,
};
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::bot_worker_rules::{closes, reopens};
use crate::connections::{OPEN_AI, connections, enable_attnx, idle_attnx_chat};
use crate::mcp::{mcp_response, served};
use crate::session_ledger_profile::{create_profile, delete_profile, select_profile};

/// So many in a row that attn stops the chat that they happen on.
const CRASHES: usize = 11;

pub(crate) fn with_server(w: &mut World) -> App {
    let app = enable_attnx(w);
    turn_on(&app);
    app.set(OPEN_AI, "sk-attnx");
    app
}

fn turn_on(app: &App) {
    app.set("attnx_chat_executable", &pinned_attnx());
    app.set("attnx_server_enabled", "true");
}

/// Goes on with the stand-in, because the pinned attnx has no protocol 1.
fn turn_off(app: &App) {
    app.set("attnx_server_enabled", "false");
    app.set("attnx_chat_executable", "");
}

pub(crate) fn says(app: &App, idle: &Session, words: &str) -> Session {
    app.say_to_chat(idle.id.as_str(), words);
    app.await_state_after(idle, |s| s.state == SessionState::Working)
}

pub(crate) fn rests(app: &App, working: &Session) -> Session {
    app.await_state_after(working, |s| s.state == SessionState::Idle)
}

#[test]
fn two_chats_of_a_profile_run_at_once_on_one_server() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let (reply, held) = Reply::held(said("Counting"));
    w.model().answers("count the rows", vec![reply]);
    w.model()
        .answers("name the tables", vec![Reply::Whole(said("Orders."))]);
    let (counts, names) = (idle_attnx_chat(&w, &app), idle_attnx_chat(&w, &app));

    let counting = says(&app, &counts, "count the rows");
    w.model().await_asked("count the rows", 1);
    let mut screen = app.watch_chat(names.id.as_str());
    let naming = says(&app, &names, "name the tables");
    screen.await_row(|row| row["text"] == "Orders.");
    rests(&app, &naming);

    held.finish(said(" done."));
    rests(&app, &counting);
}

pub(crate) fn told(app: &App, chat: &Session, words: &str, answer: &str) -> Session {
    let shown = format!("assistant: {answer}");
    let answers = |rows: &[String]| rows.iter().filter(|row| **row == shown).count();
    let before = answers(&app.chat_shows(chat.id.as_str()));
    let mut screen = app.watch_chat(chat.id.as_str());
    let working = says(app, chat, words);
    screen.await_shown(|rows| answers(rows) > before);
    let rested = rests(app, &working);
    assert!(rested.failure.is_none(), "{:?}", rested.failure);
    rested
}

#[test]
fn a_test_server_keeps_the_sign_in_of_the_person_unused() {
    let mut w = World::with_attnx_signed_in();
    let before = fs::read(w.chatgpt_sign_in()).unwrap();
    let app = with_server(&mut w);

    told(&app, &idle_attnx_chat(&w, &app), "on the server", "Fine.");
    app.set("attnx_server_enabled", "false");
    app.set("attnx_chat_executable", &released_attnx());
    told(&app, &idle_attnx_chat(&w, &app), "on its own", "Fine.");

    for words in ["on the server", "on its own"] {
        assert_eq!(w.model().await_asked(words, 1).key, "sk-attnx");
    }
    let accounts = connections(&app).into_iter().filter_map(|c| c.account);
    assert_eq!(accounts.collect::<Vec<_>>(), Vec::<String>::new());
    assert_eq!(fs::read(w.chatgpt_sign_in()).unwrap(), before);
}

#[test]
fn a_quiet_server_stops_and_the_next_words_start_one_that_knows_the_chat() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    w.model()
        .answers("and now?", vec![Reply::Whole(said("The same."))]);
    w.model()
        .answers("count the rows", vec![Reply::Whole(said("Forty."))]);
    let since = w.clock_armings();
    let chat = told(&app, &idle_attnx_chat(&w, &app), "count the rows", "Forty.");
    let first = w.attnx_server();

    w.await_timer_since("attnx-server-idle", since);
    w.advance(Duration::from_mins(14));
    assert_eq!(w.attnx_servers(), [first]);
    w.advance(Duration::from_mins(2));
    w.settle();
    assert_eq!(w.attnx_servers(), []);

    told(&app, &chat, "and now?", "The same.");
    assert_ne!(w.attnx_server(), first);
    let asked = w.model().await_asked("and now?", 1);
    assert!(asked.body.to_string().contains("Forty."), "{asked:?}");
}

#[test]
fn chats_go_on_after_their_server_was_killed() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let (lost, _never) = Reply::held(said("Coun"));
    let replies = vec![lost, Reply::Whole(said("Forty."))];
    w.model().answers("count the rows", replies);
    let (counts, rested) = (idle_attnx_chat(&w, &app), idle_attnx_chat(&w, &app));
    let rested = told(&app, &rested, "hello", "Fine.");

    let mut screen = app.watch_chat(counts.id.as_str());
    let counting = says(&app, &counts, "count the rows");
    w.model().await_asked("count the rows", 1);
    w.attnx_server().kill();
    screen.await_row(|row| row["text"] == "Forty.");
    rests(&app, &counting);
    told(&app, &rested, "still there?", "Fine.");
}

#[test]
fn a_run_goes_on_while_attn_restarts() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let (reply, held) = Reply::held(said("Forty"));
    w.model().answers("count the rows", vec![reply]);
    let chat = idle_attnx_chat(&w, &app);
    says(&app, &chat, "count the rows");
    w.model().await_asked("count the rows", 1);
    let server = w.attnx_server();

    w.restart();
    let app = w.app();
    assert_eq!(w.attnx_server(), server);
    let mut screen = app.watch_chat(chat.id.as_str());
    held.finish(said(" one."));
    screen.await_row(|row| row["_tag"] == "turn");
    app.await_session(chat.id.as_str(), |s| s.state == SessionState::Idle);
    assert_eq!(w.model().times_asked("count the rows"), 1);
}

#[test]
fn a_chat_that_ends_the_server_each_time_is_given_up_while_a_busy_one_goes_on() {
    let mut w = World::with_attnx_server();
    let (app, attnx) = with_scripted_server(&mut w);
    let (breaks, works) = (idle_attnx_chat(&w, &app), idle_attnx_chat(&w, &app));
    let mut screen = app.watch_chat(breaks.id.as_str());
    let breaking = says(&app, &breaks, "break it");
    says(&app, &works, "work on");
    attnx.await_command("submit", 2);

    let gets_on = attnx.conversation(works.id.as_str());
    for crash in 0..CRASHES {
        attnx.await_command("follow", 2 * crash + 2);
        attnx.stores_an_entry(gets_on);
        attnx.hang_up();
    }
    let end = screen.await_row(|row| row["_tag"] == "end");
    let why = "Attnx stopped each time it tried to continue this chat.";
    assert_eq!(end["failure"]["details"], why, "{end}");
    rests(&app, &breaking);
    let stopped = json!({"conversation": attnx.conversation(breaks.id.as_str())});
    assert_eq!(attnx.await_command("stop", 1)["subject"], stopped);
    w.settle();
    let working = app.chat_state(works.id.as_str());
    assert_eq!(working.status, ChatStatus::Working);
}

#[test]
fn the_next_attn_replaces_a_server_that_hangs() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let chat = told(&app, &idle_attnx_chat(&w, &app), "hello", "Fine.");
    let hung = w.attnx_server();
    hung.freeze();
    w.stop();

    let since = w.clock_armings();
    w.start();
    w.await_timer_since("attnx-server-hello", since);
    w.elapse(Duration::from_secs(11));
    let app = w.app();
    told(&app, &chat, "still there?", "Fine.");
    assert_ne!(w.attnx_server(), hung);
}

#[test]
fn an_attnx_that_cannot_say_what_it_serves_fails_the_chat_and_is_asked_again() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let folder = w.path("attnx-without-help");
    fs::create_dir_all(&folder).unwrap();
    let (program, helps) = (folder.join("attnx"), folder.join("helps"));
    let script = format!(
        "#!/bin/sh\n[ \"$2\" = --help ] && [ ! -e '{}' ] && echo 'out of memory' >&2 && exit 1\nexec '{}' \"$@\"\n",
        helps.display(),
        pinned_attnx()
    );
    write_program(&program, script, 0o700);
    app.set("attnx_chat_executable", program.to_str().unwrap());
    let refused = w.try_spawn(&app, "attnx", &w.path("shop"), |m| {
        m.kind = Some(SessionKind::Chat);
        m.model = Some("openai/gpt-6.1-terra".into());
    });
    let why = refused.error.unwrap();
    assert!(
        why.contains("on one server") && why.ends_with("out of memory"),
        "{why}"
    );

    fs::write(&helps, "").unwrap();
    told(&app, &idle_attnx_chat(&w, &app), "and now?", "Fine.");
    assert_eq!(w.attnx_servers().len(), 1);
}

#[test]
fn a_run_stops_on_a_server_that_hangs_and_the_other_chats_go_on() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let (reply, _never) = Reply::held(said("Coun"));
    w.model().answers("count the rows", vec![reply]);
    let (counts, rested) = (idle_attnx_chat(&w, &app), idle_attnx_chat(&w, &app));
    let rested = told(&app, &rested, "hello", "Fine.");
    let counting = says(&app, &counts, "count the rows");
    w.model().await_asked("count the rows", 1);
    let hung = w.attnx_server();
    hung.freeze();

    let since = w.clock_armings();
    app.stop_chat(counts.id.as_str());
    w.await_timer_since("chat-answer", since);
    let since = w.clock_armings();
    w.elapse(Duration::from_mins(3));
    w.await_timer_since("attnx-server-stop", since);
    w.elapse(Duration::from_secs(11));
    rests(&app, &counting);
    told(&app, &rested, "still there?", "Fine.");
    assert_ne!(w.attnx_server(), hung);
}

#[test]
fn a_busy_chat_goes_on_without_repeating_its_command_when_another_has_the_server_replaced() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let command = "echo ran >> ran; echo started; sleep 60";
    let replies = vec![
        Reply::Whole(called("call", "bash", &json!({"command": command}))),
        Reply::Whole(said("It was cut off.")),
    ];
    w.model().answers("name the tables", replies);
    let (reply, _never) = Reply::held(said("Coun"));
    w.model().answers("count the rows", vec![reply]);
    let (counts, names) = (idle_attnx_chat(&w, &app), idle_attnx_chat(&w, &app));
    let mut screen = app.watch_chat(names.id.as_str());
    let naming = says(&app, &names, "name the tables");
    screen.await_row(|row| row["output"]["text"] == "started");
    let counting = says(&app, &counts, "count the rows");
    w.model().await_asked("count the rows", 1);
    let hung = w.attnx_server();
    hung.freeze();

    let since = w.clock_armings();
    app.stop_chat(counts.id.as_str());
    w.await_timer_since("chat-answer", since);
    let since = w.clock_armings();
    w.elapse(Duration::from_mins(3));
    w.await_timer_since("attnx-server-stop", since);
    w.elapse(Duration::from_secs(11));
    rests(&app, &counting);
    let rows = screen.rows_once(|row| row["text"] == "It was cut off.");
    rests(&app, &naming);
    assert_ne!(w.attnx_server(), hung);
    let ran = fs::read_to_string(w.path("shop").join("ran")).unwrap();
    assert_eq!(ran, "ran\n");
    let interrupted = |row: &&Value| row["status"] == "interrupted";
    assert_eq!(rows.iter().filter(interrupted).count(), 1, "{rows:?}");
}

fn stop_server(w: &World) {
    w.settle();
    w.advance(Duration::from_mins(16));
    w.settle();
    assert_eq!(w.attnx_servers(), []);
}

#[test]
fn a_chat_goes_on_from_its_log_when_the_database_is_damaged() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let answers = ["Forty.", "The same."].map(|text| Reply::Whole(said(text)));
    w.model().answers("count the rows", answers.into());
    let chat = told(&app, &idle_attnx_chat(&w, &app), "count the rows", "Forty.");
    stop_server(&w);
    let database = &w.attnx_databases()[0];
    for of_database in fs::read_dir(database.parent().unwrap()).unwrap() {
        let file = of_database.unwrap().path();
        if file.to_str().unwrap().contains("attnx.db") {
            fs::write(file, "not a database, but long enough to be read as one").unwrap();
        }
    }

    told(&app, &chat, "and now?", "The same.");
    let kept = fs::read_dir(database.parent().unwrap()).unwrap();
    let mut kept = kept.map(|file| file.unwrap().file_name().into_string().unwrap());
    assert!(kept.any(|name| name.starts_with("attnx.db.corrupt-")));
}

/// What `attn` tells about attnx when it lists the agents: its program, or why it cannot run.
fn attnx_detail(w: &World) -> String {
    let listed = served(&w.addr(), "/agents");
    let mut agents = listed["agents"].as_array().unwrap().iter();
    let attnx = agents.find(|agent| agent["name"] == "attnx").unwrap();
    attnx["detail"].as_str().unwrap().into()
}

#[test]
fn a_database_of_a_newer_attnx_stays_and_the_person_reads_what_to_do() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let chat = told(&app, &idle_attnx_chat(&w, &app), "hello", "Fine.");
    let rested = told(&app, &idle_attnx_chat(&w, &app), "hello", "Fine.");
    stop_server(&w);
    let database = &w.attnx_databases()[0];
    let has_schema = |change: &str| {
        let change = format!("UPDATE session SET schema = {change}");
        let database = Connection::open(database).unwrap();
        database.execute(&change, []).unwrap();
    };
    has_schema("schema + 1000");
    let before = fs::read(database).unwrap();

    let newer = "A newer version of Attnx saved this profile's chats.";
    let mut screen = app.watch_chat(chat.id.as_str());
    app.say_to_chat(chat.id.as_str(), "and now?");
    screen.await_row(|row| {
        let details = row["failure"]["details"].as_str().unwrap_or_default();
        details.starts_with(newer)
    });
    w.settle();
    let failed = app.await_session(chat.id.as_str(), |s| s.state == SessionState::Idle);
    assert_eq!(fs::read(database).unwrap(), before);
    assert!(attnx_detail(&w).starts_with(newer), "{}", attnx_detail(&w));
    let other = app.chat_state(rested.id.as_str());
    assert_eq!(other.status, ChatStatus::Idle);

    has_schema("schema - 1000");
    told(&app, &failed, "and now?", "Fine.");
    told(&app, &rested, "still there?", "Fine.");
    assert_eq!(attnx_detail(&w), pinned_attnx());
}

#[test]
fn a_chat_goes_on_after_the_shared_server_is_turned_off_and_on() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let answers = ["Forty.", "Still."].map(|text| Reply::Whole(said(text)));
    w.model().answers("count the rows", answers.into());
    let chat = told(&app, &idle_attnx_chat(&w, &app), "count the rows", "Forty.");
    stop_server(&w);

    turn_off(&app);
    let chat = rests(&app, &says(&app, &chat, "and now?"));
    assert!(w.await_chat_prompt("and now?").contains("Forty."));
    stop_server(&w);

    turn_on(&app);
    told(&app, &chat, "and then?", "Still.");
    let asked = w.model().await_asked("and then?", 1);
    assert!(asked.body.to_string().contains("and now?"), "{asked:?}");
    w.attnx_server();
}

#[test]
fn a_closed_chat_comes_back_with_what_was_said_also_without_the_shared_server() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    turn_off(&app);
    let idle = idle_attnx_chat(&w, &app);
    let chat = rests(&app, &says(&app, &idle, "count the rows"));
    closes(&app, chat.id.as_str());
    w.advance(Duration::from_hours(2));
    reopens(&app, chat.id.as_str());
    let chat = app.await_session(chat.id.as_str(), |s| s.state == SessionState::Idle);
    let mut screen = app.watch_chat(chat.id.as_str());
    screen.await_row(|row| row["text"] == "count the rows");
    rests(&app, &says(&app, &chat, "and now?"));
    screen.await_row(|row| row["text"] == "you said: and now?");
    assert_eq!(w.attnx_servers(), []);
}

fn latest(w: &mut World, profile: &Profile) -> Profile {
    let profiles = w.app().initial.profiles.clone().unwrap_or_default();
    let found = profiles.into_iter().find(|known| known.id == profile.id);
    found.expect("the profile")
}

#[test]
fn a_deleted_profile_takes_its_server_and_chats_with_it_and_leaves_those_of_another() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let work = create_profile(&app, "Work");
    let work_app = w.app();
    select_profile(&work_app, work.id.as_str());
    let stays = told(&app, &idle_attnx_chat(&w, &app), "hello", "Fine.");
    let (server, database) = (w.attnx_server(), w.attnx_databases());
    let of_work = w.spawn(&work_app, "attnx", &w.path("books"), |m| {
        m.profile_id.clone_from(&work.id);
        m.kind = Some(SessionKind::Chat);
        m.model = Some("openai/gpt-6.1-terra".into());
    });
    let of_work = work_app.await_session(&of_work, |s| s.state == SessionState::Idle);
    let of_work = told(&work_app, &of_work, "hello from work", "Fine.");
    assert_eq!(w.attnx_servers().len(), 2);
    assert_eq!(w.attnx_databases().len(), 2);

    w.client().unregister(of_work.id.as_str());
    w.settle();
    let work = latest(&mut w, &work);
    delete_profile(&app, &work);
    w.settle();
    assert_eq!(w.attnx_servers(), [server]);
    assert_eq!(w.attnx_databases(), database);
    told(&app, &stays, "still there?", "Fine.");
}

#[test]
fn the_next_attn_goes_on_with_a_deletion_whose_server_still_runs() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let work = create_profile(&app, "Work");
    let work_app = w.app();
    select_profile(&work_app, work.id.as_str());
    let of_work = w.spawn(&work_app, "attnx", &w.path("books"), |m| {
        m.profile_id.clone_from(&work.id);
        m.kind = Some(SessionKind::Chat);
        m.model = Some("openai/gpt-6.1-terra".into());
    });
    let of_work = work_app.await_session(&of_work, |s| s.state == SessionState::Idle);
    let of_work = told(&work_app, &of_work, "hello from work", "Fine.");
    let server = w.attnx_server();
    w.client().unregister(of_work.id.as_str());
    w.settle();
    let work = latest(&mut w, &work);

    let forgetting = w.pause_at("attnx-profile-forgetting");
    delete_profile(&app, &work);
    let held = forgetting.held();
    w.kill();
    drop(held);
    forgetting.disarm();
    assert_eq!(w.attnx_server(), server);
    assert_eq!(w.attnx_databases().len(), 1);

    w.start();
    w.settle();
    assert_eq!(w.attnx_servers(), []);
    assert_eq!(w.attnx_databases().len(), 0);
}

fn with_scripted_server(w: &mut World) -> (App, ScriptedAttnx) {
    let app = with_server(w);
    let attnx = w.scripted_attnx();
    app.set("attnx_chat_executable", attnx.program.to_str().unwrap());
    (app, attnx)
}

fn fails(app: &App, working: &Session) -> Session {
    app.await_state_after(working, |s| {
        s.state == SessionState::Idle && s.failure.is_some()
    })
}

#[test]
fn closing_a_chat_stops_its_run_and_leaves_the_others_on_the_server() {
    let mut w = World::with_attnx_server();
    let (app, attnx) = with_scripted_server(&mut w);
    let (closes, stays) = (idle_attnx_chat(&w, &app), idle_attnx_chat(&w, &app));
    says(&app, &closes, "count the rows");
    says(&app, &stays, "name the tables");
    attnx.await_command("submit", 2);

    w.client().unregister(closes.id.as_str());
    let stopped = attnx.await_command("stop", 1);
    let closed = json!({"conversation": attnx.conversation(closes.id.as_str())});
    assert_eq!(stopped["subject"], closed);
    w.settle();
    assert_eq!(
        app.chat_state(stays.id.as_str()).status,
        ChatStatus::Working
    );
}

#[test]
fn a_message_from_another_agent_that_the_server_repeats_is_shown_once() {
    let mut w = World::with_attnx_server();
    let (app, attnx) = with_scripted_server(&mut w);
    let (chat, other) = (idle_attnx_chat(&w, &app), idle_attnx_chat(&w, &app));
    let [mut screen, mut others] = [&chat, &other].map(|chat| app.watch_chat(chat.id.as_str()));
    w.settle();
    let written = w.pause_at("chat-line-written");
    says(&app, &chat, "count the rows");
    let held = written.held();

    let streams = |chat: &Session, id: &str, kind: &str, text: &str| {
        let subject = json!({"conversation": attnx.conversation(chat.id.as_str())});
        let frame = json!({"type": "item", "id": id, "item": {"kind": kind, "text": text}});
        attnx.says(&json!({"type": "stream", "subject": subject, "frame": frame}));
    };
    let again = "[from agent: main]\ncount them again";
    streams(&chat, "7", "user", again);
    streams(&chat, "7", "user", again);
    streams(&other, "7.0", "text", "I have read both.");
    others.await_row(|row| row["text"] == "I have read both.");
    held.release();
    streams(&chat, "8.0", "text", "Forty-one.");

    let rows = screen.await_rows(|rows| {
        rows.iter()
            .any(|row| row["text"] == "Forty-one." || row["_tag"] == "end")
    });
    let shown: Vec<_> = rows.iter().filter_map(|row| row["text"].as_str()).collect();
    assert_eq!(shown, ["count the rows", "count them again", "Forty-one."]);
}

#[test]
fn words_stay_with_a_chat_that_the_server_neither_shows_nor_stops() {
    let mut w = World::with_attnx_server();
    let (app, attnx) = with_scripted_server(&mut w);
    let chat = idle_attnx_chat(&w, &app);
    let mut screen = app.watch_chat(chat.id.as_str());
    let working = says(&app, &chat, "count the rows");
    attnx.await_command("submit", 1);
    app.say_to_chat(chat.id.as_str(), "name the tables");
    attnx.await_command("submit", 2);

    attnx.ignores_stops(true);
    let since = w.clock_armings();
    let ended = json!({
        "type": "followEnded", "why": "Its entry 7 has no kind.",
        "subject": {"conversation": attnx.conversation(chat.id.as_str())},
    });
    attnx.says(&ended);
    w.await_timer_since("attnx-server-stop", since);
    let since = w.clock_armings();
    w.elapse(Duration::from_secs(11));
    w.await_timer_since("attnx-server-stop", since);
    w.elapse(Duration::from_secs(11));
    fails(&app, &working);
    screen.await_row(|row| {
        let text = row["text"].as_str().unwrap_or_default();
        text.starts_with("Attnx did not stop and may still act on your last messages")
    });
    w.settle();
    let drafts = app.take_events::<DraftUpdatedMessage>("draft_updated");
    assert!(drafts.is_empty(), "{drafts:?}");

    attnx.ignores_stops(false);
    app.say_to_chat(chat.id.as_str(), "and now?");
    attnx.await_command("follow", 2);
    attnx.says(&ended);
    let end = screen.await_row(|row| row["_tag"] == "end");
    assert_eq!(
        end["failure"]["details"],
        "Attnx cannot read this chat: Its entry 7 has no kind."
    );
    let given_back = app.await_event("draft_updated", |_: &DraftUpdatedMessage| true);
    let given_back = given_back.draft.chat.unwrap().markdown.unwrap();
    assert_eq!(given_back, "count the rows\n\nname the tables\n\nand now?");
}

fn keeps_its_words_and_says_why(w: &World, app: &App, screen: &mut ChatScreen, why: &str) {
    screen.await_row(|row| {
        let text = row["text"].as_str().unwrap_or_default();
        text.starts_with("Attnx did not stop") && text.ends_with(&format!("({why})"))
    });
    w.settle();
    let drafts = app.take_events::<DraftUpdatedMessage>("draft_updated");
    assert!(drafts.is_empty(), "{drafts:?}");
}

#[test]
fn words_stay_with_a_chat_whose_stop_the_server_refuses() {
    let mut w = World::with_attnx_server();
    let (app, attnx) = with_scripted_server(&mut w);
    let chat = idle_attnx_chat(&w, &app);
    let mut screen = app.watch_chat(chat.id.as_str());
    let working = says(&app, &chat, "count the rows");
    attnx.await_command("submit", 1);

    attnx.refuses_stops("Its document has no kind.");
    attnx.says(&json!({
        "type": "followEnded", "why": "Its entry 7 has no kind.",
        "subject": {"conversation": attnx.conversation(chat.id.as_str())},
    }));
    fails(&app, &working);
    keeps_its_words_and_says_why(&w, &app, &mut screen, "Its document has no kind.");
    assert_eq!(attnx.times_told("hello"), 1);
}

#[test]
fn a_chat_that_ends_the_server_each_time_says_that_it_does_not_stop() {
    let mut w = World::with_attnx_server();
    let (app, attnx) = with_scripted_server(&mut w);
    let chat = idle_attnx_chat(&w, &app);
    let mut screen = app.watch_chat(chat.id.as_str());
    let working = says(&app, &chat, "count the rows");
    attnx.await_command("submit", 1);

    attnx.refuses_stops("Its document has no kind.");
    for crash in 0..CRASHES {
        attnx.await_command("follow", crash + 1);
        attnx.hang_up();
    }
    fails(&app, &working);
    keeps_its_words_and_says_why(&w, &app, &mut screen, "Its document has no kind.");
    assert_eq!(attnx.times_told("hello"), CRASHES + 1);
}

#[test]
fn a_chat_that_the_server_no_longer_shows_says_why() {
    let mut w = World::with_attnx_server();
    let (app, attnx) = with_scripted_server(&mut w);
    let (ended, unread) = (idle_attnx_chat(&w, &app), idle_attnx_chat(&w, &app));
    let subject = |chat: &Session| json!({"conversation": attnx.conversation(chat.id.as_str())});
    let mut screens = [&ended, &unread].map(|chat| app.watch_chat(chat.id.as_str()));

    let why = "Its entry 7 has no kind.";
    attnx.says(&json!({"type": "followEnded", "subject": subject(&ended), "why": why}));
    let unreadable = [json!({"subject": subject(&unread), "why": why})];
    attnx
        .says(&json!({"type": "registry", "full": false, "changed": [], "unreadable": unreadable}));

    for (chat, screen) in [&ended, &unread].into_iter().zip(&mut screens) {
        let end = screen.await_row(|row| row["_tag"] == "end");
        assert_eq!(
            end["failure"]["details"], "Attnx cannot read this chat: Its entry 7 has no kind.",
            "{end}"
        );
        app.await_session(chat.id.as_str(), |s| s.failure.is_some());
    }
}

#[test]
fn a_server_calls_attn_only_for_an_open_chat_of_its_own_profile() {
    let mut w = World::with_attnx_server();
    let (app, attnx) = with_scripted_server(&mut w);
    let own = idle_attnx_chat(&w, &app);
    let work = create_profile(&app, "Work");
    let work_app = w.app();
    select_profile(&work_app, work.id.as_str());
    let other = w.spawn(&work_app, "attnx", &w.path("books"), |m| {
        m.profile_id.clone_from(&work.id);
        m.kind = Some(SessionKind::Chat);
        m.model = Some("openai/gpt-6.1-terra".into());
    });
    let hello = attnx.await_command("hello", 1);
    let created = attnx.await_command("create", 1);
    let tools = hello["mcp"]["servers"]["attn"].clone();
    let url = tools["url"].as_str().unwrap();
    let address = url.strip_prefix("http://").unwrap();
    let (address, _) = address.split_once('/').expect(url);
    let token = tools["headers"]["Authorization"].as_str().unwrap();
    let call = |meta: Value| {
        let arguments = json!({"script": "return presence()"});
        let params = json!({"name": "attn_record", "arguments": arguments, "_meta": meta});
        mcp_response(address, "/mcp", token, &params).to_string()
    };

    let actor = created["actor"].clone();
    let answer = call(json!({"attn/actor": actor}));
    assert!(answer.contains(own.id.as_str()), "{answer}");
    let anchor = &actor["anchor"];
    let forged = [
        json!({}),
        json!({"attn/actor": {"session": own.id, "anchor": "another"}}),
        json!({"attn/actor": {"session": other, "anchor": anchor}}),
        json!({"attn/actor": {"session": other, "anchor": format!("chat/{other}")}}),
        json!({"attn/actor": {"session": "nobody", "anchor": anchor}}),
    ];
    for meta in forged {
        let answer = call(meta.clone());
        assert!(
            answer.contains("did not come from an open chat in profile"),
            "{meta}: {answer}"
        );
    }
}

#[test]
fn a_server_takes_a_new_key_and_goes_on_with_its_runs() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let (reply, held) = Reply::held(said("Coun"));
    w.model().answers("count the rows", vec![reply]);
    let (counts, names) = (idle_attnx_chat(&w, &app), idle_attnx_chat(&w, &app));
    let counting = says(&app, &counts, "count the rows");
    let asked = w.model().await_asked("count the rows", 1);
    assert!(asked.key.ends_with("sk-attnx"), "{asked:?}");
    let server = w.attnx_server();

    app.set(OPEN_AI, "sk-newer");
    w.settle();
    told(&app, &names, "name the tables", "Fine.");
    let asked = w.model().await_asked("name the tables", 1);
    assert!(asked.key.ends_with("sk-newer"), "{asked:?}");
    held.finish(said("ted."));
    rests(&app, &counting);
    assert_eq!(w.attnx_server(), server);
}

#[test]
fn a_new_attnx_takes_over_once_no_chat_is_at_work() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let (reply, held) = Reply::held(said("Coun"));
    w.model().answers("count the rows", vec![reply]);
    let chat = idle_attnx_chat(&w, &app);
    let counting = says(&app, &chat, "count the rows");
    w.model().await_asked("count the rows", 1);
    let before = w.attnx_server();

    let newer = w.path("newer-attnx");
    fs::copy(pinned_attnx(), &newer).unwrap();
    app.set("attnx_chat_executable", newer.to_str().unwrap());
    w.settle();
    assert_eq!(w.attnx_server(), before);

    held.finish(said("ted."));
    let chat = rests(&app, &counting);
    w.settle();
    told(&app, &chat, "and now?", "Fine.");
    assert_ne!(w.attnx_server(), before);
    let asked = w.model().await_asked("and now?", 1);
    assert!(asked.body.to_string().contains("ted."), "{asked:?}");
}

pub(crate) fn chat_on(
    home: &World,
    app: &App,
    outpost: &World,
    paired: &PairedOutpost,
    profile: &str,
) -> Session {
    let chat = home.spawn(app, "attnx", &outpost.path("shop"), |m| {
        m.kind = Some(SessionKind::Chat);
        m.model = Some("openai/gpt-6.1-terra".into());
        m.host = Some(paired.id.clone());
        m.profile_id = ProfileID::new(profile);
    });
    app.await_session(&chat, |s| s.state == SessionState::Idle)
}

#[test]
fn a_run_on_an_outpost_goes_on_while_the_attn_there_restarts_and_takes_a_new_key() {
    let mut outpost = World::with_attnx_server();
    with_server(&mut outpost);
    let mut home = World::with_attnx_server();
    let app = with_server(&mut home);
    let paired = home.pair_outpost(&app, "studio", &outpost);
    let (reply, held) = Reply::held(said("Forty"));
    outpost.model().answers("count the rows", vec![reply]);
    let chat = chat_on(&home, &app, &outpost, &paired, "");
    says(&app, &chat, "count the rows");
    outpost.model().await_asked("count the rows", 1);
    let server = outpost.attnx_server();

    paired.disconnect(&app, &mut outpost);
    app.set(OPEN_AI, "sk-newer");
    paired.reconnect(&app, &mut outpost);
    outpost.settle();
    assert_eq!(outpost.attnx_server(), server);
    let mut screen = app.watch_chat(chat.id.as_str());
    held.finish(said(" one."));
    screen.await_row(|row| row["_tag"] == "turn");
    let chat = app.await_session(chat.id.as_str(), |s| s.state == SessionState::Idle);
    told(&app, &chat, "and now?", "Fine.");
    let asked = outpost.model().await_asked("and now?", 1);
    assert!(asked.key.ends_with("sk-newer"), "{asked:?}");
    assert_eq!(outpost.attnx_server(), server);
}

#[test]
fn a_deleted_profile_leaves_each_outpost_also_one_that_connects_later() {
    let mut home = World::with_attnx_server();
    let app = with_server(&mut home);
    let work = create_profile(&app, "Work");
    let mut outposts = ["studio", "attic"].map(|name| {
        let mut outpost = World::with_attnx_server();
        with_server(&mut outpost);
        let paired = home.pair_outpost(&app, name, &outpost);
        (outpost, paired)
    });
    let work_app = home.app();
    select_profile(&work_app, work.id.as_str());
    let kept = outposts.each_ref().map(|(outpost, paired)| {
        told(
            &app,
            &chat_on(&home, &app, outpost, paired, ""),
            "hello",
            "Fine.",
        );
        let kept = outpost.attnx_databases();
        let of_work = chat_on(&home, &work_app, outpost, paired, work.id.as_str());
        told(&work_app, &of_work, "hello from work", "Fine.");
        assert_eq!(outpost.attnx_databases().len(), 2);
        home.client().unregister(of_work.id.as_str());
        kept
    });
    home.settle();
    let (away, road) = &mut outposts[1];
    road.disconnect(&app, away);

    let work = latest(&mut home, &work);
    let forgotten = outposts[0].0.pause_at("files-forgotten");
    delete_profile(&app, &work);
    drop(forgotten.held());
    outposts[0].0.settle();
    assert_eq!(outposts[0].0.attnx_databases(), kept[0]);
    assert_eq!(outposts[1].0.attnx_databases().len(), 2);

    let (away, road) = &mut outposts[1];
    let forgotten = away.pause_at("files-forgotten");
    road.reconnect(&app, away);
    drop(forgotten.held());
    away.settle();
    assert_eq!(away.attnx_databases(), kept[1]);
}

#[test]
fn a_chat_goes_on_from_an_earlier_message_without_what_came_after() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let chat = told(&app, &idle_attnx_chat(&w, &app), "count the rows", "Fine.");
    let chat = told(&app, &chat, "name the tables", "Fine.");
    let chat = told(&app, &chat, "drop the views", "Fine.");
    let server = w.attnx_server();

    app.go_back_in_chat(chat.id.as_str(), "count the rows", "list the indexes");
    let asked = w.model().await_asked("list the indexes", 1);
    let asked = asked.body.to_string();
    let shown = app.await_chat_row(chat.id.as_str(), "user: list the indexes");
    let working = app.await_state_after(&chat, |s| s.state == SessionState::Working);
    rests(&app, &working);
    assert!(asked.contains("count the rows"), "{asked}");
    for cut in ["name the tables", "drop the views"] {
        assert!(!asked.contains(cut), "{asked}");
    }
    let kept = ["user: count the rows", "assistant: Fine."];
    assert_eq!(shown[..3], [kept[0], kept[1], "user: list the indexes"]);
    assert_eq!(w.attnx_server(), server);
}

#[test]
fn a_call_waits_for_the_person_also_when_the_server_ends_meanwhile() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let call = called("call", "bash", &json!({"command": "echo forty > counted"}));
    w.model()
        .answers("count the rows", vec![Reply::Whole(call)]);
    let chat = w.spawn(&app, "attnx", &w.path("shop"), |m| {
        m.kind = Some(SessionKind::Chat);
        m.model = Some("openai/gpt-6.1-terra".into());
        m.yolo_mode = Some(false);
    });
    let chat = app.await_session(&chat, |s| s.state == SessionState::Idle);
    let mut screen = app.watch_chat(chat.id.as_str());
    let working = says(&app, &chat, "count the rows");
    let waits = |row: &Value| row["approval"]["state"] == "waiting";
    let call = screen.await_row(waits);
    let asks = app.await_state_after(&working, |s| s.state == SessionState::PendingApproval);
    let counted = w.path("shop").join("counted");
    assert!(!counted.exists());

    let linked = w.pause_at("attnx-server-linked");
    w.attnx_server().kill();
    drop(linked.held());
    linked.disarm();
    screen.await_row(waits);
    let approve = ChatApproveMessage {
        request_id: "approve".into(),
        session_id: chat.id.clone(),
        call: call["id"].as_str().unwrap().into(),
        choice: ChatApprovalChoice::Now,
        ..ChatApproveMessage::new()
    };
    let answers = |result: &ChatResultMessage| result.request_id == approve.request_id;
    let approved = app.request(&approve, "chat_result", answers);
    assert!(approved.success, "{approved:?}");
    rests(&app, &asks);
    assert_eq!(fs::read_to_string(counted).unwrap(), "forty\n");
}

#[test]
fn another_agents_screen_stays_after_it_ended() {
    let mut w = World::with_attnx_providers_beside(&[CLAUDE]);
    let app = with_server(&mut w);
    told(&app, &idle_attnx_chat(&w, &app), "how many?", "Fine.");
    let session = w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let terminal = app.terminal(&session);
    let run = w.launched(&session);
    app.type_line(&session, "push the image");
    run.prompted();
    run.reply("The registry refused the push. <!-- attn:state=idle -->");
    run.exit(1);
    app.await_event("session_exited", |e: &SessionExitedMessage| {
        e.session_id.as_str() == session
    });
    w.settle();

    let attach = AttachSessionMessage {
        id: terminal.clone(),
        ..AttachSessionMessage::new()
    };
    let shown: AttachResultMessage =
        app.request(&attach, "attach_result", |r: &AttachResultMessage| {
            r.id == terminal
        });
    let screen = shown.screen.map(|screen| screen.text).unwrap_or_default();
    assert!(screen.contains("refused the push"), "{screen:?}");
}
