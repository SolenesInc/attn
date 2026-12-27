use std::time::Duration;

use attn_testkit::{Answer, Daemon, Target, World};
use rune::Key;
use serde_json::{Value, json};

use super::chat_tile::{SESSION, change, chat_session, current, emit, press, start_as, timeline};

const COMPOSER: &str = "tile.c.chat.composer";

fn working() -> Value {
    json!({"status": "working", "since": 1, "model": {"harness": "opencode", "model": "script-code-mode"}})
}

fn asking(id: &str, entry: i64, subject: &str) -> Value {
    json!({"_tag": "call", "id": id, "entry": entry, "kind": "execute", "name": "Bash",
           "status": "running", "subject": subject, "summary": format!("Run {subject}?"),
           "approval": {"state": "waiting"}})
}

fn rows_with(calls: &[Value]) -> Value {
    let mut rows = vec![json!({"_tag": "user", "id": "u1", "entry": 1, "text": "Ship it"})];
    rows.extend(calls.iter().cloned());
    Value::Array(rows)
}

/// A chat whose agent waits on `calls`, shown on the desktop with nothing focused.
fn waiting_on(calls: &[Value]) -> World {
    let mut world = start_as(Daemon::scripted(), chat_session(None));
    emit(&mut world, 1, true, timeline(rows_with(calls), working()));
    world
}

fn card(id: &str) -> String {
    format!("tile.c.chat.card.{id}")
}

fn shows(world: &World, key: &str) -> bool {
    world
        .screen()
        .descendants(Target::key("tile.c"))
        .iter()
        .any(|node| node.key.as_deref() == Some(key))
}

fn approvals(world: &World) -> Vec<Value> {
    world
        .daemon
        .sent_of("chat_approve")
        .into_iter()
        .map(|mut sent| {
            sent.as_object_mut()
                .expect("a command is an object")
                .remove("request_id");
            sent
        })
        .collect()
}

fn approve(call: &str, choice: &str, words: Option<&str>) -> Value {
    let mut sent =
        json!({"cmd": "chat_approve", "session_id": SESSION, "call": call, "choice": choice});
    if let Some(words) = words {
        sent["words"] = json!(words);
    }
    sent
}

fn says(world: &World, words: &str) -> bool {
    world
        .screen()
        .descendants(Target::key("tile.c"))
        .iter()
        .any(|node| {
            [&node.name, &node.value, &node.description]
                .into_iter()
                .flatten()
                .any(|said| said.contains(words))
        })
}

#[test]
fn a_waiting_call_says_why_its_agent_left_it_to_the_person_only_when_the_agent_says() {
    let mut told = asking("c1", 2, "git push origin main");
    told["approval"]["reason"] =
        json!("Your auto mode rule: a push to main needs explicit confirmation.");
    let world = waiting_on(&[told, asking("c2", 3, "make deploy")]);
    let card_says = |id: &str, words: &str| {
        world
            .screen()
            .descendants(Target::key(card(id)))
            .iter()
            .any(|node| {
                node.name
                    .as_deref()
                    .is_some_and(|name| name.contains(words))
            })
    };
    assert!(
        card_says(
            "c1",
            "Why it asks: Your auto mode rule: a push to main needs explicit confirmation."
        ),
        "the card says what the agent said:\n{}",
        world.screen()
    );
    assert!(
        !card_says("c2", "Why it asks"),
        "a card whose agent said nothing has no line for it"
    );
}

#[test]
fn a_call_of_a_servers_tool_asks_by_the_servers_name_whatever_kind_its_agent_gives_it() {
    let mut deletes = asking("c1", 2, "");
    deletes["server"] = json!("github");
    deletes["summary"] = json!("delete_repo");
    let world = waiting_on(&[deletes]);
    assert!(says(&world, "Needs your OK · Use github"));
    assert!(says(&world, "delete_repo"));
}

