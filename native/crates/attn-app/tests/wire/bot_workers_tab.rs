//! The Workers tab of a bot's details.

use std::cmp::Reverse;
use std::sync::{Arc, Mutex};

use attn_protocol::{
    Ask, AsksUpdatedMessage, AutomationState, AutomationStatesMessage, GardenSearchHit,
    GardenSearchResultMessage, GardenSeedsChangedMessage, InitialStateMessage, Profile, ProfileID,
    Seed, SeedEdge, Session, SessionStateChangedMessage,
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
    let agent = attn_protocol::SessionID::new(format!("w-{id}"));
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
        kind: attn_protocol::SessionKind::Terminal,
        profile_id: ProfileID::new("work"),
        state: attn_protocol::SessionState::from_wire(state),
        seed_id: Some(format!("s-{id}")),
        worker_of: Some("iris".into()),
        hidden: Some(true),
        ..Session::default()
    };
    Worker {
        seed: Seed {
            id: format!("s-{id}"),
            profile_id: ProfileID::new("work"),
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

fn found(workers: &[Worker], request: &Value) -> (Vec<Seed>, usize) {
    let ids = request["ids"].as_array();
    let requests: Vec<Seed> = (ids.into_iter().flatten())
        .filter_map(|id| id.as_str())
        .filter_map(|id| Some((id, id.strip_prefix("s-request")?)))
        .map(|(id, n)| Seed {
            id: id.into(),
            title: format!("Request {n}"),
            ..Seed::default()
        })
        .collect();
    if !requests.is_empty() {
        let total = requests.len();
        return (requests, total);
    }
    if ids.is_some_and(|ids| ids.contains(&json!("s-flats"))) {
        let request = Seed {
            id: "s-flats".into(),
            title: "Flats to compare".into(),
            ..Seed::default()
        };
        return (vec![request], 1);
    }
    let above = request["worker_of"].as_str().unwrap_or_default();
    let is = request["is"][0].as_str().unwrap_or_default();
    let terms = request["terms"].as_array().cloned().unwrap_or_default();
    let mut seeds: Vec<Seed> = (workers.iter())
        .filter(|worker| above != "w-rent" && (above != ROUTINE_CHAT || worker.of_the_routine))
        .filter(|worker| ids.is_none_or(|ids| ids.contains(&json!(worker.seed.id))))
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
    let place = |seed: &Seed| (Reverse(seed.created_at.clone()), seed.id.clone());
    seeds.sort_by_key(place);
    let total = seeds.len();
    if let Some(last) = request["after"].as_str() {
        let last = workers.iter().find(|worker| worker.seed.id == last);
        let last = place(&last.expect("a seed of the garden").seed);
        seeds.retain(|seed| place(seed) > last);
    }
    seeds.truncate(request["limit"].as_u64().unwrap() as usize);
    (seeds, total)
}

fn answer(request: &Value, found: Result<(Vec<Seed>, usize), &str>) -> Value {
    let error = found.as_ref().err().map(|why| (*why).to_owned());
    let (seeds, total) = found.unwrap_or_default();
    let hits: Vec<GardenSearchHit> = (seeds.into_iter())
        .map(|seed| GardenSearchHit {
            seed,
            ..GardenSearchHit::default()
        })
        .collect();
    message(GardenSearchResultMessage {
        request_id: request["request_id"].as_str().unwrap_or_default().into(),
        success: error.is_none(),
        error,
        total: total as i64,
        hits,
        ..GardenSearchResultMessage::new()
    })
}

fn routines(all: &[(i64, &str, &str)]) -> AutomationStatesMessage {
    let state = |&(id, name, chat): &(i64, &str, &str)| AutomationState {
        id,
        name: name.into(),
        bot: Some("iris".into()),
        session: Some(attn_protocol::SessionID::new(chat)),
        ..AutomationState::default()
    };
    AutomationStatesMessage {
        profile_id: ProfileID::new("work"),
        automations: all.iter().map(state).collect(),
        ..AutomationStatesMessage::new()
    }
}

fn routine_named(name: &str) -> AutomationStatesMessage {
    routines(&[(7, name, ROUTINE_CHAT)])
}

struct Iris {
    world: World,
    workers: Arc<Mutex<Vec<Worker>>>,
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
                selected_profile_id: Some(ProfileID::new("work")),
                profiles: Some(vec![Profile {
                    id: ProfileID::new("work"),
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
            message(routine_named("Monday invoices"))
        });
        let refuses: Arc<Mutex<Option<&'static str>>> = Arc::default();
        let refusing = refuses.clone();
        let workers = Arc::new(Mutex::new(workers));
        let garden = workers.clone();
        daemon.on("garden_search", move |request| {
            let seeds = match *refusing.lock().unwrap() {
                Some(why) => Err(why),
                None => Ok(found(&garden.lock().unwrap(), request)),
            };
            vec![answer(request, seeds)]
        });
        let mut world = World::start_sized(daemon, (1600.0, 1000.0));
        world.daemon.emit(the_bots_module());
        world.open_desktop();
        deliver_empty_chat(&mut world, BOT_CHAT);
        Iris {
            world,
            workers,
            refuses,
        }
    }

    fn press(&mut self, key: &str) {
        (self.world).gesture(|app| app.click(Target::key(key.to_owned())));
        self.world.settle();
    }

    /// The garden has this worker now, in place of the one with its id.
    fn becomes(&mut self, worker: Worker) {
        let mut workers = self.workers.lock().unwrap();
        let place = (workers.iter()).position(|other| other.seed.id == worker.seed.id);
        let before = place.and_then(|place| workers.swap_remove(place).session);
        let ended = before.map(|session| Session {
            state: attn_protocol::SessionState::Idle,
            ..session
        });
        if let Some(session) = worker.session.clone().or(ended) {
            self.world.daemon.emit(SessionStateChangedMessage {
                session,
                ..SessionStateChangedMessage::new()
            });
        }
        let seed = worker.seed.clone();
        workers.push(worker);
        drop(workers);
        self.world.daemon.emit(GardenSeedsChangedMessage {
            profile_id: ProfileID::new("work"),
            order: vec![seed.id.clone()],
            total: 1,
            seeds: vec![seed],
            ..GardenSeedsChangedMessage::new()
        });
        self.world.settle();
    }

    fn scroll(&mut self, by: f32) {
        let list = Target::key("workers.list");
        let [x, y, w, h] = self.world.screen().bounds(list).unwrap();
        (self.world).gesture(|app| app.runtime.wheel(x + w / 2.0, y + h / 2.0, by));
        self.world.settle();
    }

    /// Scrolls down as long as a row comes in sight that was not, and gives each line once for each time it is there.
    fn scroll_to_the_end(&mut self) -> Vec<String> {
        let mut lines = list(self);
        loop {
            self.scroll(-400.0);
            let seen = list(self);
            let last = lines.last().unwrap();
            let next = seen.iter().position(|line| line == last);
            let next = next.unwrap_or_else(|| panic!("{last:?} left the list: {seen:?}")) + 1;
            if next == seen.len() {
                return lines;
            }
            lines.extend_from_slice(&seen[next..]);
        }
    }

    fn scroll_until(&mut self, row: &Target) {
        self.scroll_to_the_top();
        while self.world.screen().find(row.clone()).is_none() {
            self.scroll(-400.0);
        }
    }

    fn scroll_to_the_top(&mut self) {
        self.scroll(1_000_000.0);
    }

    fn searches(&self) -> usize {
        self.world.daemon.sent_of("garden_search").len()
    }
}

/// The nth finished job, counted from the newest.
fn job(n: usize) -> Worker {
    let (day, hour) = (n / 12, 22 - 2 * (n % 12));
    let at = format!(
        "2026-{:02}-{:02}T{hour:02}:00:00Z",
        10 - day / 28,
        28 - day % 28
    );
    worker(
        &format!("job{n:03}"),
        &format!("Job {n:03}"),
        "done",
        "Ready",
        &at,
    )
}

fn at_work(mut worker: Worker) -> Worker {
    let session = worker.session.take().unwrap_or_else(|| Session {
        id: worker.seed.last_execution_id.clone().unwrap(),
        label: worker.seed.title.clone(),
        agent: "claude".into(),
        kind: attn_protocol::SessionKind::Terminal,
        profile_id: ProfileID::new("work"),
        worker_of: Some("iris".into()),
        hidden: Some(true),
        ..Session::default()
    });
    worker.session = Some(Session {
        state: attn_protocol::SessionState::Working,
        ..session
    });
    worker.seed.status = "growing".into();
    worker.seed.pulse = Some("At it".into());
    worker
}

fn titles(lines: &[String]) -> Vec<&str> {
    let titles = lines.iter().filter_map(|line| line.split(", ").nth(1));
    titles.collect()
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
        session_id: attn_protocol::SessionID::new("w-photos"),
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

#[test]
fn a_finished_request_says_how_many_failed_and_a_routine_keeps_the_mark_of_its_newest_run() {
    let at = "2026-11-01T09:00:00Z";
    let part = |id, title, state, says| worker(id, title, state, says, at).part_of("s-flats");
    let [mut old, new] = invoices();
    old.seed.status = "withered".into();
    let iris = Iris::with(
        vec![
            part("mill", "Mill Lane 12", "failed", "No answer").ended("2026-11-10T12:00:00Z"),
            part("birch", "Birch Street 4", "done", "Sunny").ended("2026-11-09T12:00:00Z"),
            old,
            new,
        ],
        vec![],
    );
    assert_eq!(
        list(&iris),
        [
            "Earlier",
            "Failed, Flats to compare, 1 of 2 failed, Nov 10",
            "Done, Monday invoices, 2 workers, 7 sorted, Nov 2",
        ]
    );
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
fn a_worker_that_waits_for_a_permission_needs_you_and_a_press_opens_it() {
    let at = "2026-11-12T08:00:00Z";
    let waits = |id: &str, title: &str| worker(id, title, "pending_approval", "Runs a command", at);
    let [reads, finished] = flats();
    let lease = waits("lease", "Oak Road 7").part_of("s-flats");
    let mut iris = Iris::with(
        vec![waits("tap", "Tap letter"), reads, finished, lease],
        vec![],
    );
    assert_eq!(
        list(&iris),
        [
            "Needs you",
            "Needs you, Flats to compare, 1 of 3 done, 12 min",
            "Needs you, Tap letter, Runs a command, 1 h",
        ]
    );
    iris.press("worker.s-tap");
    let shown = iris.world.daemon.sent_of("desktop_show_session");
    assert_eq!(shown[0]["session_id"], "w-tap");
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
    let rests = worker(
        "rests",
        "Rent",
        "idle",
        "Waits for Friday",
        "2026-12-28T10:00:00Z",
    );
    let mut iris = Iris::with(many.chain([rests]).collect(), vec![]);
    assert!(list(&iris)[1].starts_with("Idle, Rent, Waits for Friday"));
    assert_eq!(hopping_dots(&iris), 0);
    iris.world.advance(std::time::Duration::from_secs(1));
    let painted =
        |world: &mut World| (world.runtime().stats.commits, world.runtime().paint_count());
    let before = painted(&mut iris.world);
    iris.world.advance(std::time::Duration::from_secs(10));
    assert_eq!(painted(&mut iris.world), before);
}
#[test]
fn scrolling_to_the_end_shows_each_of_450_workers_once_while_one_starts_and_others_finish_or_open_again()
 {
    let mut workers: Vec<Worker> = (0..450).map(job).collect();
    for n in [30, 430] {
        workers[n] = at_work(job(n));
    }
    let mut iris = Iris::with(workers, vec![]);
    assert!(list(&iris).len() < 40, "the older ones wait");
    for _ in 0..12 {
        iris.scroll(-400.0);
    }

    let row = Target::key("worker.s-job060");
    iris.scroll_until(&row);
    let place = |iris: &Iris| iris.world.screen().bounds(row.clone()).unwrap()[1];
    let before = place(&iris);
    iris.becomes(at_work(worker(
        "new",
        "Job new",
        "working",
        "",
        "2026-11-12T08:59:00Z",
    )));
    for n in [30, 430] {
        iris.becomes(job(n));
    }
    for n in [10, 440] {
        iris.becomes(at_work(job(n)));
    }
    assert_eq!(
        place(&iris),
        before,
        "the row that is read stays in its place"
    );

    iris.scroll_to_the_top();
    let lines = iris.scroll_to_the_end();
    let mut seen = titles(&lines);
    seen.sort_unstable();
    let mut all: Vec<String> = (0..450).map(|n| format!("Job {n:03}")).collect();
    all.push("Job new".into());
    assert_eq!(seen, all);
}

#[test]
fn a_finished_worker_from_an_older_page_moves_up_at_once_when_it_works_again_and_when_it_asks() {
    let mut iris = Iris::with((0..300).map(job).collect(), vec![]);
    iris.scroll_to_the_end();
    iris.scroll_to_the_top();
    let session = |state: &str| Session {
        state: attn_protocol::SessionState::from_wire(state),
        ..at_work(job(250)).session.unwrap()
    };
    let is = |iris: &mut Iris, state: &str| {
        iris.world.daemon.emit(SessionStateChangedMessage {
            session: session(state),
            ..SessionStateChangedMessage::new()
        });
        iris.world.settle();
        list(iris)[..2].to_vec()
    };
    let working = is(&mut iris, "working");
    assert_eq!(working[0], "Working");
    assert!(working[1].starts_with("Working, Job 250"), "{working:?}");

    iris.world.daemon.emit(AsksUpdatedMessage {
        profile_id: ProfileID::new("work"),
        asks: vec![Ask {
            id: "a-job".into(),
            session_id: attn_protocol::SessionID::new("w-job250"),
            subject: "Which one?".into(),
            created_at: "2026-11-12T08:57:00Z".into(),
            ..Ask::default()
        }],
        ..AsksUpdatedMessage::new()
    });
    let asking = is(&mut iris, "waiting_input");
    assert_eq!(asking[0], "Needs you");
    assert!(
        asking[1].starts_with("Needs you, Job 250, Which one?"),
        "{asking:?}"
    );
}

#[test]
fn a_worker_that_works_while_its_page_is_read_is_done_once_its_agent_stops() {
    let mut workers: Vec<Worker> = (0..300).map(job).collect();
    let working = at_work(job(250)).session;
    workers[250].session = working.clone();
    let mut iris = Iris::with(workers, vec![]);
    iris.scroll_to_the_end();
    iris.scroll_to_the_top();
    assert!(list(&iris)[1].starts_with("Working, Job 250"));

    let stopped = Session {
        state: attn_protocol::SessionState::Idle,
        ..working.unwrap()
    };
    iris.world.daemon.emit(SessionStateChangedMessage {
        session: stopped,
        ..SessionStateChangedMessage::new()
    });
    iris.world.settle();
    let lines = list(&iris);
    assert_eq!(lines[0], "Earlier", "{lines:?}");
    assert!(lines[1].starts_with("Done, Job 000"), "{lines:?}");
}

#[test]
fn the_reading_place_stays_when_a_routine_runs_for_the_first_time() {
    let mut iris = Iris::with((0..300).map(job).collect(), vec![]);
    iris.scroll_to_the_end();
    let before = list(&iris);
    (iris.world.daemon).emit(routines(&[
        (7, "Monday invoices", ROUTINE_CHAT),
        (8, "Rent check", "w-rent"),
    ]));
    iris.world.settle();
    assert_eq!(list(&iris), before);
}

#[test]
fn older_workers_fold_into_the_requests_that_sent_them() {
    let sent = |n: usize| job(n).part_of(&format!("s-request{:03}", n / 2));
    let mut iris = Iris::with((0..300).map(sent).collect(), vec![]);
    iris.scroll(-1_000_000.0);
    iris.scroll_to_the_top();
    let all = iris.scroll_to_the_end();
    let rows: Vec<String> = (all.iter())
        .filter_map(|line| line.strip_prefix("Done, "))
        .map(|line| line.split(", ").take(2).collect::<Vec<_>>().join(", "))
        .collect();
    let requests: Vec<String> = (0..150)
        .map(|n| format!("Request {n:03}, 2 workers"))
        .collect();
    assert_eq!(rows, requests);
}

#[test]
fn a_search_that_loaded_older_workers_moves_none_into_a_routine_once_it_is_cleared() {
    let mut workers: Vec<Worker> = (0..250).map(job).collect();
    workers.extend((250..260).map(|n| job(n).of_the_routine()));
    let mut iris = Iris::with(workers, vec![]);
    iris.press("workers.search");
    iris.world.gesture(|app| app.type_text("j"));
    iris.world.settle();
    assert_eq!(titles(&iris.scroll_to_the_end()).len(), 260);

    iris.press("workers.search");
    iris.world.gesture(|app| app.press("backspace"));
    iris.world.settle();
    iris.scroll_to_the_top();
    let all = iris.scroll_to_the_end();
    assert_eq!(titles(&all).len(), 251);
    assert!(all.last().unwrap().contains("Monday invoices, 10 workers"));
}

#[test]
fn a_routine_says_how_many_workers_it_started_while_its_older_ones_are_not_read() {
    let mut workers: Vec<Worker> = (0..60).map(job).collect();
    workers.extend((60..310).map(|n| job(n).of_the_routine()));
    let mut iris = Iris::with(workers, vec![]);
    let line = |iris: &Iris| {
        let lines = list(iris);
        lines
            .into_iter()
            .find(|line| line.contains("Monday invoices"))
    };
    while line(&iris).is_none() {
        iris.scroll(-400.0);
    }
    let said = line(&iris).unwrap();
    assert!(said.contains("Monday invoices, 250 workers"), "{said}");

    (iris.world.daemon).emit(routine_named("Friday invoices"));
    iris.world.settle();
    let lines = iris.scroll_to_the_end();
    let named = |name: &str| lines.iter().filter(|line| line.contains(name)).count();
    assert_eq!((named("Monday"), named("Friday")), (0, 1), "{lines:?}");
}

#[test]
fn a_list_at_its_limit_loads_no_more_and_keeps_working() {
    let mut workers: Vec<Worker> = (0..900).map(job).collect();
    workers[5] = at_work(job(5));
    let mut iris = Iris::with(workers, vec![]);
    let lines = iris.scroll_to_the_end();
    assert!(
        (500..=600).contains(&titles(&lines).len()),
        "{}",
        lines.len()
    );
    let asked = iris.searches();
    iris.scroll(400.0);
    iris.scroll(-400.0);
    assert_eq!(iris.searches(), asked);

    iris.scroll_to_the_top();
    iris.becomes(at_work(worker(
        "new",
        "Job new",
        "working",
        "",
        "2026-11-12T08:59:00Z",
    )));
    assert!(list(&iris)[1].starts_with("Working, Job new"));
    iris.press("worker.s-job005");
    assert_eq!(iris.world.daemon.sent_of("desktop_show_session").len(), 1);
    iris.becomes(worker(
        "new",
        "Job new",
        "done",
        "Ready",
        "2026-11-12T08:59:00Z",
    ));
    let lines = list(&iris);
    assert_eq!(lines[2], "Earlier", "{lines:?}");
    assert!(lines[3].starts_with("Done, Job new"), "{lines:?}");

    iris.press("workers.search");
    (iris.world).gesture(|app| app.type_text("job 890"));
    iris.world.settle_until("the old worker is found", |world| {
        world
            .screen()
            .find(Target::key("worker.s-job890"))
            .is_some()
    });
}

#[test]
fn the_closed_tab_asks_the_garden_for_nothing_and_reads_all_anew_once_it_opens_again() {
    let mut iris = Iris::with((0..300).map(job).collect(), vec![]);
    iris.scroll_to_the_end();
    iris.press("tab.routines");
    let asked = iris.searches();
    iris.becomes(at_work(job(5)));
    let mut renamed = job(250);
    renamed.seed.title = "Job 250 again".into();
    iris.becomes(renamed);
    assert_eq!(iris.searches(), asked);

    iris.press("tab.workers");
    assert!(list(&iris)[1].starts_with("Working, Job 005"));
    let all = iris.scroll_to_the_end();
    assert_eq!(titles(&all).len(), 300);
    assert!(titles(&all).contains(&"Job 250 again"));
}
