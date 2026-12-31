use attn_protocol::{
    Ask, AsksUpdatedMessage, GardenPlotReadMessage, GardenSeedsUpdatedMessage, InitialStateMessage,
    Profile, ProfileID, Seed, SeedAnswer, SeedEdge, SeedResult, SeedWaitView, Session,
    SessionStateChangedMessage, SessionUnregisteredMessage,
};
use attn_testkit::{Daemon, Target, World};
use serde_json::{Value, json};

use super::bots::{bot, bot_desktop, bot_session, the_bots_module, with_bots};
use super::chat_tile::focused;

const BOT_CHAT: &str = "s-iris";

fn seed(id: &str, title: &str, agent: &str, pulse: &str) -> Seed {
    Seed {
        id: id.into(),
        profile_id: ProfileID::new("work"),
        title: title.into(),
        status: "growing".into(),
        pulse: Some(pulse.into()),
        last_execution_id: Some(attn_protocol::SessionID::new(agent)),
        created_at: format!("2026-12-28T10:00:00.{}Z", id.len()),
        state_changed_at: "2026-12-28T10:00:00Z".into(),
        ..Seed::default()
    }
}

fn part(id: &str, title: &str, agent: &str, pulse: &str) -> Seed {
    Seed {
        edges: vec![SeedEdge {
            kind: "part-of".into(),
            to: "s-jobs".into(),
        }],
        ..seed(id, title, agent, pulse)
    }
}

fn harvested(seed: Seed, reason: &str, at: &str) -> Seed {
    Seed {
        status: "harvested".into(),
        reason: Some(reason.into()),
        state_changed_at: at.into(),
        ..seed
    }
}

fn worker(id: &str, state: &str, seed: &str) -> Session {
    Session {
        id: attn_protocol::SessionID::new(id),
        label: id.into(),
        agent: "claude".into(),
        kind: attn_protocol::SessionKind::Terminal,
        profile_id: ProfileID::new("work"),
        directory: "/notebook/bots/iris".into(),
        state: attn_protocol::SessionState::from_wire(state),
        seed_id: Some(seed.into()),
        dispatcher_session_id: Some(attn_protocol::SessionID::new(BOT_CHAT)),
        hidden: Some(true),
        ..Session::default()
    }
}

fn line(seed: &str, text: &str) -> Value {
    json!({"_tag": "card", "id": format!("card/workers/{seed}"), "entry": 3, "module": "bots", "screen": "workers",
           "subject": {"seed": seed, "session": BOT_CHAT}, "text": text})
}

fn said(id: &str, text: &str, entry: usize) -> Value {
    json!({"_tag": "assistant", "id": id, "entry": entry, "text": text})
}

fn garden(seeds: &[Seed]) -> GardenSeedsUpdatedMessage {
    GardenSeedsUpdatedMessage {
        profile_id: ProfileID::new("work"),
        total: seeds.len() as i64,
        seeds: seeds.to_vec(),
        ..GardenSeedsUpdatedMessage::new()
    }
}

fn deliver(world: &mut World, seq: i64, rows: &[Value]) {
    world.daemon.deliver(
        &format!("wire-client/{BOT_CHAT}"),
        seq,
        true,
        &json!([{"_tag": "timeline", "timeline": {"conversation": "c1", "rows": rows, "state": {}}}]),
    );
}

fn chat_of(seeds: &[Seed], workers: Vec<Session>, rows: &[Value]) -> World {
    let daemon = Daemon::scripted().state(home_of(seeds, workers));
    let mut world = World::start_sized(daemon, (1400.0, 900.0));
    world.daemon.emit(the_bots_module());
    world.open_desktop();
    deliver(&mut world, 1, rows);
    world.settle();
    world
}

/// What a daemon tells an app that connects.
fn home_of(seeds: &[Seed], workers: Vec<Session>) -> InitialStateMessage {
    let mut sessions = vec![bot_session(BOT_CHAT, "iris", "Iris", "idle")];
    sessions.extend(workers);
    with_bots(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/desktop_1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![bot_desktop(BOT_CHAT, "Iris", &[], 1)]),
            sessions: Some(sessions),
            bots: Some(vec![bot("iris", "Iris", BOT_CHAT)]),
            seeds: Some(seeds.to_vec()),
            seeds_total: Some(seeds.len() as i64),
            ..InitialStateMessage::new()
        },
        true,
    )
}