#[test]
fn a_waiting_call_shows_its_card_and_return_allows_it_now_and_its_row_says_so() {
    let mut world = waiting_on(&[asking("c1", 2, "git push origin main")]);
    assert!(
        shows(&world, &card("c1")),
        "the waiting call is a card:\n{}",
        world.screen()
    );
    assert!(says(&world, "Needs your OK · Run a command"));
    assert!(says(&world, "Run git push origin main?"));

    press(&mut world, Key::Enter);
    assert_eq!(approvals(&world), [approve("c1", "now", None)]);

    change(
        &mut world,
        2,
        json!([["s", ["rows", 1, "approval"], {"state": "allowed", "choice": "now"}],
                                 ["s", ["rows", 1, "status"], "done"]]),
    );
    assert!(
        !shows(&world, &card("c1")),
        "an answered call is a row again"
    );
    assert!(says(&world, "you allowed it once"));
}

/// What the row carries of a waiting call: its subject cut to the first line and 240 characters, and its whole command.
fn asking_whole(id: &str, entry: i64, command: &str) -> Value {
    let first_line = command.lines().next().unwrap_or_default();
    let mut shown: String = first_line.chars().take(239).collect();
    if shown != first_line {
        shown.push('…');
    }
    let mut call = asking(id, entry, &shown);
    call["approval"]["command"] = json!(command);
    call
}

#[test]
fn a_waiting_call_draws_the_whole_command_return_allows() {
    let long = format!("echo {} && tail -n 1 notes", "x".repeat(300));
    let world = waiting_on(&[
        asking_whole("c1", 2, "git status\nrm -rf ~/work"),
        asking_whole("c2", 3, &long),
    ]);
    assert!(
        says(&world, "rm -rf ~/work"),
        "the card shows the line after the first:\n{}",
        world.screen()
    );
    assert!(
        says(&world, "&& tail -n 1 notes"),
        "the card shows the end of a command longer than its row's subject:\n{}",
        world.screen()
    );
}

#[test]
fn escape_refuses_the_waiting_call_instead_of_stopping_the_run() {
    let mut world = waiting_on(&[asking("c1", 2, "rm -rf build")]);
    press(&mut world, Key::Escape);
    assert_eq!(approvals(&world), [approve("c1", "refuse", None)]);
    assert!(
        world.daemon.sent_of("chat_stop").is_empty(),
        "Stop stays its own control"
    );
}

#[test]
fn r_opens_the_reason_line_and_return_there_refuses_with_its_words_which_the_row_shows() {
    let mut world = waiting_on(&[asking("c1", 2, "git push origin main")]);
    world.gesture(|app| app.type_text("r"));
    world.settle();
    assert_eq!(
        world
            .screen()
            .focused()
            .and_then(|node| node.key)
            .as_deref(),
        Some("tile.c.chat.reason"),
        "R gives the keyboard to the card's reason line"
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key(COMPOSER))
            .value
            .unwrap_or_default(),
        "",
        "R writes nothing to the composer"
    );
    world.gesture(|app| app.type_text("push to a branch instead"));
    world.settle();
    press(&mut world, Key::Enter);
    assert_eq!(
        approvals(&world),
        [approve("c1", "refuse", Some("push to a branch instead"))]
    );

    change(
        &mut world,
        2,
        json!([["s", ["rows", 1, "approval"], {"state": "refused", "choice": "refuse", "words": "push to a branch instead"}],
                                 ["s", ["rows", 1, "status"], "failed"]]),
    );
    assert!(
        says(&world, "Did not run"),
        "a refused call never ran:\n{}",
        world.screen()
    );
    assert!(says(&world, "you refused it"));
    assert!(says(&world, "You wrote: “push to a branch instead”"));
}

#[test]
fn tab_selects_the_next_waiting_card_from_the_oldest_and_comes_back_round() {
    let mut world = waiting_on(&[
        asking("c1", 2, "curl example.com"),
        asking("c2", 3, "make deploy"),
    ]);
    assert!(
        shows(&world, &card("c1")) && shows(&world, &card("c2")),
        "each waiting call is its own card"
    );
    press(&mut world, Key::Tab);
    press(&mut world, Key::Enter);
    press(&mut world, Key::Tab);
    press(&mut world, Key::Escape);
    assert_eq!(
        approvals(&world),
        [approve("c2", "now", None), approve("c1", "refuse", None)],
        "the oldest starts selected, and Tab selects the next and comes back round"
    );
}

