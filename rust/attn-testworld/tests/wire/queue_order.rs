use std::time::Duration;

use attn_protocol::{
    DesktopShowSessionMessage, ProfileActionResultMessage, ProfileID, QueueOrder,
    QueueOrderUpdatedMessage, SessionID, SetSessionPriorityMessage, SettingsUpdatedMessage,
};
use attn_testworld::{App, CLAUDE, Client, Run, World, settle_turn};
use serde_json::{Value, json};

use crate::queue_v2::{answer, ask, working};
use crate::session_ledger_profile::create_profile;

/// A lead that started a tester and an importer, and an indexer of nobody. Each works and waits for nothing.
struct Shop {
    app: App,
    cli: Client,
    lead: String,
    tester: String,
    importer: String,
    indexer: String,
    _runs: Vec<Run>,
    w: World,
}

fn shop(mut w: World) -> Shop {
    let (app, cli) = (w.app(), w.client());
    app.set("queue_mode_enabled", "true");
    app.set("queue_v2_enabled", "true");
    let (lead, lead_runs) = working(&w, &app);
    let (indexer, indexer_runs) = working(&w, &app);
    let delegate = |task: &str| {
        let made = cli.delegate(&lead, CLAUDE, "terminal", &w.path(task), task);
        let session = made.session_id.into_inner();
        let run = w.launched(&session);
        run.prompted();
        (session, run)
    };
    let (tester, tester_runs) = delegate("tester");
    let (importer, importer_runs) = delegate("importer");
    Shop {
        _runs: vec![lead_runs, indexer_runs, tester_runs, importer_runs],
        app,
        cli,
        lead,
        tester,
        importer,
        indexer,
        w,
    }
}

impl Shop {
    /// Each asks a minute after the one before.
    fn ask(&self, agents: &[&String]) -> Vec<String> {
        let asks = agents.iter().map(|agent| {
            self.w.advance(Duration::from_mins(1));
            ask(&self.cli, agent, "Go on?", true)
        });
        asks.collect()
    }

    fn all_three_wait(&self) -> (Vec<String>, QueueOrder) {
        let asks = self.ask(&[&self.tester, &self.indexer, &self.importer]);
        let agents = [&self.tester, &self.importer, &self.indexer];
        (asks, await_order(&self.app, &agents))
    }
}

fn names(order: &QueueOrder) -> Vec<&str> {
    let named = order.places.iter().map(|place| {
        let agent = place.session_id.as_ref().map(SessionID::as_str);
        agent.or(place.ask_id.as_deref()).unwrap()
    });
    named.collect()
}

fn await_order(app: &App, agents: &[&String]) -> QueueOrder {
    let is_it = |m: &QueueOrderUpdatedMessage| {
        m.queue_order
            .as_ref()
            .is_some_and(|order| names(order) == agents)
    };
    app.await_event("queue_order_updated", is_it)
        .queue_order
        .unwrap()
}

/// The place that comes after the agent's.
fn after<'a>(order: &'a QueueOrder, agent: &str) -> Option<&'a str> {
    let names = names(order);
    let at = names.iter().position(|name| *name == agent).unwrap();
    order.places[at].next.map(|next| names[next as usize])
}

fn shows(app: &App, session: &str) {
    let show = DesktopShowSessionMessage {
        request_id: format!("show {session}"),
        session_id: SessionID::new(session),
        ..DesktopShowSessionMessage::new()
    };
    let shown = |m: &ProfileActionResultMessage| m.request_id == show.request_id;
    let shown: ProfileActionResultMessage = app.request(&show, "profile_action_result", shown);
    assert!(shown.success, "{shown:?}");
}

fn gives_priority(app: &App, session: &str) {
    app.send(&SetSessionPriorityMessage {
        session_id: SessionID::new(session),
        priority: true,
        ..SetSessionPriorityMessage::new()
    });
}