fn eight(states: [&str; 8]) -> (Vec<Seed>, Vec<Session>) {
    let titles = [
        "Packing list",
        "Weekly notes file",
        "Reading list",
        "Tap letter draft",
        "Delete 2023 backups",
        "Photo storage plan",
        "Kitchen paint",
        "Party invitation",
    ];
    let mut seeds = vec![seed("s-jobs", "Eight small jobs", BOT_CHAT, "")];
    let mut workers = Vec::new();
    for (n, (title, state)) in titles.into_iter().zip(states).enumerate() {
        let (id, agent) = (format!("s-part{n}"), format!("w{n}"));
        let mut part = part(&id, title, &agent, &format!("At step {n}"));
        part.created_at = format!("2026-12-28T10:00:0{n}Z");
        seeds.push(part);
        let over = match state {
            "done" => Some("harvested"),
            "failed" => Some("withered"),
            _ => None,
        };
        if let (Some(status), Some(part)) = (over, seeds.last_mut()) {
            part.status = status.into();
        }
        workers.push(worker(&agent, over.map_or(state, |_| "idle"), &id));
    }
    (seeds, workers)
}

fn find(world: &World, key: &str) -> Option<String> {
    let node = world.screen().find(Target::key(key.to_owned()))?;
    node.name.or(node.value)
}

fn head(world: &World) -> Option<String> {
    find(world, "line.head")
}

fn click(world: &mut World, key: &str) {
    world.gesture(|app| app.click(Target::key(key.to_owned())));
    world.settle();
}

fn in_line_of(request: &str, part: &str) -> String {
    format!("tile.s-iris:card:workers:{request}:{part}")
}

fn tab_to(world: &mut World, key: &str) {
    tab_to_in(world, "s-jobs", key);
}

fn tab_to_in(world: &mut World, request: &str, key: &str) {
    let mut stops = Vec::new();
    loop {
        world.gesture(|app| app.press("tab"));
        let stop = focused(world);
        if stop == Some(in_line_of(request, key)) {
            return;
        }
        assert!(!stops.contains(&stop), "Tab never reaches {key}: {stops:?}");
        stops.push(stop);
    }
}

fn opened(world: &World) -> Vec<(String, String)> {
    let named =
        |request: &Value, field: &str| request[field].as_str().unwrap_or_default().to_owned();
    (world.daemon.sent_of("desktop_show_session").iter())
        .map(|request| {
            (
                named(request, "session_id"),
                named(request, "beside_session_id"),
            )
        })
        .collect()
}

#[test]
fn the_line_of_a_worker_that_stays_open_shrinks_after_each_closing_message() {
    let (mut world, done) = finished_lone_worker();
    comes_back_and_finishes_again(&mut world, &done, || worker("w1", "idle", "s-guide"));
}

#[test]
fn the_line_of_a_worker_that_attn_closes_shrinks_after_each_closing_message() {
    let (mut world, done) = finished_lone_worker();
    world.daemon.emit(SessionUnregisteredMessage {
        session: worker("w1", "idle", "s-guide"),
        ..SessionUnregisteredMessage::new()
    });
    world.settle();
    assert_eq!(head(&world).as_deref(), Some("Done, Guide to Lisbon"));
    comes_back_and_finishes_again(&mut world, &done, || worker("w1", "launching", "s-guide"));
}

const CAME_OF_IT: &str = "Done, Guide to Lisbon, guide.md: three days on foot";

/// A worker that harvested its seed while its bot was in another run, up to when the user read the closing message.
fn finished_lone_worker() -> (World, Seed) {
    let guide = seed("s-guide", "Guide to Lisbon", "w1", "Reading about trams");
    let mut world = chat_of(
        std::slice::from_ref(&guide),
        vec![worker("w1", "working", "s-guide")],
        &[
            said("a1", "I'm starting on the guide.", 1),
            line("s-guide", "Guide to Lisbon"),
        ],
    );
    shows(&mut world, "Working, Guide to Lisbon, Reading about trams");
    let pulsed = Seed {
        pulse: Some("Writing guide.md".into()),
        ..guide
    };
    world.daemon.emit(garden(std::slice::from_ref(&pulsed)));
    shows(&mut world, "Working, Guide to Lisbon, Writing guide.md");

    let done = harvested(
        pulsed,
        "guide.md: three days on foot\nAll sources are at its end.",
        "2026-12-28T10:30:00Z",
    );
    in_a_run(&mut world, "2026-12-28T10:05:00Z");
    let asked = plots_asked(&world);
    world.daemon.emit(garden(&[]));
    plot_is_read(&mut world, asked, &done, untold());
    shows(&mut world, "Working, Guide to Lisbon, Writing guide.md");
    worker_is(&mut world, worker("w1", "idle", "s-guide"));
    shows(&mut world, CAME_OF_IT);
    reads_the_closing_message(&mut world, &done, "2026-12-28T10:3");
    (world, done)
}