#[test]
fn a_message_sent_while_a_call_waits_refuses_the_selected_call_with_the_message_as_its_words() {
    let mut world = waiting_on(&[
        asking("c1", 2, "curl example.com"),
        asking("c2", 3, "make deploy"),
    ]);
    assert!(says(
        &world,
        "Write to refuse with a reason, or answer on the card"
    ));
    assert_eq!(
        sends(&world),
        "Send",
        "a message goes now, as the refusal, so nothing is queued"
    );
    press(&mut world, Key::Tab);
    world.gesture(|app| app.type_text("deploy to staging first"));
    world.settle();
    assert_eq!(
        world
            .screen()
            .focused()
            .and_then(|node| node.key)
            .as_deref(),
        Some(COMPOSER)
    );
    press(&mut world, Key::Enter);
    assert_eq!(
        approvals(&world),
        [approve("c2", "refuse", Some("deploy to staging first"))]
    );
    assert!(
        world.daemon.sent_of("chat_send").is_empty(),
        "the message went as the refusal"
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key(COMPOSER))
            .value
            .unwrap_or_default(),
        ""
    );

    change(
        &mut world,
        2,
        json!([["s", ["rows", 1, "approval"], {"state": "refused", "choice": "refuse"}],
                                 ["s", ["rows", 2, "approval"], {"state": "refused", "choice": "refuse"}]]),
    );
    assert!(
        says(&world, "Message the chat"),
        "with no call waiting the composer talks again"
    );
    assert_eq!(sends(&world), "Steer", "and a working chat steers again");
}

fn row_in_hand(world: &World) -> Option<String> {
    world
        .screen()
        .get(Target::key("tile.c.chat"))
        .active_descendant
}

fn sends(world: &World) -> String {
    world
        .screen()
        .get(Target::key("tile.c.chat.send"))
        .name
        .unwrap_or_default()
}

#[test]
fn a_subagent_s_waiting_call_unfolds_its_parent_row_where_tab_selects_it_and_a_send_refuses_it() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_rows",
        [Answer::Rows(json!({"rows": [
            {"_tag": "call", "id": "c3", "entry": 3, "kind": "read", "name": "Read", "status": "done", "subject": "README.md"},
            asking("c4", 4, "git push"),
        ]}))],
    );
    let mut world = start_as(daemon, chat_session(None));
    let parent = json!({"_tag": "call", "id": "c2", "entry": 2, "kind": "agent", "name": "Agent", "status": "running",
                        "subject": "Push the branch", "calls": {"read": 1, "execute": 1}, "to": 4, "waiting": 1});
    emit(
        &mut world,
        1,
        true,
        timeline(
            rows_with(&[parent, asking("c5", 5, "make deploy")]),
            working(),
        ),
    );
    assert_eq!(
        world.daemon.sent_of("chat_rows")[0]["work"],
        json!("c2"),
        "a row whose subagent waits reads its calls unasked"
    );
    assert!(
        shows(&world, &card("c4")),
        "the held call's card stands in its parent row:\n{}",
        world.screen()
    );

    for _ in 0..6 {
        if row_in_hand(&world).as_deref() == Some(&format!("chat.{SESSION}.c2")[..]) {
            break;
        }
        press(&mut world, Key::Up);
    }
    assert_eq!(row_in_hand(&world), Some(format!("chat.{SESSION}.c2")));
    press(&mut world, Key::Text(" ".into()));
    assert!(
        shows(&world, &card("c4")) && says(&world, "Needs your OK"),
        "a row whose subagent waits will not fold its card away:\n{}",
        world.screen()
    );
    press(&mut world, Key::Enter);
    assert!(
        approvals(&world).is_empty(),
        "with another row in hand, Return is that row's"
    );
    press(&mut world, Key::Escape);

    press(&mut world, Key::Tab);
    press(&mut world, Key::Tab);
    world.gesture(|app| app.type_text("not from a subagent"));
    world.settle();
    press(&mut world, Key::Enter);
    assert_eq!(
        approvals(&world),
        [approve("c4", "refuse", Some("not from a subagent"))],
        "the held call above starts selected, Tab selects the next card and comes back"
    );
}