#[test]
fn a_branch_is_finished_before_the_oldest_other_request() {
    let shop = shop(World::new(&[CLAUDE]));
    let (app, lead) = (&shop.app, &shop.lead);
    let (tester, importer, indexer) = (&shop.tester, &shop.importer, &shop.indexer);

    let (asks, all) = shop.all_three_wait();
    assert_eq!(after(&all, tester), Some(importer.as_str()));
    shows(app, indexer);
    shows(app, tester);
    shop.ask(&[lead]);
    let late = await_order(app, &[tester, importer, indexer, lead]);
    assert!(late.revision > all.revision);

    answer(app, &asks[2]);
    let order = await_order(app, &[tester, indexer, lead]);
    assert_eq!(after(&order, tester), Some(indexer.as_str()));
}

#[test]
fn an_agent_with_priority_comes_next_and_then_the_rest_of_the_branch() {
    let shop = shop(World::new(&[CLAUDE]));
    let (app, tester, importer) = (&shop.app, &shop.tester, &shop.importer);
    let indexer = &shop.indexer;
    let (asks, _) = shop.all_three_wait();
    shows(app, tester);
    gives_priority(app, indexer);
    let order = await_order(app, &[indexer, tester, importer]);
    assert_eq!(after(&order, tester), Some(indexer.as_str()));
    answer(app, &asks[0]);
    await_order(app, &[indexer, importer]);
    shows(app, indexer);
    answer(app, &asks[1]);
    await_order(app, &[importer]);
    answer(app, &asks[2]);
    await_order(app, &[]);
}

#[test]
fn two_apps_and_a_phone_get_one_order_that_outlives_a_restart() {
    let mut shop = shop(World::with_cloud(&[CLAUDE]));
    let phone = shop.w.phone(&shop.app);
    let second = shop.w.app();
    let agents = [&shop.tester, &shop.importer, &shop.indexer];
    shop.ask(&[&shop.tester, &shop.indexer, &shop.importer]);
    let first = await_order(&shop.app, &agents);
    let other = await_order(&second, &agents);
    assert_eq!(json!(first), json!(other));
    let told = phone.await_event("sessions", |told| {
        let places = told["queue_order"]["places"].as_array();
        places.is_some_and(|places| places.len() == 3)
    });
    assert_eq!(told["queue_order"], json!(first));
    let sessions = told["sessions"].as_array().unwrap();
    let tester = sessions
        .iter()
        .find(|s| s["id"] == shop.tester.as_str())
        .unwrap();
    assert_eq!(tester["dispatcher_session_id"], shop.lead.as_str());

    shop.w.restart();
    let app = shop.w.app();
    let again = app
        .initial
        .queue_order
        .as_ref()
        .expect("the first screen has the order");
    assert_eq!(names(again), names(&first));
    assert!(again.revision > first.revision);
    app.set("queue_v2_enabled", "false");
    app.await_event("queue_order_updated", |m: &Value| {
        m["queue_order"].is_null()
    });
}