/// The bot's run from before the result ends and is read, then the one that got the result.
fn reads_the_closing_message(world: &mut World, done: &Seed, minutes: &str) {
    let at = |minute: u8| format!("{minutes}{minute}:00.5Z");
    let asked = plots_asked(world);
    bot_is(world, settled_at(&at(1)));
    plot_is_read(world, asked, done, untold());
    stays(world, CAME_OF_IT, "the bot has told nothing of the result");

    let asked = plots_asked(world);
    in_a_run(world, &at(1));
    plot_is_read(world, asked, done, untold());
    stays(world, CAME_OF_IT, "the closing message is not written");
    let owed = |at: &str| Session {
        turn_owed: Some(true),
        ..settled_at(at)
    };
    let asked = plots_asked(world);
    bot_is(world, owed(&at(1)));
    let told = SeedResult {
        told_at: Some(at(2)),
        ..untold()
    };
    plot_is_read(world, asked, done, told);
    stays(world, CAME_OF_IT, "the closing message is not read");
    bot_is(world, settled_at(&at(3)));
    shows(world, "Done, Guide to Lisbon");
    bot_is(world, owed(&at(3)));
    stays(
        world,
        "Done, Guide to Lisbon",
        "a later message changes nothing",
    );
}

fn comes_back_and_finishes_again(world: &mut World, done: &Seed, back: impl Fn() -> Session) {
    in_a_run(world, "2026-12-28T10:33:00.5Z");
    worker_is(world, back());
    let asked = plots_asked(world);
    worker_is(world, worker("w1", "working", "s-guide"));
    shows(world, "Working, Guide to Lisbon, Writing guide.md");
    plot_is_read(world, asked, done, untold());
    worker_is(world, worker("w1", "idle", "s-guide"));
    shows(world, CAME_OF_IT);
    reads_the_closing_message(world, done, "2026-12-28T10:4");
}

fn shows(world: &mut World, label: &str) {
    world.settle_until(label, |world| head(world).as_deref() == Some(label));
}

fn stays(world: &mut World, label: &str, why: &str) {
    world.settle();
    assert_eq!(head(world).as_deref(), Some(label), "{why}");
}

fn plots_asked(world: &World) -> usize {
    world.daemon.sent_of("garden_plot_get").len()
}

fn untold() -> SeedResult {
    SeedResult {
        reader: Some(attn_protocol::SessionID::new(BOT_CHAT)),
        ..SeedResult::default()
    }
}

/// Answers the app once it has asked for the plot more often than `asked` times.
fn plot_is_read(world: &mut World, asked: usize, seed: &Seed, result: SeedResult) {
    world.settle_until("the app asks for the plot again", |world| {
        plots_asked(world) > asked
    });
    world.daemon.emit(GardenPlotReadMessage {
        seed_id: seed.id.clone(),
        seeds: vec![seed.clone()],
        results: Some(vec![SeedResult {
            seed_id: seed.id.clone(),
            ..result
        }]),
        ..GardenPlotReadMessage::new()
    });
    world.settle();
}

fn worker_is(world: &mut World, session: Session) {
    world.daemon.emit(SessionStateChangedMessage {
        session,
        ..SessionStateChangedMessage::new()
    });
}

fn in_a_run(world: &mut World, settled: &str) {
    bot_is(
        world,
        Session {
            state: attn_protocol::SessionState::Working,
            ..settled_at(settled)
        },
    );
}

fn bot_is(world: &mut World, bot: Session) {
    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            state: bot.state,
            turn_owed: bot.turn_owed,
            turn_settled_at: bot.turn_settled_at,
            ..bot_session(BOT_CHAT, "iris", "Iris", "idle")
        },
        ..SessionStateChangedMessage::new()
    });
}

