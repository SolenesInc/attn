//! The Workers tab of a bot's details.

use std::sync::{Arc, Mutex};

use attn_protocol::{
    Ask, AutomationState, AutomationStatesMessage, GardenSearchHit, GardenSearchResultMessage,
    InitialStateMessage, Profile, Seed, SeedEdge, Session, SessionStateChangedMessage,
};
use attn_testkit::{Daemon, Target, World, message};
use serde_json::{Value, json};

use super::bots::{bot, bot_desktop, bot_session, deliver_empty_chat, the_bots_module, with_bots};

const BOT_CHAT: &str = "s-iris";
const ROUTINE_CHAT: &str = "s-invoices";

struct Worker {
    seed: Seed,
    session: Option<Session>,
    of_the_routine: bool,
}

fn worker(id: &str, title: &str, state: &str, says: &str, minute: u32) -> Worker {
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
            created_at: format!("2026-03-02T10:{minute:02}:00Z"),
            ..Seed::default()
        },
        session: (!is_over).then_some(session),
        of_the_routine: false,
    }
}

impl Worker {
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
        let mut sessions = vec![bot_session(BOT_CHAT, "iris", "Iris", "idle")];
        sessions.extend(workers.iter().filter_map(|worker| worker.session.clone()));
        let seeds = (workers.iter()).filter(|worker| worker.session.is_some());
        let mut seeds: Vec<Seed> = seeds.map(|worker| worker.seed.clone()).collect();
        seeds.push(Seed {
            id: "s-flats".into(),
            profile_id: "work".into(),
            title: "Flats to compare".into(),
            status: "growing".into(),
            last_execution_id: Some(BOT_CHAT.into()),
            ..Seed::default()
        });
        let state = with_bots(
            InitialStateMessage {
                selected_profile_id: Some("work".into()),
                profiles: Some(vec![Profile {
                    id: "work".into(),
                    name: "Work".into(),
                    current_desktop_id: "work/desktop_1".into(),
                    ..Profile::default()
                }]),
                desktops: Some(vec![bot_desktop(BOT_CHAT, "Iris", &[page()], 1)]),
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

#[test]
fn scratch() {
    let ask = Ask {
        id: "a-photos".into(),
        session_id: "w-photos".into(),
        subject: "Delete the 214 blurry photos?".into(),
        created_at: "2026-03-02T10:20:00Z".into(),
        ..Ask::default()
    };
    let mut iris = Iris::with(
        vec![
            worker("photos", "Lisbon photos", "waiting_input", "Sorted 640", 9),
            worker("mill", "Mill Lane 12", "working", "Reading the lease", 5).part_of("s-flats"),
            worker("birch", "Birch Street 4", "done", "Needs a new kitchen", 4).part_of("s-flats"),
            worker(
                "dinner",
                "Dinner on Friday",
                "working",
                "Calling the second restaurant",
                2,
            ),
            worker("inv1", "Invoices of 23 February", "done", "9 sorted", 0).of_the_routine(),
            worker(
                "inv2",
                "Invoices of 2 March",
                "done",
                "7 sorted, none unusual",
                1,
            )
            .of_the_routine(),
            worker(
                "tap",
                "Tap letter draft",
                "done",
                "letter-draft.md, not sent",
                3,
            ),
            worker(
                "pass",
                "Passport appointment",
                "failed",
                "The page asks for your own login",
                6,
            ),
        ],
        vec![ask],
    );
    iris.press("tab.workers");
    let s = iris.world.screen().to_string();
    println!("{s}");
    iris.press("workers.s-flats");
    println!("=====\n{}", iris.world.screen());
    panic!();
}