#[test]
fn an_order_holds_the_profiles_own_agents_alone() {
    let mut w = World::new(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    app.set("queue_mode_enabled", "true");
    app.set("queue_v2_enabled", "true");
    let other = create_profile(&app, "Other shop");
    let others = w.app_on(other.id.as_str());
    let starts = |app: &App, profile: &str| {
        let agent = w.spawn(app, CLAUDE, &w.path("shop"), |spawn| {
            spawn.profile_id = ProfileID::new(profile);
        });
        let run = w.launched(&agent);
        app.type_line(&agent, "release it");
        run.prompted();
        settle_turn(app, &agent);
        (agent, run)
    };
    let (here, _here) = starts(&app, &app.selected_profile());
    let (there, _there) = starts(&others, other.id.as_str());

    ask(&cli, &here, "Go on?", true);
    await_order(&app, &[&here]);
    ask(&cli, &there, "Go on?", true);
    await_order(&others, &[&there]);
    w.settle();
    let sent = app.take_events::<QueueOrderUpdatedMessage>("queue_order_updated");
    for order in sent.iter().filter_map(|m| m.queue_order.as_ref()) {
        assert!(names(order).iter().all(|id| *id == here), "{order:?}");
    }
}

#[test]
fn a_profile_folds_its_queue_for_itself_and_over_a_restart() {
    let mut w = World::new(&[]);
    let (app, second) = (w.app(), w.app());
    let other = create_profile(&app, "Other shop").id;
    let others = w.app_on(other.as_str());
    let folds = |app: &App| app.initial.settings.as_ref().unwrap()["queue.fold"].clone();
    assert_eq!([folds(&app), folds(&others)], ["false", "false"]);

    app.set("queue.fold", "true");
    second.await_event("settings_updated", |told: &SettingsUpdatedMessage| {
        let settings = told.settings.as_ref();
        settings.is_some_and(|settings| settings["queue.fold"] == "true")
    });
    w.restart();
    let (app, others) = (w.app(), w.app_on(other.as_str()));
    assert_eq!([folds(&app), folds(&others)], ["true", "false"]);
    app.set("queue.fold", "");
    assert_eq!(folds(&w.app()), "false");
}

#[test]
fn a_phone_folds_the_queue_of_its_profile_as_the_desktop_does() {
    let mut w = World::with_cloud(&[CLAUDE]);
    let first = w.app();
    let other = create_profile(&first, "Other shop").id;
    let app = w.app_on(other.as_str());
    let phone = w.phone(&app);
    first.set("queue.fold", "true");
    app.set("queue_mode_enabled", "true");
    app.set("queue_v2_enabled", "true");
    let folded = |told: &Value| told["queue_order"].is_object() && told["queue_fold"] == true;
    let unfolded = |told: &Value| told["queue_order"].is_object() && told["queue_fold"].is_null();
    phone.await_event("sessions", unfolded);

    app.set("queue.fold", "true");
    phone.await_event("sessions", folded);

    let asked = json!({"cmd": "queue_fold_set", "request_id": "unfold", "fold": false});
    let answered = phone.request(&asked, "queue_fold_set_result", "unfold");
    assert!(answered["error"].is_null(), "{answered}");
    phone.await_event("sessions", unfolded);
    app.await_event("settings_updated", |told: &SettingsUpdatedMessage| {
        let settings = told.settings.as_ref();
        settings.is_some_and(|settings| settings["queue.fold"] == "false")
    });
    let of_first = w.app().initial.settings.as_ref().unwrap()["queue.fold"].clone();
    assert_eq!(of_first, "true");
}

#[test]
fn a_phone_sees_an_agent_whose_seed_waits_above_the_one_that_it_started() {
    let mut w = World::with_cloud(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    let phone = w.phone(&app);
    let (lead, _lead_runs) = working(&w, &app);
    let planner = cli.delegate(&lead, CLAUDE, "terminal", &w.path("plan"), "Plan");
    let planner_run = w.launched(planner.session_id.as_str());
    planner_run.prompted();
    let builder = cli.delegate(
        planner.session_id.as_str(),
        CLAUDE,
        "terminal",
        &w.path("build"),
        "Build",
    );
    let builder_run = w.launched(builder.session_id.as_str());
    builder_run.prompted();

    let wait = json!({"seed": planner.seed_id, "next": "Review the build", "in": "6h"});
    let _: Value = cli.run_as(planner.session_id.as_str(), "seed wait", wait);
    planner_run.exit(0);
    let told = phone.await_event("sessions", |told| {
        let listed = told["sessions"].as_array().unwrap();
        listed.len() == 2
            && listed
                .iter()
                .all(|s| s["id"] != planner.session_id.as_str())
    });
    let listed = told["sessions"].as_array().unwrap();
    let below = listed
        .iter()
        .find(|s| s["id"] == builder.session_id.as_str());
    let above = &below.unwrap()["closed_dispatchers"];
    assert_eq!(above[0]["id"], planner.session_id.as_str(), "{told}");
    assert_eq!(above[0]["dispatcher_session_id"], lead.as_str());
}
