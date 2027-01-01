//! The order of the queue in the cases of `testdata/queue_order.json`, which the apps show too.

#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use attn_protocol::SessionID;
use attn_session_monitor::queue_order::{Place, QueueWalk, Waiting, branch_of};
use serde::Deserialize;

#[derive(Deserialize)]
struct Cases {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    case: String,
    agents: BTreeMap<String, Agent>,
    #[serde(default)]
    pinned: Vec<String>,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
struct Agent {
    started_by: Option<String>,
}

#[derive(Deserialize)]
struct Step {
    say: String,
    waiting: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    priority: Vec<String>,
    #[serde(default)]
    offline: Vec<String>,
    on_screen: Option<String>,
    order: Vec<String>,
    next: Vec<Option<String>>,
}

impl Case {
    fn branch(&self, agent: &str) -> String {
        let above = |at: &String| self.agents[at].started_by.clone();
        let chain = std::iter::successors(above(&agent.to_string()), above);
        let chain: Vec<SessionID> = chain.map(SessionID::new).collect();
        let pinned = |id: &SessionID| self.pinned.iter().any(|pinned| pinned == id.as_str());
        branch_of(&SessionID::new(agent), &chain, pinned).into_inner()
    }

    fn waiting(&self, step: &Step) -> Vec<Waiting> {
        let waits = step.waiting.iter().map(|(agent, with)| Waiting {
            place: Place::Agent(SessionID::new(agent)),
            branch: self.branch(agent),
            since: with.iter().map(|at| clock(at)).min().unwrap(),
            with: with.clone(),
            priority: step.priority.contains(agent),
            offline: step.offline.contains(agent),
        });
        waits.collect()
    }
}

fn clock(at: &str) -> SystemTime {
    let (hours, minutes) = at.split_once(':').unwrap();
    let minutes = hours.parse::<u64>().unwrap() * 60 + minutes.parse::<u64>().unwrap();
    SystemTime::UNIX_EPOCH + Duration::from_secs(minutes * 60)
}

fn name(place: &Place) -> String {
    match place {
        Place::Agent(id) => id.to_string(),
        Place::Ask(id) => id.clone(),
    }
}

#[test]
fn the_queue_keeps_a_branch_together_and_says_who_comes_next() {
    let cases: Cases = serde_json::from_str(include_str!("../testdata/queue_order.json")).unwrap();
    let mut wrong = Vec::new();
    for case in &cases.cases {
        let mut walk = QueueWalk::default();
        walk.order(Vec::new(), None);
        for step in &case.steps {
            let on_screen = step.on_screen.as_ref().map(SessionID::new);
            let placed = walk.order(case.waiting(step), on_screen);
            let order: Vec<String> = placed.iter().map(|one| name(&one.place)).collect();
            let next = placed
                .iter()
                .map(|one| one.next.map(|at| order[at].clone()));
            let next: Vec<Option<String>> = next.collect();
            if (&order, &next) != (&step.order, &step.next) {
                let (case, say) = (&case.case, &step.say);
                wrong.push(format!("{case}: {say}: {order:?} then {next:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
