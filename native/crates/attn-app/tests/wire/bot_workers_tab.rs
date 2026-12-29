//! The Workers tab of a bot's details.

use std::sync::{Arc, Mutex};

use attn_protocol::{
    Ask, AutomationState, AutomationStatesMessage, GardenSearchHit, GardenSearchResultMessage,
    InitialStateMessage, Profile, Seed, SeedEdge, Session,
};
use attn_testkit::{Daemon, Target, World, message};
use rune::Key;
use serde_json::{Value, json};

use super::bots::{
    arrangement, bot, bot_desktop, bot_session, deliver_empty_chat, the_bots_module, with_bots,
};
use super::terminal_ids::key;

const BOT_CHAT: &str = "s-iris";
const ROUTINE_CHAT: &str = "s-invoices";

struct Worker {
    seed: Seed,
    session: Option<Session>,
    of_the_routine: bool,
}

fn worker(id: &str, title: &str, state: &str, says: &str, started: &str) -> Worker {
    let agent = format!("w-{id}");
    let status = match state {
        "done" => "harvested",
        "failed" => "withered",
        _ => "growing",
    };
    let is_over = status != "growing";
    let session = Session {
        id: agent.clone(),
        label: title.into(),
        agent: "claude".into(),
        kind: "terminal".into(),
        profile_id: "work".into(),
        state: state.into(),
        seed_id: Some(format!("s-{id}")),
        worker_of: Some("iris".into()),
        hidden: Some(true),
        ..Session::default()
    };
    Worker {
        seed: Seed {
            id: format!("s-{id}"),
            profile_id: "work".into(),
            title: title.into(),
            status: status.into(),
            pulse: (!is_over).then(|| says.into()),
            reason: is_over.then(|| says.into()),
            last_execution_id: Some(agent),
            created_at: started.into(),
            state_changed_at: started.into(),
            ..Seed::default()
        },
        session: (!is_over).then_some(session),
        of_the_routine: false,
    }
}

impl Worker {
    fn ended(mut self, at: &str) -> Worker {
        self.seed.state_changed_at = at.into();
        self
    }

    fn part_of(mut self, plot: &str) -> Worker {
        self.seed.edges = vec![SeedEdge {
            kind: "part-of".into(),
            to: plot.into(),
        }];
        self
    }

    fn of_the_routine(self) -> Worker {
        Worker {
            of_the_routine: true,
            ..self
        }
    }
}

fn found(workers: &[Worker], request: &Value) -> Vec<Seed> {
    if let Some(ids) = request["ids"].as_array() {
        let request = Seed {
            id: "s-flats".into(),
            title: "Flats to compare".into(),
            ..Seed::default()
        };
        return Vec::from_iter(ids.contains(&json!("s-flats")).then_some(request));
    }
    let above = request["worker_of"].as_str().unwrap_or_default();
    let is = request["is"][0].as_str().unwrap_or_default();
    let terms = request["terms"].as_array().cloned().unwrap_or_default();
    let mut seeds: Vec<Seed> = (workers.iter())
        .filter(|worker| above == "iris" || above == ROUTINE_CHAT && worker.of_the_routine)
        .map(|worker| worker.seed.clone())
        .filter(|seed| match is {
            "closed" => seed.status != "growing",
            "open" => seed.status == "growing",
            _ => true,
        })
        .filter(|seed| {
            let text = format!("{} {}", seed.title, seed.reason.as_deref().unwrap_or(""));
            let text = text.to_lowercase();
            (terms.iter()).all(|term| text.contains(term.as_str().unwrap_or_default()))
        })
        .collect();
    seeds.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    seeds
}

fn answer(request: &Value, seeds: Result<Vec<Seed>, &str>) -> Value {
    let error = seeds.as_ref().err().map(|why| (*why).to_owned());
    let hits: Vec<GardenSearchHit> = (seeds.unwrap_or_default().into_iter())
        .map(|seed| GardenSearchHit {
            seed,
            ..GardenSearchHit::default()
        })
        .collect();
    message(GardenSearchResultMessage {
        request_id: request["request_id"].as_str().unwrap_or_default().into(),
        success: error.is_none(),
        error,
        total: hits.len() as i64,
        hits,
        ..GardenSearchResultMessage::new()
    })
}