fn settled_at(at: &str) -> Session {
    Session {
        state: attn_protocol::SessionState::Idle,
        turn_settled_at: Some(at.into()),
        ..Session::default()
    }
}

#[test]
fn a_closed_line_shows_who_needs_somebody_and_the_keyboard_opens_the_rows_and_a_worker_beside_the_chat()
 {
    let (seeds, workers) = eight([
        "working",
        "working",
        "idle",
        "idle",
        "waiting_input",
        "working",
        "working",
        "working",
    ]);
    let mut world = chat_of(
        &seeds,
        workers,
        &[
            said("a1", "I've started all eight.", 1),
            line("s-jobs", "Eight small jobs"),
        ],
    );
    world.daemon.emit(AsksUpdatedMessage {
        profile_id: ProfileID::new("work"),
        asks: vec![Ask {
            id: "a-backups".into(),
            session_id: attn_protocol::SessionID::new("w4"),
            subject: "Delete the backups?".into(),
            created_at: "2026-12-28T10:00:00Z".into(),
            ..Ask::default()
        }],
        ..AsksUpdatedMessage::new()
    });
    world.settle_until("the line shows the request", |world| {
        head(world).as_deref() == Some("Working, Eight small jobs, 0 of 8 done, Show workers")
    });
    assert_eq!(
        find(&world, "line.worker.s-part4").as_deref(),
        Some("Needs you, Delete 2023 backups, At step 4")
    );
    assert_eq!(find(&world, "line.worker.s-part0"), None);

    tab_to(&mut world, "line.head");
    world.gesture(|app| app.press("space"));
    world.settle_until("the rows show", |world| {
        find(world, "line.worker.s-part0").as_deref() == Some("Working, Packing list, At step 0")
    });
    tab_to(&mut world, "line.worker.s-part0");
    world.gesture(|app| app.press("space"));
    world.settle();
    assert_eq!(opened(&world), [("w0".to_owned(), BOT_CHAT.to_owned())]);
}

#[test]
fn a_worker_shows_the_newest_answer_of_its_bot_and_the_keyboard_unfolds_the_earlier_ones() {
    let guide = seed("s-guide", "Guide to Lisbon", "w1", "Writing guide.md");
    let rows = [
        said("a1", "I'm starting on the guide.", 1),
        line("s-guide", "Guide to Lisbon"),
    ];
    let workers = vec![worker("w1", "working", "s-guide")];
    let mut world = chat_of(std::slice::from_ref(&guide), workers, &rows);
    let answer = |question: &str, answer: &str, by: Option<&str>| SeedAnswer {
        seed_id: "s-guide".into(),
        question: question.into(),
        answer: answer.into(),
        answered_by: by.map(Into::into),
        reason: Some("Your notes say so.".into()),
        answered_at: "2026-12-28T10:05:00Z".into(),
    };
    world.daemon.emit(GardenPlotReadMessage {
        seed_id: "s-guide".into(),
        seeds: vec![guide],
        answers: Some(vec![
            answer("How many days?", "Three", Some("Iris")),
            answer("May I book the hotel?", "No", None),
            answer("On foot or by tram?", "On foot", Some("Iris")),
        ]),
        ..GardenPlotReadMessage::new()
    });
    let shown = |world: &World| {
        ["Iris: On foot", "Iris: Three", "No"].map(|said| {
            (world.screen().descendants(Target::key("tile.p-bot")).iter()).any(|node| {
                node.name.as_deref() == Some(said) || node.value.as_deref() == Some(said)
            })
        })
    };
    world.settle_until("the newest answer of the bot shows", |world| {
        shown(world) == [true, false, false]
    });

    tab_to_in(&mut world, "s-guide", "line.head");
    tab_to_in(&mut world, "s-guide", "line.earlier.s-guide");
    world.gesture(|app| app.press("space"));
    world.settle_until(
        "the earlier one shows too, and none of the user's",
        |world| shown(world) == [true, true, false],
    );
    assert!(opened(&world).is_empty(), "the arrow opens no worker");
}

