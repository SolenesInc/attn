use attn_protocol::go_values::STATE_IDLE;
use attn_protocol::{GardenSearchMessage, GardenSearchResultMessage};
use attn_testworld::{App, CODEX, Client, World};
use serde_json::{Value, json};

#[test]
fn a_search_for_the_workers_of_a_bot_or_a_session_leaves_out_the_steps_of_their_own_work() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    for setting in ["chat_agents_enabled", "modules_enabled", "bots_enabled"] {
        app.set(setting, "true");
    }
    app.set("new_chat_harness", CODEX);
    let bot: Value = cli.run("bot new", json!({"name": "Ledger"}));
    let [bot, chat] = ["id", "session_id"].map(|key| bot[key].as_str().unwrap().to_owned());
    app.await_session(&chat, |s| s.state == STATE_IDLE);

    let (worker, work) = starts(&w, &cli, &chat, "Draft the letter");
    let step = tends_a_step(&cli, &worker, "First step", &work);
    tends_a_step(&cli, &worker, "Step below the step", &step);
    let (helper, help) = starts(&w, &cli, &worker, "Look up the landlord");
    tends_a_step(&cli, &helper, "First step", &help);
    tends_a_step(&cli, &worker, "Step in the work of its helper", &help);

    assert_eq!(workers_of(&app, &bot, ""), [&*help, &*work], "of the bot");
    assert_eq!(workers_of(&app, &chat, ""), [&*help, &*work], "of its chat");
    assert_eq!(workers_of(&app, &worker, ""), [&*help], "of the worker");
    assert_eq!(
        workers_of(&app, &bot, "step"),
        [""; 0],
        "with a step's word"
    );
}

fn starts(w: &World, cli: &Client, by: &str, task: &str) -> (String, String) {
    let started = cli.delegate(by, CODEX, "chat", &w.path("shop"), task);
    (started.session_id.to_string(), started.seed_id)
}

fn tends_a_step(cli: &Client, agent: &str, title: &str, above: &str) -> String {
    let planted = json!({"title": title, "part_of": above});
    let planted: Value = cli.run_as(agent, "seed plant", planted);
    let step = planted["id"].as_str().unwrap().to_owned();
    let _: Value = cli.run_as(agent, "seed tend", json!({"seed": step}));
    step
}

fn workers_of(app: &App, above: &str, words: &str) -> Vec<String> {
    let search = GardenSearchMessage {
        request_id: format!("{above}|{words}"),
        terms: Some(words.split_whitespace().map(str::to_owned).collect()),
        is: Some(vec!["any".into()]),
        worker_of: Some(above.into()),
        ..GardenSearchMessage::new()
    };
    let found = app.request(
        &search,
        "garden_search_result",
        |found: &GardenSearchResultMessage| found.request_id == search.request_id,
    );
    assert!(found.success, "{:?}", found.error);
    assert_eq!(found.total as usize, found.hits.len());
    found.hits.into_iter().map(|hit| hit.seed.id).collect()
}