struct Iris {
    world: World,
    refuses: Arc<Mutex<Option<&'static str>>>,
}

impl Iris {
    fn with(workers: Vec<Worker>, asks: Vec<Ask>) -> Iris {
        let mut iris = Iris::closed(workers, asks, &[page()]);
        iris.press("tab.workers");
        iris
    }

    fn closed(workers: Vec<Worker>, asks: Vec<Ask>, tiles: &[Value]) -> Iris {
        let mut sessions = vec![bot_session(BOT_CHAT, "iris", "Iris", "idle")];
        sessions.extend(workers.iter().filter_map(|worker| worker.session.clone()));
        let seeds = (workers.iter()).filter(|worker| worker.session.is_some());
        let seeds: Vec<Seed> = seeds.map(|worker| worker.seed.clone()).collect();
        let state = with_bots(
            InitialStateMessage {
                selected_profile_id: Some("work".into()),
                profiles: Some(vec![Profile {
                    id: "work".into(),
                    name: "Work".into(),
                    current_desktop_id: "work/desktop_1".into(),
                    ..Profile::default()
                }]),
                desktops: Some(vec![bot_desktop(BOT_CHAT, "Iris", tiles, 1)]),
                sessions: Some(sessions),
                bots: Some(vec![bot("iris", "Iris", BOT_CHAT)]),
                seeds_total: Some(seeds.len() as i64),
                seeds: Some(seeds),
                asks: Some(asks),
                ..InitialStateMessage::new()
            },
            true,
        );
        let daemon = Daemon::scripted().state(state);
        daemon.on("automation_states_get", |_| {
            message(AutomationStatesMessage {
                profile_id: "work".into(),
                automations: vec![AutomationState {
                    id: 7,
                    name: "Monday invoices".into(),
                    bot: Some("iris".into()),
                    session: Some(ROUTINE_CHAT.into()),
                    ..AutomationState::default()
                }],
                ..AutomationStatesMessage::new()
            })
        });
        let refuses: Arc<Mutex<Option<&'static str>>> = Arc::default();
        let refusing = refuses.clone();
        daemon.on("garden_search", move |request| {
            let seeds = match *refusing.lock().unwrap() {
                Some(why) => Err(why),
                None => Ok(found(&workers, request)),
            };
            vec![answer(request, seeds)]
        });
        let mut world = World::start_sized(daemon, (1600.0, 1000.0));
        world.daemon.emit(the_bots_module());
        world.open_desktop();
        deliver_empty_chat(&mut world, BOT_CHAT);
        Iris { world, refuses }
    }

    fn press(&mut self, key: &str) {
        (self.world).gesture(|app| app.click(Target::key(key.to_owned())));
        self.world.settle();
    }
}

fn page() -> Value {
    let params = json!({"module": "bots", "screen": "page", "subject": {"bot": "iris"}});
    json!({"type": "tile", "tile_id": "details", "tile_kind": "module", "tile_params": params.to_string()})
}

/// The text of the list, one line for each heading and row.
fn list(iris: &Iris) -> Vec<String> {
    let screen = iris.world.screen();
    if screen.find(Target::key("workers.list")).is_none() {
        return Vec::new();
    }
    (screen.descendants(Target::key("workers.list")).iter())
        .filter(|node| ["heading", "button"].contains(&&*node.role))
        .filter_map(|node| node.name.clone())
        .collect()
}

fn photos() -> (Worker, Ask) {
    let ask = Ask {
        id: "a-photos".into(),
        session_id: "w-photos".into(),
        subject: "Delete the 214 blurry photos?".into(),
        created_at: "2026-11-12T08:57:00Z".into(),
        ..Ask::default()
    };
    let at = "2026-11-12T08:56:00Z";
    let worker = worker("photos", "Lisbon photos", "waiting_input", "Sorted 640", at);
    (worker, ask)
}

fn dinner() -> Worker {
    let at = "2026-11-12T06:59:00Z";
    worker(
        "dinner",
        "Dinner on Friday",
        "working",
        "Calling the restaurant",
        at,
    )
}

fn tap() -> Worker {
    let at = "2026-11-01T09:00:00Z";
    worker(
        "tap",
        "Tap letter draft",
        "done",
        "letter-draft.md, not sent",
        at,
    )
    .ended("2026-11-11T09:00:00Z")
}

