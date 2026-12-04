//! The automations queue on the desktops, grouped by the automation whose run started each
//! agent: the agents that need the user oldest first, then the ones still working, then the
//! finished ones newest first. ⌘⇧J opens the oldest owed turn of the automations queue.

use std::collections::{BTreeMap, HashMap};

use attn_client::Facts;
use attn_protocol::{AutomationProvenance, Session};
use rune::Tx;

use crate::State;
use crate::sidebar::queue::{automation_bands, is_snoozed};

const LIVE: [&str; 4] = ["launching", "working", "scheduled", "recoverable"];

pub(crate) struct Group<'a> {
    pub(crate) id: i64,
    pub(crate) name: String,
    /// The current runs and their delegates; a superseded singleton session is left out.
    pub(crate) runs: Vec<&'a Session>,
    /// Every reachable agent owed an unsnoozed turn, including superseded runs.
    pub(crate) needing_you: Vec<&'a Session>,
}

pub(crate) fn needs_you(run: &Session, facts: &Facts, now_ms: i64) -> bool {
    run.turn_owed == Some(true)
        && !is_snoozed(run.turn_snoozed_until.as_deref(), now_ms)
        && !crate::outpost::offline(run, facts)
}

fn phase(run: &Session, facts: &Facts, now_ms: i64) -> u8 {
    if needs_you(run, facts, now_ms) {
        0
    } else if LIVE.contains(&run.state.as_str()) {
        1
    } else {
        2
    }
}

/// The run an agent descends from down its dispatcher chain, when that run is still listed.
fn started_by<'a>(
    session: &'a Session,
    by_id: &HashMap<&str, &'a Session>,
) -> Option<&'a AutomationProvenance> {
    let mut current = session;
    for _ in 0..=by_id.len() {
        if let Some(automation) = &current.automation {
            return Some(automation);
        }
        current = by_id
            .get(current.dispatcher_session_id.as_deref()?)
            .copied()?;
    }
    None
}

/// `agents` of the automations queue grouped by the automation that started them. An agent whose
/// run is no longer listed sits in a group of its own kind.
fn groups<'a>(
    agents: impl IntoIterator<Item = &'a Session>,
    facts: &Facts,
    now_ms: i64,
) -> Vec<Group<'a>> {
    let by_id: HashMap<&str, &Session> =
        facts.sessions.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut by_definition: BTreeMap<i64, Group<'a>> = BTreeMap::new();
    for session in agents {
        let (id, name) = match started_by(session, &by_id) {
            Some(automation) => (automation.definition_id, automation.definition_name.clone()),
            None => (0, "Delegated from a closed run".to_owned()),
        };
        by_definition
            .entry(id)
            .or_insert_with(|| Group {
                id,
                name,
                runs: Vec::new(),
                needing_you: Vec::new(),
            })
            .runs
            .push(session);
    }
    let mut groups: Vec<Group<'a>> = by_definition
        .into_values()
        .map(|mut group| {
            group.runs.sort_by(|a, b| {
                let (pa, pb) = (phase(a, facts, now_ms), phase(b, facts, now_ms));
                let by_time = match pa {
                    0 => a.turn_opened_at.cmp(&b.turn_opened_at),
                    2 => b.state_since.cmp(&a.state_since),
                    _ => std::cmp::Ordering::Equal,
                };
                pa.cmp(&pb).then(by_time).then_with(|| a.id.cmp(&b.id))
            });
            group.needing_you = group
                .runs
                .iter()
                .copied()
                .filter(|run| needs_you(run, facts, now_ms))
                .collect();
            group.runs.retain(|run| {
                run.automation
                    .as_ref()
                    .is_none_or(|a| a.superseded != Some(true))
            });
            group
        })
        .filter(|g| !g.runs.is_empty() || !g.needing_you.is_empty())
        .collect();
    groups.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    groups
}