#[test]
fn a_chat_whose_call_waits_draws_nothing_while_it_waits_where_a_working_chat_ticks_its_clock() {
    let mut world = start_as(Daemon::scripted(), chat_session(None));
    emit(
        &mut world,
        1,
        true,
        timeline(
            rows_with(&[json!({"_tag": "call", "id": "c1", "entry": 2,
        "kind": "execute", "name": "Bash", "status": "running", "subject": "make"})]),
            working(),
        ),
    );
    assert!(
        !world.runtime_is_at_rest(),
        "a working chat counts its seconds"
    );

    change(
        &mut world,
        2,
        json!([["s", ["rows", 1, "approval"], {"state": "waiting"}]]),
    );
    assert!(shows(&world, &card("c1")));
    assert!(says(&world, "Needs your OK"));
    world.advance(Duration::from_secs(1));
    world.settle();
    assert!(
        world.runtime_is_at_rest(),
        "once the clock's last tick has passed, a card that waits asks for no frame and sets no wake"
    );
    press(&mut world, Key::Tab);
    assert!(
        world.runtime_is_at_rest(),
        "nor does selecting another card"
    );
}

fn asking_lasting(id: &str, entry: i64, command: &str, lasting: Value) -> Value {
    let mut call = asking(id, entry, command);
    let mut approval = lasting;
    approval["state"] = json!("waiting");
    approval["command"] = json!(command);
    call["approval"] = approval;
    call
}

fn push_to_main() -> Value {
    asking_lasting(
        "c1",
        2,
        "git push origin main",
        json!({"commands": [["git", "push", "origin", "main"]],
               "choices": [[0], [4], [3], [2], [1]], "pick": 3}),
    )
}

fn approve_lasting(call: &str, choice: &str, patterns: &[&str]) -> Value {
    let mut sent = approve(call, choice, None);
    sent["patterns"] = json!(patterns);
    sent
}

fn pattern_line(world: &World) -> String {
    world
        .screen()
        .find(Target::key("tile.c.chat.card.c1.pattern"))
        .and_then(|node| node.name)
        .unwrap_or_default()
}

fn press_alt(world: &mut World, key: Key) {
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key,
            mods: rune::Mods {
                alt: true,
                ..rune::Mods::default()
            },
        })
    });
    world.settle();
}

#[test]
fn arrows_move_the_card_s_pattern_and_alt_return_keeps_the_shown_one_for_this_session() {
    let mut world = waiting_on(&[push_to_main()]);
    assert!(shows(&world, "tile.c.chat.card.session") && shows(&world, "tile.c.chat.card.always"));
    assert!(
        pattern_line(&world).contains("git push *"),
        "the card starts on the judge's pick:\n{}",
        world.screen()
    );

    press(&mut world, Key::Right);
    assert!(
        pattern_line(&world).contains("git *"),
        "→ widens the pattern a word"
    );
    press(&mut world, Key::Left);
    press(&mut world, Key::Left);
    assert!(pattern_line(&world).contains("git push origin *"));
    for _ in 0..3 {
        press(&mut world, Key::Left);
    }
    assert!(
        pattern_line(&world).contains("git push origin main")
            && !pattern_line(&world).contains('*'),
        "← stops at the exact command"
    );
    press(&mut world, Key::Right);
    press(&mut world, Key::Right);
    world.advance(Duration::from_secs(1));
    world.settle();
    assert!(
        world.runtime_is_at_rest(),
        "a moved pattern asks for no frame and sets no wake"
    );
    press_alt(&mut world, Key::Enter);
    assert_eq!(
        approvals(&world),
        [approve_lasting("c1", "session", &["git push origin *"])],
        "Option-Return keeps for this session the pattern the card shows"
    );
}

#[test]
fn clicking_always_keeps_every_shown_pattern_once_for_every_chat() {
    let compound = asking_lasting(
        "c1",
        2,
        "make a && make b && git push",
        json!({"commands": [["make", "a"], ["make", "b"], ["git", "push"]],
               "choices": [[0, 0, 0], [2, 2, 2], [1, 1, 1]], "pick": 2}),
    );
    let mut world = waiting_on(&[compound]);
    assert!(
        pattern_line(&world).contains("make *, git *"),
        "{}",
        pattern_line(&world)
    );
    world
        .automate(
            "press",
            json!({"target": {"key": "tile.c.chat.card.always"}}),
        )
        .expect("Always is a button");
    world.settle();
    assert_eq!(
        approvals(&world),
        [approve_lasting("c1", "always", &["make *", "git *"])]
    );
}