fn passport() -> Worker {
    let at = "2026-11-06T12:00:00Z";
    worker(
        "pass",
        "Passport",
        "failed",
        "The page asks for your login",
        at,
    )
    .ended("2026-11-07T12:00:00Z")
}

fn old_gifts() -> Worker {
    let at = "2026-10-01T12:00:00Z";
    worker("gifts", "Gift ideas", "done", "Eight ideas", at).ended("2026-10-02T12:00:00Z")
}

fn flats() -> [Worker; 2] {
    let at = "2026-11-12T08:48:00Z";
    [
        worker("mill", "Mill Lane 12", "working", "Reading the lease", at).part_of("s-flats"),
        worker("birch", "Birch Street 4", "done", "Needs a new kitchen", at)
            .part_of("s-flats")
            .ended("2026-11-12T08:59:00Z"),
    ]
}

fn invoices() -> [Worker; 2] {
    let run = |id, title, says, at| worker(id, title, "done", says, at).of_the_routine();
    [
        run(
            "inv1",
            "Invoices 26 Oct",
            "9 sorted",
            "2026-10-26T12:00:00Z",
        ),
        run("inv2", "Invoices 2 Nov", "7 sorted", "2026-11-02T12:00:00Z"),
    ]
}

fn hopping_dots(iris: &Iris) -> usize {
    let elements = iris.world.runtime().elements();
    let keys = elements.iter().filter_map(|element| element.key.as_deref());
    keys.filter(|key| key.ends_with("busy")).count()
}

#[test]
fn the_tab_lists_who_needs_you_then_who_works_then_the_rest_and_folds_those_that_belong_together() {
    let (photos, ask) = photos();
    let mut workers = vec![old_gifts(), passport(), tap(), dinner(), photos];
    workers.extend(flats());
    workers.extend(invoices());
    let mut iris = Iris::with(workers, vec![ask]);
    let folded = [
        "Needs you",
        "Needs you, Lisbon photos, Delete the 214 blurry photos?, 4 min",
        "Working",
        "Working, Flats to compare, 1 of 2 done, 12 min",
        "Working, Dinner on Friday, Calling the restaurant, 2 h",
        "Earlier",
        "Done, Tap letter draft, letter-draft.md, not sent, Yesterday",
        "Failed, Passport, The page asks for your login, Nov 7",
        "Done, Monday invoices, 2 workers, 7 sorted, Nov 2",
        "Done, Gift ideas, Eight ideas, Oct 2",
    ];
    assert_eq!(list(&iris), folded);
    let hopping = hopping_dots(&iris);
    assert_eq!(hopping, 2, "for the flats together and for the dinner");

    iris.press("workers.s-flats");
    let mut unfolded = folded.to_vec();
    unfolded.splice(
        4..4,
        [
            "Working, Mill Lane 12, Reading the lease",
            "Done, Birch Street 4, Needs a new kitchen",
        ],
    );
    assert_eq!(list(&iris), unfolded);
    assert_eq!(
        hopping_dots(&iris),
        hopping,
        "a worker of a group stands still"
    );
    iris.press("workers.s-flats");
    assert_eq!(list(&iris), folded);

    iris.press("workers.routine-7");
    assert!(list(&iris).contains(&"Done, Invoices 26 Oct, 9 sorted".to_owned()));
}

#[test]
fn a_search_finds_a_worker_by_its_task_or_its_result_and_says_when_none_fits() {
    let mut workers = vec![tap(), dinner()];
    workers.extend(flats());
    let mut iris = Iris::with(workers, vec![]);
    iris.press("workers.search");
    (iris.world).gesture(|app| app.type_text("letter"));
    iris.world
        .settle_until("only the found worker shows", |world| {
            world
                .screen()
                .find(Target::key("worker.s-dinner"))
                .is_none()
        });
    assert_eq!(
        list(&iris),
        [
            "Earlier",
            "Done, Tap letter draft, letter-draft.md, not sent, Yesterday"
        ]
    );
    (iris.world).gesture(|app| app.type_text("x"));
    iris.world.settle_until("no worker fits", |world| {
        world.screen().to_string().contains("No matching workers.")
    });

    *iris.refuses.lock().unwrap() = Some("the garden is busy");
    for _ in 0.."letterx".len() {
        key(&mut iris.world, Key::Backspace);
    }
    iris.world.settle();
    let focused = iris.world.screen().focused().and_then(|node| node.key);
    assert!(
        focused.is_some_and(|key| key.ends_with("workers.search.input")),
        "the field stays while the workers are read again"
    );
}