#[test]
fn the_line_of_two_workers_stays_full_until_the_bot_told_of_both() {
    let request = seed("s-jobs", "Two small jobs", BOT_CHAT, "");
    let [mut packing, mut reading] = ["Packing list", "Reading list"].map(|title| {
        let id = &title[..4].to_lowercase();
        part(&format!("s-{id}"), title, &format!("w-{id}"), "At work")
    });
    packing.created_at = "2026-12-28T10:00:01Z".into();
    reading.created_at = "2026-12-28T10:00:02Z".into();
    packing = harvested(packing, "It is packing.md.", "2026-12-28T10:05:00Z");
    let mut world = chat_of(
        &[request.clone(), packing.clone(), reading.clone()],
        vec![
            worker("w-pack", "idle", "s-pack"),
            worker("w-read", "working", "s-read"),
        ],
        &[
            said("a1", "I've started both.", 1),
            line("s-jobs", "Two small jobs"),
        ],
    );
    let told = |seed: &str, at: Option<&str>| SeedResult {
        seed_id: seed.into(),
        reader: Some(attn_protocol::SessionID::new(BOT_CHAT)),
        told_at: at.map(Into::into),
    };
    let reads = |world: &mut World, seeds: &[&Seed], results: Vec<SeedResult>| {
        world.daemon.emit(GardenPlotReadMessage {
            seed_id: "s-jobs".into(),
            seeds: seeds.iter().map(|seed| (*seed).clone()).collect(),
            results: Some(results),
            ..GardenPlotReadMessage::new()
        });
        world.settle();
    };
    let first = Some("2026-12-28T10:06:00Z");
    reads(
        &mut world,
        &[&request, &packing, &reading],
        vec![told("s-pack", first)],
    );
    bot_is(&mut world, settled_at("2026-12-28T10:07:00Z"));
    stays(
        &mut world,
        "Working, Two small jobs, 1 of 2 done, Show workers",
        "one worker is still out",
    );

    reading = Seed {
        status: "withered".into(),
        ..harvested(reading, "The library is closed.", "2026-12-28T10:10:00Z")
    };
    worker_is(&mut world, worker("w-read", "idle", "s-read"));
    world
        .daemon
        .emit(garden(&[request.clone(), packing.clone(), reading.clone()]));
    let done = [&request, &packing, &reading];
    reads(
        &mut world,
        &done,
        vec![told("s-pack", first), told("s-read", None)],
    );
    bot_is(&mut world, settled_at("2026-12-28T10:11:00Z"));
    stays(
        &mut world,
        "Failed, Two small jobs, 1 of 2 failed, Show workers",
        "the bot hid the turn that read the last result",
    );

    let second = Some("2026-12-28T10:12:00Z");
    reads(
        &mut world,
        &done,
        vec![told("s-pack", first), told("s-read", second)],
    );
    bot_is(&mut world, settled_at("2026-12-28T10:13:00Z"));
    shows(&mut world, "Failed, 1 of 2 failed");
}

#[test]
fn the_line_shrinks_though_a_worker_had_help_and_left_a_step_of_its_own_open() {
    let done = |seed: Seed, at: &str| harvested(seed, "Sorted.", at);
    let request = done(
        seed("s-jobs", "Sort the letters", "w-lead", ""),
        "2026-12-28T10:06:00Z",
    );
    let help = done(
        part("s-help", "Read the letters", "w-help", ""),
        "2026-12-28T10:05:00Z",
    );
    let step = part("s-step", "Open the letters", "w-lead", "");
    let mut world = chat_of(
        &[request.clone(), help.clone(), step.clone()],
        vec![],
        &[
            said("a1", "I've started a worker.", 1),
            line("s-jobs", "Sort the letters"),
        ],
    );
    let result = |seed: &str, reader: Option<&str>, at: Option<&str>| SeedResult {
        seed_id: seed.into(),
        reader: reader.map(attn_protocol::SessionID::new),
        told_at: at.map(Into::into),
    };
    let reads = |world: &mut World, lead: SeedResult| {
        world.daemon.emit(GardenPlotReadMessage {
            seed_id: "s-jobs".into(),
            seeds: vec![request.clone(), help.clone(), step.clone()],
            results: Some(vec![lead, result("s-help", Some("w-lead"), None)]),
            ..GardenPlotReadMessage::new()
        });
        world.settle();
    };
    reads(&mut world, result("s-jobs", Some(BOT_CHAT), None));
    bot_is(&mut world, settled_at("2026-12-28T10:07:00Z"));
    stays(
        &mut world,
        "Done, Sort the letters, 2 workers, Show workers",
        "the bot has not told what the worker reported",
    );
    reads(
        &mut world,
        result("s-jobs", Some(BOT_CHAT), Some("2026-12-28T10:08:00Z")),
    );
    bot_is(&mut world, settled_at("2026-12-28T10:09:00Z"));
    shows(&mut world, "Done, 2 workers");
}