#[test]
fn a_call_the_reader_cannot_read_offers_no_pattern_and_no_lasting_choice() {
    let mut world = waiting_on(&[asking_lasting(
        "c1",
        2,
        "echo $(cat secret)",
        json!({"commands": [], "choices": []}),
    )]);
    assert!(shows(&world, &card("c1")));
    assert!(!shows(&world, "tile.c.chat.card.session"));
    assert!(!shows(&world, "tile.c.chat.card.always"));
    assert!(!shows(&world, "tile.c.chat.card.c1.pattern"));
    press_alt(&mut world, Key::Enter);
    press(&mut world, Key::Right);
    assert!(
        approvals(&world).is_empty(),
        "Option-Return keeps nothing it cannot read"
    );
}

#[test]
fn a_tool_wide_choice_reads_as_every_call_of_the_tool() {
    let mut edit = asking("c1", 2, "src/main.rs");
    edit["kind"] = json!("edit");
    edit["name"] = json!("Edit");
    edit["approval"] = json!({"state": "waiting", "commands": [[]], "choices": [[0]], "pick": 0});
    let mut world = waiting_on(&[edit]);
    assert!(pattern_line(&world).contains("every Edit call"));
    press_alt(&mut world, Key::Enter);
    assert_eq!(approvals(&world), [approve_lasting("c1", "session", &[""])]);
}

#[test]
fn the_card_shows_the_whole_command_beyond_the_row_s_first_line() {
    let world = waiting_on(&[asking_lasting(
        "c1",
        2,
        "git commit -m done\ngit push --force origin main",
        json!({}),
    )]);
    assert!(
        says(&world, "git push --force origin main"),
        "a line past the subject shows before anyone allows it:\n{}",
        world.screen()
    );
}

fn rule(id: &str, pattern: &str) -> Value {
    json!({"id": id, "tool": "Bash", "pattern": pattern, "scope": "session",
           "made_in": SESSION, "made_at": "2026-12-20T10:00:00Z"})
}

fn answered_for_this_session() -> Value {
    let mut call = asking("c1", 2, "make a && make b");
    call["status"] = json!("done");
    call["approval"] =
        json!({"state": "allowed", "choice": "session", "rule": rule("rule-1", "make a")});
    call
}

#[test]
fn an_answer_that_made_rules_says_they_are_in_force_and_revoke_ends_them_all() {
    let daemon = Daemon::scripted();
    let listed = std::sync::Arc::new(std::sync::Mutex::new(vec![
        rule("rule-1", "make a"),
        rule("rule-2", "make b"),
    ]));
    let read = listed.clone();
    daemon.on("approval_rules", move |r| {
        json!({"event": "chat_result", "request_id": r["request_id"], "success": true,
               "rules": *read.lock().unwrap()})
    });
    let revoked = listed.clone();
    daemon.on("approval_rule_revoke", move |r| {
        revoked.lock().unwrap().retain(|rule| rule["id"] != r["id"]);
        json!({"event": "chat_result", "request_id": r["request_id"], "success": true})
    });
    let mut world = start_as(daemon, chat_session(None));
    emit(
        &mut world,
        1,
        true,
        timeline(rows_with(&[answered_for_this_session()]), working()),
    );
    assert!(says(&world, "you allowed it for this session"));
    assert!(
        says(&world, "Allows make a, make b in this session") && says(&world, "In force"),
        "{}",
        world.screen()
    );

    world
        .automate("press", json!({"target": {"key": "tile.c.chat.revoke.c1"}}))
        .expect("Revoke is a button");
    world.settle();
    let ids: Vec<Value> = (world.daemon.sent_of("approval_rule_revoke").iter())
        .map(|sent| sent["id"].clone())
        .collect();
    assert_eq!(ids, [json!("rule-1"), json!("rule-2")]);
    assert!(says(&world, "No longer in force"), "{}", world.screen());
    assert!(!shows(&world, "tile.c.chat.revoke.c1"));
}