#[test]
fn a_bot_without_workers_says_so_and_offers_no_search() {
    let iris = Iris::with(vec![], vec![]);
    let screen = iris.world.screen();
    assert!(screen.to_string().contains("No workers yet."));
    assert!(screen.find(Target::key("workers.search")).is_none());
}

#[test]
fn workers_that_cannot_be_read_say_so_and_come_with_retry() {
    let mut iris = Iris::closed(vec![tap()], vec![], &[page()]);
    *iris.refuses.lock().unwrap() = Some("the garden is closed");
    iris.press("tab.workers");
    let failed =
        |iris: &Iris| (iris.world.screen().to_string()).contains("Could not load workers.");
    assert!(failed(&iris));
    *iris.refuses.lock().unwrap() = None;
    iris.press("workers.retry");
    assert!(!failed(&iris));
    assert_eq!(list(&iris).len(), 2);
}

#[test]
fn a_press_opens_the_question_or_the_worker_beside_the_chat() {
    let (photos, ask) = photos();
    let photos_ask = ask.clone();
    let mut iris = Iris::with(vec![photos, dinner()], vec![ask]);
    iris.press("worker.s-dinner");
    let shown = iris.world.daemon.sent_of("desktop_show_session");
    let shown: Vec<_> = (shown.iter())
        .map(|request| (&request["session_id"], &request["beside_session_id"]))
        .collect();
    assert_eq!(shown, [(&json!("w-dinner"), &json!(BOT_CHAT))]);

    let card = super::bot_question_header::card(&photos_ask, 1);
    let state = json!({"status": "idle", "tokens": 0});
    let timeline = json!({"conversation": "c1", "rows": [card], "state": state});
    let rows = json!([{"_tag": "timeline", "timeline": timeline}]);
    let courier = format!("wire-client/{BOT_CHAT}");
    iris.world.daemon.deliver(&courier, 2, true, &rows);
    iris.world.settle();
    iris.press("worker.s-photos");
    let screen = iris.world.screen();
    let card = format!("chat.{BOT_CHAT}.card/ask/a-photos");
    assert!(screen.find(Target::key(card)).is_some());
    assert!(screen.find(Target::key("asks.row.a-photos")).is_none());
}

#[test]
fn the_details_open_on_the_workers_while_one_is_busy() {
    let opens_on_workers = |workers: Vec<Worker>| {
        let mut iris = Iris::closed(workers, vec![], &[]);
        iris.world.daemon.on("desktop_dock_tile", |request| {
            let tile = json!({"type": "tile", "tile_id": request["tile_id"],
                "tile_kind": request["tile_kind"], "tile_params": request["tile_params"]});
            arrangement(bot_desktop(BOT_CHAT, "Iris", &[tile], 2))
        });
        iris.press("tile.p-bot.bot.page");
        iris.world.settle_until("the details are open", |world| {
            world.screen().find(Target::key("tab.workers")).is_some()
        });
        let screen = iris.world.screen();
        screen.find(Target::key("workers.search")).is_some()
    };
    assert!(opens_on_workers(vec![dinner()]));
    assert!(!opens_on_workers(vec![tap()]));
}

#[test]
fn four_hundred_workers_at_rest_paint_no_frame() {
    let many = (0..200).flat_map(|n| {
        let start = format!("2026-11-{:02}T{:02}:00:00Z", 1 + n % 11, n % 24);
        [
            worker(
                &format!("failed{n}"),
                &format!("Job {n}"),
                "failed",
                "No login",
                &start,
            ),
            worker(
                &format!("over{n}"),
                &format!("Task {n}"),
                "done",
                "Ready",
                &start,
            ),
        ]
    });
    let mut iris = Iris::with(many.collect(), vec![]);
    assert!(list(&iris).len() > 5);
    iris.world.advance(std::time::Duration::from_secs(1));
    let painted =
        |world: &mut World| (world.runtime().stats.commits, world.runtime().paint_count());
    let before = painted(&mut iris.world);
    iris.world.advance(std::time::Duration::from_secs(10));
    assert_eq!(painted(&mut iris.world), before);
}