#[test]
fn the_line_shrinks_at_once_when_its_worker_is_closed_unfinished_and_is_full_again_once_it_is_back()
{
    let unfinished = seed("s-guide", "Guide to Lisbon", "w1", "Reading about trams");
    let waiting = Seed {
        wait: Some(SeedWaitView {
            note: "Write the last day".into(),
            deadline: "2026-12-29T10:00:00Z".into(),
            wakes: attn_protocol::SeedWaitWakes::ClosedSession,
            ..SeedWaitView::default()
        }),
        ..unfinished.clone()
    };
    let parked = Seed {
        status: "parked".into(),
        ..unfinished.clone()
    };
    let mut world = chat_of(
        std::slice::from_ref(&waiting),
        vec![worker("w1", "working", "s-guide")],
        &[
            said("a1", "I'm starting on the guide.", 1),
            line("s-guide", "Guide to Lisbon"),
        ],
    );
    let closes = |world: &mut World| {
        world.daemon.emit(SessionUnregisteredMessage {
            session: worker("w1", "idle", "s-guide"),
            ..SessionUnregisteredMessage::new()
        });
    };
    let waits = "Idle, Guide to Lisbon, Reading about trams";
    closes(&mut world);
    stays(&mut world, waits, "a wait opens the worker again");
    for left in [unfinished, parked] {
        world.daemon.emit(garden(std::slice::from_ref(&left)));
        shows(&mut world, "Failed, Guide to Lisbon");
        worker_is(&mut world, worker("w1", "launching", "s-guide"));
        shows(&mut world, "Working, Guide to Lisbon, Reading about trams");
        closes(&mut world);
        shows(&mut world, "Failed, Guide to Lisbon");
    }
}

#[test]
fn the_line_waits_for_no_message_about_a_result_that_is_not_the_bots_to_tell() {
    for reader in [None, Some("another-agent")] {
        let guide = seed("s-guide", "Guide to Lisbon", "w2", "Writing guide.md");
        let done = harvested(
            guide,
            "guide.md: three days on foot",
            "2026-12-28T10:30:00Z",
        );
        let mut world = chat_of(
            std::slice::from_ref(&done),
            vec![worker("w2", "idle", "s-guide")],
            &[
                said("a1", "I'm starting on the guide.", 1),
                line("s-guide", "Guide to Lisbon"),
            ],
        );
        shows(&mut world, CAME_OF_IT);
        let result = SeedResult {
            reader: reader.map(attn_protocol::SessionID::new),
            ..SeedResult::default()
        };
        plot_is_read(&mut world, 0, &done, result);
        shows(&mut world, "Done, Guide to Lisbon");
    }
}

#[test]
fn the_line_is_right_after_the_daemon_starts_again_and_after_the_app_does() {
    let rows = [
        said("a1", "I'm starting on the guide.", 1),
        line("s-guide", "Guide to Lisbon"),
    ];
    let before = seed("s-guide", "Guide to Lisbon", "w1", "Reading about trams");
    let mut world = chat_of(
        std::slice::from_ref(&before),
        vec![worker("w1", "working", "s-guide")],
        &rows,
    );
    shows(&mut world, "Working, Guide to Lisbon, Reading about trams");

    let after = Seed {
        pulse: Some("Writing guide.md".into()),
        ..before
    };
    let working = || vec![worker("w1", "working", "s-guide")];
    (world.daemon).answer_hello_with(home_of(std::slice::from_ref(&after), working()));
    world.reconnect();
    world.daemon.emit(the_bots_module());
    shows(&mut world, "Working, Guide to Lisbon, Writing guide.md");

    let mut later = chat_of(std::slice::from_ref(&after), working(), &rows);
    shows(&mut later, "Working, Guide to Lisbon, Writing guide.md");

    let done = harvested(
        after,
        "guide.md: three days on foot",
        "2026-12-28T10:30:00Z",
    );
    let mut closed = chat_of(&[], vec![], &rows);
    let told = SeedResult {
        told_at: Some("2026-12-28T10:32:00Z".into()),
        ..untold()
    };
    plot_is_read(&mut closed, 0, &done, told);
    shows(&mut closed, CAME_OF_IT);
    bot_is(&mut closed, settled_at("2026-12-28T10:33:00Z"));
    shows(&mut closed, "Done, Guide to Lisbon");
}