#[test]
fn a_chat_shown_again_reads_the_rules_so_one_kept_elsewhere_is_in_force() {
    let daemon = Daemon::scripted();
    let listed = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let read = listed.clone();
    daemon.on("approval_rules", move |r| {
        json!({"event": "chat_result", "request_id": r["request_id"], "success": true,
               "rules": *read.lock().unwrap()})
    });
    let mut world = start_as(daemon, chat_session(None));
    let answered = || timeline(rows_with(&[answered_for_this_session()]), working());
    emit(&mut world, 1, true, answered());
    assert!(says(&world, "No longer in force"), "{}", world.screen());

    *listed.lock().unwrap() = vec![rule("rule-1", "make a")];
    current(&mut world, "work/desktop_2", 2);
    current(&mut world, "work/desktop_1", 3);
    emit(&mut world, 1, true, answered());
    assert!(
        says(&world, "In force") && shows(&world, "tile.c.chat.revoke.c1"),
        "a rule kept while the chat was away shows once it is back:\n{}",
        world.screen()
    );
}

#[test]
fn return_on_a_card_out_of_sight_brings_it_into_sight_and_a_second_return_answers_it() {
    let mut rows = vec![asking("c1", 2, "git push origin main")];
    rows.extend((3..80).map(|entry| {
        json!({"_tag": "assistant", "id": format!("a{entry}"), "entry": entry,
               "text": format!("Line {entry} of a long answer that keeps the chat scrolled away.")})
    }));
    let mut world = waiting_on(&rows);
    press(&mut world, Key::Enter);
    assert!(
        approvals(&world).is_empty(),
        "⏎ never allows a call the person cannot see"
    );
    press(&mut world, Key::Enter);
    assert_eq!(approvals(&world), [approve("c1", "now", None)]);
}