/// The automations queue of the selected profile, by automation.
pub(crate) fn on_desktops(facts: &Facts, now_ms: i64) -> Vec<Group<'_>> {
    let bands = automation_bands(facts, now_ms);
    let agents = bands
        .turns
        .iter()
        .chain(&bands.settled)
        .chain(&bands.snoozed)
        .map(|row| row.session);
    groups(agents, facts, now_ms)
}

pub(crate) fn turn_opened_order(at: Option<&str>) -> (bool, Option<&str>) {
    (at.is_none(), at)
}

/// The turn ⌘⇧J opens: the oldest owed turn of the automations queue on a reachable machine.
pub(crate) fn oldest_owed(facts: &Facts, now_ms: i64) -> Option<&Session> {
    automation_bands(facts, now_ms).head()
}

/// ⌘⇧J: opens the oldest owed turn of the automations queue, as ⌘J does for the queue.
pub(crate) fn open_oldest(state: &mut State, tx: &mut Tx) {
    let next = oldest_owed(&state.facts, state.wall_ms()).map(|s| s.id.clone());
    if let Some(id) = next {
        crate::sidebar::open_agent(state, &id, tx);
    }
}

#[cfg(test)]
mod tests {
    use attn_protocol::AutomationProvenance;

    use super::*;

    const NOW: &str = "2026-09-26T12:00:00Z";

    fn now() -> i64 {
        crate::sidebar::queue::epoch_ms(NOW).unwrap()
    }

    fn run(id: &str, definition: &str, state: &str) -> Session {
        let (definition_id, name) = match definition {
            "docs" => (1, "nightly docs"),
            _ => (2, "pr reviewer"),
        };
        Session {
            id: id.into(),
            state: state.into(),
            automations_queue: Some(true),
            automation: Some(AutomationProvenance {
                definition_id,
                definition_name: name.into(),
                ..AutomationProvenance::default()
            }),
            ..Session::default()
        }
    }

    fn owed(mut session: Session, opened_at: &str) -> Session {
        session.turn_owed = Some(true);
        session.turn_opened_at = Some(opened_at.into());
        session
    }

    fn since(mut session: Session, at: &str) -> Session {
        session.state_since = at.into();
        session
    }

    fn ids(runs: &[&Session]) -> Vec<String> {
        runs.iter().map(|r| r.id.clone()).collect()
    }

    #[test]
    fn runs_needing_you_come_oldest_first_then_live_runs_then_finished_runs_newest_first() {
        let sessions = [
            since(
                run("finished-old", "review", "idle"),
                "2026-09-25T08:00:00Z",
            ),
            owed(
                run("asking-new", "review", "waiting_input"),
                "2026-09-26T11:00:00Z",
            ),
            run("live", "review", "working"),
            since(
                run("finished-new", "review", "idle"),
                "2026-09-26T10:00:00Z",
            ),
            owed(
                run("asking-old", "review", "waiting_input"),
                "2026-09-26T09:00:00Z",
            ),
        ];
        let groups = groups(&sessions, &Facts::default(), now());

        assert_eq!(groups.len(), 1);
        assert_eq!(
            ids(&groups[0].runs),
            [
                "asking-old",
                "asking-new",
                "live",
                "finished-new",
                "finished-old"
            ]
        );
        assert_eq!(ids(&groups[0].needing_you), ["asking-old", "asking-new"]);
    }

    #[test]
    fn a_snoozed_run_does_not_need_you() {
        let mut snoozed = owed(
            run("snoozed", "docs", "waiting_input"),
            "2026-09-26T09:00:00Z",
        );
        snoozed.turn_snoozed_until = Some("2026-09-26T13:00:00Z".into());
        let asking = owed(
            run("asking", "docs", "waiting_input"),
            "2026-09-26T10:00:00Z",
        );
        let sessions = [&snoozed, &asking];
        let groups = groups(sessions, &Facts::default(), now());

        assert_eq!(ids(&groups[0].runs), ["asking", "snoozed"]);
        assert_eq!(ids(&groups[0].needing_you), ["asking"]);
    }
}
