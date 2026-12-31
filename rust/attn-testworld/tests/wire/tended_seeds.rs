use attn_protocol::{
    AgentListResult, AgentPeekResult, CrewStartResult, ListResult, SeedPlantResult, TendedSeed,
};
use attn_testworld::{CLAUDE, Client, World};
use serde_json::{Value, json};

#[test]
fn the_tools_show_every_seed_an_agent_holds_and_not_only_the_one_it_was_sent_to() {
    let w = World::new(&[CLAUDE]);
    let cli = w.client();
    let keel = json!({"name": "Keel", "agent": CLAUDE});
    let _: Value = cli.run("crew create", keel);
    let started: CrewStartResult = cli.run("crew start", json!({"member": "Keel"}));
    let keel = started.session_id;
    w.launched(keel.as_str()).prompted();
    let work = w.path("shop");
    let sent = cli.delegate(
        keel.as_str(),
        CLAUDE,
        "terminal",
        &work,
        "Add a discount field",
    );
    let worker = sent.session_id;
    let stake = stake(&cli, worker.as_str());
    let extra = plant(&cli, "Round the totals");
    tend(&cli, worker.as_str(), &extra);
    assert_eq!(seeds_shown(&cli, keel.as_str()), []);

    let both = seeds_shown(&cli, worker.as_str());
    let round = (extra, "Round the totals".to_string());
    assert_eq!(both.len(), 2, "{both:?}");
    assert!(both.contains(&(stake.clone(), "Add a discount field".into())));
    assert!(both.contains(&round));

    let harvest = json!({"seed": stake, "reason": "Shipped."});
    let _: Value = cli.run_as(worker.as_str(), "seed harvest", harvest);
    assert_eq!(seeds_shown(&cli, worker.as_str()), [round]);

    let gate = plant(&cli, "Mend the gate");
    tend(&cli, keel.as_str(), &gate);
    let held = [(gate, "Mend the gate".to_string())];
    assert_eq!(seeds_shown(&cli, keel.as_str()), held);
}

fn plant(cli: &Client, title: &str) -> String {
    let planted: SeedPlantResult = cli.run("seed plant", json!({"title": title}));
    planted.id
}

fn tend(cli: &Client, session: &str, seed: &str) {
    let _: Value = cli.run_as(session, "seed tend", json!({"seed": seed}));
}

fn stake(cli: &Client, session: &str) -> String {
    let listed: ListResult = cli.run("list", json!({}));
    let mut sessions = listed.sessions.into_iter();
    let row = sessions.find(|row| row.id.as_str() == session).unwrap();
    row.seed_id.unwrap()
}

fn seeds_shown(cli: &Client, session: &str) -> Vec<(String, String)> {
    let listed: ListResult = cli.run("list", json!({}));
    let agents: AgentListResult = cli.run("agent list", json!({}));
    let peeked: AgentPeekResult = cli.run("agent peek", json!({"target": session}));
    let mut listed = listed.sessions.into_iter();
    let mut agents = agents.agents.into_iter();
    let listed = listed
        .find(|row| row.id.as_str() == session)
        .unwrap()
        .tended_seeds;
    let agents = agents.find(|row| row.id == session).unwrap().tended_seeds;
    let shown = [listed, agents, peeked.tended_seeds].map(named);
    assert_eq!(shown[0], shown[1], "list and agent list");
    assert_eq!(shown[0], shown[2], "list and agent peek");
    let [shown, ..] = shown;
    shown
}

fn named(seeds: Vec<TendedSeed>) -> Vec<(String, String)> {
    seeds
        .into_iter()
        .map(|seed| (seed.id, seed.title))
        .collect()
}