fn tall_asking_call(id: &str, entry: i64) -> Value {
    let command = (1..=30)
        .map(|i| format!("echo line-{i} && echo detail-{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut call = asking_whole(id, entry, &command);
    call["approval"]["commands"] = json!([["echo", "line-1"]]);
    call["approval"]["choices"] = json!([[0], [1]]);
    call["approval"]["pick"] = json!(1);
    call
}

fn chat_with_tall_waiting_card() -> World {
    let mut rows: Vec<Value> = (2..20)
        .map(|entry| {
            json!({"_tag": "assistant", "id": format!("before-{entry}"), "entry": entry,
                   "text": format!("Earlier message {entry} before the approval card.")})
        })
        .collect();
    rows.push(tall_asking_call("c1", 20));
    rows.extend((21..80).map(|entry| {
        json!({"_tag": "assistant", "id": format!("after-{entry}"), "entry": entry,
               "text": format!("Later message {entry} below the approval card.")})
    }));
    let mut world = waiting_on(&rows);
    world.resize((1200.0, 500.0));
    world.settle();
    world
}

fn wheel_chat(world: &mut World, dy: f64) {
    let [vx, vy, _, vh] = world.rect("tile.c.chat");
    world.gesture(|app| {
        app.runtime
            .wheel((vx + 16.0) as f32, (vy + vh / 2.0) as f32, dy as f32)
    });
    world.settle();
}

fn assert_tall_card_controls_in_view(world: &mut World, label: &str) {
    let view = world.rect("tile.c.chat");
    let (view_top, view_bottom) = (view[1], view[1] + view[3]);
    let card_rect = world.rect(&card("c1"));
    let now_rect = world.rect("tile.c.chat.card.now");
    let pattern_rect = world.rect("tile.c.chat.card.c1.pattern");
    assert!(
        card_rect[1] + card_rect[3] <= view_bottom + 0.5
            && now_rect[1] >= view_top - 0.5
            && now_rect[1] + now_rect[3] <= view_bottom + 0.5
            && pattern_rect[1] + pattern_rect[3] <= view_bottom + 0.5
            && now_rect[1] - view_top
                >= (view[3] - (card_rect[1] + card_rect[3] - now_rect[1])) * 0.5 - 0.5,
        "{label}: card={card_rect:?} now={now_rect:?} pattern={pattern_rect:?} view={view:?}"
    );
}

#[test]
fn return_and_alt_return_on_a_tall_card_peeking_at_the_bottom_scroll_it_in_instead_of_approving() {
    let mut world = chat_with_tall_waiting_card();
    let view = world.rect("tile.c.chat");
    let (view_top, view_bottom) = (view[1], view[1] + view[3]);

    press(&mut world, Key::Tab);
    let rect = world.rect(&card("c1"));
    assert!(
        rect[3] > view[3],
        "expected a card taller than the viewport: card={rect:?} view={view:?}"
    );
    let target_y = view_bottom - 16.0;
    wheel_chat(&mut world, target_y - rect[1]);
    let peeking = world.rect(&card("c1"));
    assert!(
        peeking[1] > view_top && peeking[1] < view_bottom && peeking[1] + peeking[3] > view_bottom,
        "card should peek at the bottom edge: card={peeking:?} view={view:?}"
    );

    press_alt(&mut world, Key::Enter);
    assert!(
        approvals(&world).is_empty(),
        "Option-Return must not approve a tall card whose command and buttons are below the viewport"
    );
    assert_tall_card_controls_in_view(
        &mut world,
        "Option-Return must scroll the peeking card's command and buttons into view",
    );

    let after_alt = world.rect(&card("c1"));
    wheel_chat(&mut world, target_y - after_alt[1]);
    let peeking_again = world.rect(&card("c1"));
    assert!(
        peeking_again[1] > view_top
            && peeking_again[1] < view_bottom
            && peeking_again[1] + peeking_again[3] > view_bottom,
        "card should peek at the bottom edge again: card={peeking_again:?} view={view:?}"
    );

    press(&mut world, Key::Enter);
    assert!(
        approvals(&world).is_empty(),
        "⏎ must not approve a tall card peeking at the bottom edge"
    );
    assert_tall_card_controls_in_view(
        &mut world,
        "⏎ must scroll the peeking card's command and buttons into view",
    );

    let now_before_top_peek = world.rect("tile.c.chat.card.now");
    wheel_chat(&mut world, (view_top + 4.0) - now_before_top_peek[1]);
    let now_at_top = world.rect("tile.c.chat.card.now");
    assert!(
        now_at_top[1] >= view_top && now_at_top[1] <= view_top + 12.0,
        "only the buttons should sit near the top edge with the command scrolled above: now={now_at_top:?} view={view:?}"
    );
    press(&mut world, Key::Enter);
    assert!(
        approvals(&world).is_empty(),
        "⏎ must not approve a tall card when the command above its buttons is scrolled off-screen"
    );
    assert_tall_card_controls_in_view(
        &mut world,
        "⏎ must scroll the command back into view above the buttons",
    );

    press(&mut world, Key::Enter);
    assert_eq!(approvals(&world), [approve("c1", "now", None)]);
}

#[test]
fn return_on_a_tall_card_spanning_the_viewport_scrolls_it_in_and_the_next_return_approves() {
    let mut world = chat_with_tall_waiting_card();
    let view = world.rect("tile.c.chat");
    let (view_top, view_bottom) = (view[1], view[1] + view[3]);

    assert!(
        !shows(&world, &card("c1")),
        "c1 should start unmounted above the viewport"
    );
    press(&mut world, Key::Enter);
    assert!(
        approvals(&world).is_empty(),
        "⏎ on an unmounted tall card must scroll it in rather than approving"
    );
    assert_tall_card_controls_in_view(
        &mut world,
        "⏎ on an unmounted tall card must land with its command and buttons in view",
    );

    let rect = world.rect(&card("c1"));
    assert!(
        rect[3] > view[3],
        "expected a card taller than the viewport: card={rect:?} view={view:?}"
    );
    let target_y = view_top - 24.0;
    wheel_chat(&mut world, target_y - rect[1]);
    let spanning = world.rect(&card("c1"));
    assert!(
        spanning[1] < view_top - 1.0 && spanning[1] + spanning[3] > view_bottom + 1.0,
        "card should span the viewport: card={spanning:?} view={view:?}"
    );

    press(&mut world, Key::Enter);
    assert!(
        approvals(&world).is_empty(),
        "first ⏎ on a spanning card should scroll it in rather than approving"
    );
    let scrolled = world.rect(&card("c1"));
    assert!(
        (scrolled[1] - spanning[1]).abs() > 1.0,
        "first ⏎ must move a spanning card: before={spanning:?} after={scrolled:?} view={view:?}"
    );
    assert_tall_card_controls_in_view(
        &mut world,
        "first ⏎ must scroll the spanning card's command and buttons into view",
    );
    world.advance(Duration::from_secs(1));
    world.settle();
    assert!(
        world.runtime_is_at_rest(),
        "after scrolling a tall card into view, the waiting chat stays at rest"
    );

    press(&mut world, Key::Enter);
    assert_eq!(approvals(&world), [approve("c1", "now", None)]);
}