#[test]
fn a_group_has_one_mark_that_moves_only_while_one_works_and_counts_who_is_over() {
    let (work, done, asks, rests) = ("working", "done", "pending_approval", "idle");
    let one_asks = Some("Needs you, Delete 2023 backups, At step 4");
    for (states, says, row_of_the_fifth, moves) in [
        (
            [work, work, done, done, work, work, done, work],
            "Working, Eight small jobs, 3 of 8 done, Show workers",
            None,
            true,
        ),
        (
            [work, work, done, done, asks, work, done, work],
            "Working, Eight small jobs, 3 of 8 done, Show workers",
            one_asks,
            true,
        ),
        (
            [done, done, done, done, asks, done, done, done],
            "Needs you, Eight small jobs, 7 of 8 done, Show workers",
            one_asks,
            false,
        ),
        (
            [done, done, done, done, asks, done, rests, done],
            "Needs you, Eight small jobs, 6 of 8 done, Show workers",
            one_asks,
            false,
        ),
        (
            [done, done, done, done, done, done, rests, done],
            "Idle, Eight small jobs, 7 of 8 done, Show workers",
            None,
            false,
        ),
        (
            [work, work, done, done, "failed", work, done, work],
            "Working, Eight small jobs, 4 of 8 done, Show workers",
            None,
            true,
        ),
        (
            [done, done, done, done, "failed", done, done, done],
            "Failed, Eight small jobs, 1 of 8 failed, Show workers",
            None,
            false,
        ),
    ] {
        let (seeds, workers) = eight(states);
        let mut world = chat_of(
            &seeds,
            workers,
            &[
                said("a1", "I've started all eight.", 1),
                line("s-jobs", "Eight small jobs"),
            ],
        );
        shows(&mut world, says);
        assert_eq!(
            find(&world, "line.worker.s-part4").as_deref(),
            row_of_the_fifth
        );
        if says.starts_with("Needs you") {
            let mark = world.screen().bounds(Target::key("asks"));
            let [_, _, width, height] = mark.expect("the question mark draws");
            assert_eq!(width, height, "the question mark is round");
        }
        world.advance(std::time::Duration::from_secs(1));
        let painted = world.runtime().paint_count();
        world.advance(std::time::Duration::from_secs(2));
        assert_eq!(world.runtime().paint_count() > painted, moves, "{states:?}");
    }
}

#[test]
fn eight_workers_at_rest_paint_no_frame() {
    let (seeds, workers) = eight([
        "done",
        "done",
        "failed",
        "done",
        "pending_approval",
        "done",
        "done",
        "done",
    ]);
    let mut world = chat_of(
        &seeds,
        workers,
        &[
            said("a1", "I've started all eight.", 1),
            line("s-jobs", "Eight small jobs"),
        ],
    );
    world.settle_until("the line stands", |world| head(world).is_some());
    click(&mut world, "line.head");
    assert!(find(&world, "line.worker.s-part7").is_some());
    world.settle();
    let painted = (world.runtime().stats.commits, world.runtime().paint_count());
    world.advance(std::time::Duration::from_secs(10));
    assert_eq!(
        (world.runtime().stats.commits, world.runtime().paint_count()),
        painted
    );
}

#[test]
fn a_message_with_its_card_under_it_keeps_its_links_and_its_copy_button() {
    let guide = seed("s-guide", "Guide to Lisbon", "w1", "Writing guide.md");
    let words = "[The worker](attn://session/w1) has started.";
    let rows = [said("a1", words, 1), line("s-guide", "Guide to Lisbon")];
    let workers = vec![worker("w1", "working", "s-guide")];
    let mut world = chat_of(&[guide], workers, &rows);
    super::markdown_ids::click(&mut world, "attn://session/w1");
    world.settle();
    assert_eq!(opened(&world).len(), 1);
    click(&mut world, "tile.p-bot.chat.copy.a1");
    assert_eq!(
        world.clipboard.text().map(|t| t.to_string()).as_deref(),
        Some(words)
    );
}
