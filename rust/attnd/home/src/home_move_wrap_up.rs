//! Before the home moves, its crew write their letters and the runs of its automations end. Whoever was closed or stopped for
//! it hears of the move's end.

use std::collections::HashSet;
use std::sync::Arc;

use attn_asks::automation::{Snapshot, Target};
use attn_asks::homemove::{Record, Side, Step, StoppedRun};
use attn_foundation::command::HandlerError;
use attn_foundation::protocol::timestamp;
use attn_foundation::who::Party;
use attn_garden::inbox::{Item, NOTICE};
use attn_protocol::{HomeMoveAgent, Session, SessionID};
use attn_rt::bus::Filter;
use attn_rt::{gojson, golang};
use attn_store::AUTOMATION_CANCEL_REASON_HOME_MOVED;
use attn_transcript::prompts::render_text;
use parking_lot::Mutex;
use tokio::sync::Notify;

use crate::home_move::Steps;
use crate::prelude::*;
use attnd_base::crew::members::undeclared;
use attnd_base::daemon::facts::{
    SESSION_CLOSED, SESSION_PTY_EXITED, SESSION_STATE_CHANGED, SESSION_TERMINATED,
    SESSION_UNREGISTERED,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub(super) const STEP_WRAPPING_UP: &str = "wrapping-up";

const CREW: &str = "crew";

const AUTOMATION: &str = "automation";

const IN_SESSION: &str = "in_session";

const WRITING_LETTER: &str = "writing_letter";

const RUNNING: &str = "running";

const CLOSED: &str = "closed";

const FINISHED: &str = "finished";

const STOPPED: &str = "stopped";

const HOLDS_AGENTS: &str =
    "the home is moving to another machine, and nothing starts until the move ends";

gojson::from_json! {
    /// What the fact of a changed state carries of the state that it changed to.
    struct StateChanged {
        snapshot: Option<ChangedTo>,
    }

    struct ChangedTo {
        state: String,
    }
}

/// An agent that the move waits for.
#[derive(Clone)]
pub struct MoveAgent {
    shown: HomeMoveAgent,
    member: String,
    profile: String,
    run: String,
    automation: i64,
}

impl MoveAgent {
    pub fn waited(&self) -> bool {
        matches!(&*self.shown.state, IN_SESSION | WRITING_LETTER | RUNNING)
    }
}

pub struct WrappedUp {
    pub agents: Vec<HomeMoveAgent>,
    pub stopped: Vec<StoppedRun>,
    pub closed_chiefs: Vec<String>,
}

/// What the Chiefs hear once the move has ended.
pub(super) struct MoveEnding {
    pub id: String,
    pub from: String,
    pub to: String,
    pub moved: bool,
    pub stopped: Vec<StoppedRun>,
    pub closed_chiefs: Vec<String>,
}

impl MoveEnding {
    pub fn of(record: &Record, moved: bool) -> MoveEnding {
        MoveEnding {
            id: record.id.clone(),
            from: record.from.name.clone(),
            to: record.to.name.clone(),
            moved,
            stopped: record.stopped_runs.clone(),
            closed_chiefs: record.closed_chiefs.clone(),
        }
    }
}

pub(super) fn wire_agents(agents: &[MoveAgent]) -> Vec<HomeMoveAgent> {
    agents.iter().map(|agent| agent.shown.clone()).collect()
}

/// Whether the move waits for the letter of the agent that asked for it, which cannot write it while it waits itself.
pub(super) fn waits_for_letter_of(agents: &[HomeMoveAgent], session: &str) -> bool {
    let writes =
        |agent: &HomeMoveAgent| *agent.session_id == *session && agent.state == WRITING_LETTER;
    !session.is_empty() && agents.iter().any(writes)
}

fn works(state: &str) -> bool {
    matches!(state, "working" | "launching")
}

#[methods]
impl Daemon {
    /// Why no agent starts: the home is moving to another machine.
    pub fn move_holds_agents(&self) -> Option<&'static str> {
        (self.home.moves.wraps_up() || self.role.held()).then_some(HOLDS_AGENTS)
    }

    async fn session_automation_works(&self, session: &Session) -> bool {
        match self.session_runtime_view(&session.id).await {
            Some(view) => works(&view.record.core.state),
            None => works(&session.state),
        }
    }

    /// Who works here that a move would cut off: the crew in session, and the runs of automations.
    pub(super) async fn home_agents(&self) -> Vec<MoveAgent> {
        let mut agents = Vec::new();
        let members = match self.read_crew_members().await {
            Ok(roster) => roster.members,
            Err(err) => {
                if !undeclared(&err) {
                    self.logf(&format!("home move: reading the crew: {err}"));
                }
                Vec::new()
            }
        };
        for member in members {
            if member.retired || !self.crew_binding_live(&member).await {
                continue;
            }
            agents.push(MoveAgent {
                shown: HomeMoveAgent {
                    kind: CREW.into(),
                    name: member.name,
                    session_id: member.binding_session,
                    state: IN_SESSION.into(),
                    chief: member.chief.then_some(true),
                    since: None,
                },
                member: member.id,
                profile: member.profile_id,
                run: String::new(),
                automation: 0,
            });
        }
        let runs = self.starting_runs().await;
        for session in self
            .store
            .across_profiles(
                "home move wrap-up enumerates running automation sessions across profiles",
            )
            .sessions("")
            .await
        {
            let Some(run) = runs.get(&session.id).map(|run| &run.provenance) else {
                continue;
            };
            if run.superseded.unwrap_or_default() || !self.session_automation_works(&session).await
            {
                continue;
            }
            let view = self.session_runtime_view(&session.id).await;
            let since = view.and_then(|view| view.record.core.state_since);
            let since = since.filter(|since| *since != golang::zero_time());
            agents.push(MoveAgent {
                shown: HomeMoveAgent {
                    kind: AUTOMATION.into(),
                    name: run.definition_name.clone(),
                    session_id: session.id,
                    state: RUNNING.into(),
                    since: Some(since.map_or(session.state_since, timestamp)),
                    chief: None,
                },
                member: String::new(),
                profile: session.profile_id,
                run: run.run_id.clone(),
                automation: run.definition_id,
            });
        }
        agents
    }

    /// Brings the agents up to date, and says whether any is still waited for.
    async fn follow_move_agents(
        &self,
        agents: &mut [MoveAgent],
        finished: &HashSet<SessionID>,
    ) -> bool {
        for agent in agents.iter_mut() {
            let session = &agent.shown.session_id;
            match &*agent.shown.state {
                IN_SESSION | WRITING_LETTER => {
                    let there = match self.crew_member(&agent.member).await {
                        Ok(member) => {
                            member.binding_session == *session
                                && self.crew_binding_live(&member).await
                        }
                        Err(_) => false,
                    };
                    if !there {
                        agent.shown.state = CLOSED.into();
                    }
                }
                RUNNING => {
                    match self
                        .store
                        .for_profile(&agent.profile)
                        .session(session)
                        .await
                    {
                        None => agent.shown.state = STOPPED.into(),
                        Some(open)
                            if finished.contains(session)
                                || !self.session_automation_works(&open).await =>
                        {
                            agent.shown.state = FINISHED.into();
                        }
                        Some(_) => {}
                    }
                }
                _ => {}
            }
        }
        agents.iter().any(MoveAgent::waited)
    }

    /// Asks the crew for their letters and waits until nobody works here any more. False when the move was cancelled first,
    /// or the daemon stops.
    pub(super) async fn wrap_up_for_move(
        self: &Arc<Self>,
        id: &str,
        steps: &mut Steps,
    ) -> (WrappedUp, bool) {
        let cancelled = self.home.moves.begin_wrap_up();
        let finished: Arc<Mutex<HashSet<SessionID>>> = Arc::default();
        let changed = Arc::new(Notify::new());
        let _follows = {
            let (d, finished, changed) = (self.clone(), finished.clone(), changed.clone());
            let facts = Filter::from([
                SESSION_STATE_CHANGED,
                SESSION_CLOSED,
                SESSION_UNREGISTERED,
                SESSION_TERMINATED,
                SESSION_PTY_EXITED,
            ]);
            self.bus.subscribe(facts, move |event| {
                let (d, finished, changed) = (d.clone(), finished.clone(), changed.clone());
                async move {
                    if event.name == SESSION_STATE_CHANGED
                        && let Some(session) = d
                            .store
                            .across_profiles(
                                "home move wrap-up watches session state changes across profiles",
                            )
                            .session(&event.subject)
                            .await
                    {
                        let changed = d.decode_fact::<Option<StateChanged>>(&event);
                        let told = changed.flatten().and_then(|changed| changed.snapshot);
                        let works = match told {
                            Some(told) => works(&told.state),
                            None => d.session_automation_works(&session).await,
                        };
                        if !works {
                            finished.lock().insert(session.id);
                        }
                    }
                    changed.notify_one();
                }
            })
        };
        let mut agents = self.home_agents().await;
        for agent in agents.iter_mut().filter(|agent| agent.shown.kind == CREW) {
            let session = &agent.shown.session_id;
            match self.request_crew_close_for(&agent.member, session).await {
                Ok(()) => agent.shown.state = WRITING_LETTER.into(),
                Err(err) => {
                    let name = &agent.shown.name;
                    self.logf(&format!("home move {id}: ask {name} to close: {err}"));
                }
            }
        }
        if !agents.is_empty() {
            steps.begin("wrap-up");
        }
        let mut ended = false;
        while !ended && !agents.is_empty() {
            let known = finished.lock().clone();
            let waits = self.follow_move_agents(&mut agents, &known).await;
            self.home.moves.show_wrap_up(id, wire_agents(&agents));
            steps.wait(wire_agents(&agents));
            if !waits {
                break;
            }
            tokio::select! {
                () = changed.notified() => {}
                () = cancelled.cancelled() => ended = true,
                () = self.life.done().cancelled() => ended = true,
            }
        }
        let mut wrapped = WrappedUp {
            agents: wire_agents(&agents),
            stopped: Vec::new(),
            closed_chiefs: Vec::new(),
        };
        for agent in agents {
            let state = &*agent.shown.state;
            let asked_to_close = state == CLOSED || ended && state == WRITING_LETTER;
            if agent.shown.chief.unwrap_or_default()
                && asked_to_close
                && !wrapped.closed_chiefs.contains(&agent.profile)
            {
                wrapped.closed_chiefs.push(agent.profile);
            } else if state == STOPPED {
                wrapped.stopped.push(StoppedRun {
                    automation: agent.shown.name,
                    definition_id: agent.automation,
                    run_id: agent.run,
                    session_id: agent.shown.session_id,
                    profile_id: agent.profile,
                    ran_command: false,
                });
            }
        }
        if !ended {
            let pending = self.stop_pending_runs_for_move(id).await;
            wrapped.stopped.extend(pending);
        }
        (wrapped, !ended)
    }

    async fn request_crew_close_for(
        &self,
        member: &str,
        session: &SessionID,
    ) -> Result<(), HandlerError> {
        let _starting = self.holding_crew_starts().await;
        let member = self.crew_member(member).await?;
        self.request_crew_close(&member, session).await?;
        Ok(())
    }

    /// Cancels the runs that no agent has yet. The new home would deliver them a second time.
    async fn stop_pending_runs_for_move(self: &Arc<Self>, id: &str) -> Vec<StoppedRun> {
        let _held = self.holding_automations().await;
        let pending = match self.store.pending_automation_runs().await {
            Ok(pending) => pending,
            Err(err) => {
                self.logf(&format!(
                    "home move {id}: list the runs waiting for delivery: {err}"
                ));
                return Vec::new();
            }
        };
        let mut stopped = Vec::new();
        for run in pending {
            let cancelled = self.cancel_automation_run(
                &run,
                AUTOMATION_CANCEL_REASON_HOME_MOVED,
                "the home moved to another machine before this run was delivered",
            );
            if let Err(err) = cancelled.await {
                self.logf(&format!("home move {id}: cancel run {}: {err}", run.id));
                continue;
            }
            let of = run.definition_id;
            let named = self
                .store
                .for_profile(&run.profile_id)
                .automation_definition_including_deleted(of)
                .await
                .ok()
                .flatten();
            stopped.push(StoppedRun {
                automation: named.map_or_else(|| format!("automation {of}"), |found| found.name),
                definition_id: of,
                run_id: run.id,
                ran_command: run.launched_at.is_some() && runs_command(&run.snapshot_json),
                session_id: String::new(),
                profile_id: run.profile_id,
            });
        }
        stopped
    }

    /// Mails the Chief of each profile whose Chief was closed or whose runs were stopped for the move.
    pub(super) async fn settle_move_agents(&self, ending: &MoveEnding) {
        let mut profiles = ending.closed_chiefs.clone();
        for run in &ending.stopped {
            if !profiles.contains(&run.profile_id) {
                profiles.push(run.profile_id.clone());
            }
        }
        let id = &ending.id;
        for profile in &profiles {
            let chief = self.chief_member(profile).await;
            let chief = chief.and_then(|chief| Some((chief.key?, chief.name)));
            let Some((key, name)) = chief else {
                self.logf(&format!(
                    "home move {id}: profile {profile} has no Chief to tell about the move"
                ));
                continue;
            };
            let runs = ending
                .stopped
                .iter()
                .filter(|run| run.profile_id == *profile);
            let runs = runs.map(|run| {
                let named = format!(
                    "- {} (automation {}): run {}",
                    run.automation, run.definition_id, run.run_id
                );
                match run.session_id.is_empty() {
                    true if run.ran_command => {
                        format!("{named} ran a command, which attn ended for the move")
                    }
                    true => format!("{named} was never delivered"),
                    false => format!("{named}, session {}", run.session_id),
                }
            });
            let runs = runs.collect::<Vec<_>>().join("\n");
            let to = Party::member(key).address();
            let carries = self.address_carries_agent_tools(&to).await.to_string();
            let moved = ending.moved.to_string();
            let told = [
                ("from", ending.from.as_str()),
                ("to", &ending.to),
                ("moved", &moved),
                ("runs", &runs),
                ("agent_tools", &carries),
            ];
            let item = Item {
                id: format!("home-move/{id}/{profile}"),
                to: to.clone(),
                kind: NOTICE.into(),
                hint: render_text("session", "start-cause-home-move", &[("to", &ending.to)]),
                text: render_text("crew", "home-move-ended", &told),
                source: String::new(),
                key: String::new(),
                notice: None,
            };
            match self.store.put_inbox(item, self.clock.wall()).await {
                Ok(_) => self.kick_inboxes(&[to]),
                Err(err) => {
                    self.logf(&format!("home move {id}: mail {name}: {err}"));
                }
            }
        }
    }

    /// Tells the Chiefs of a move that has ended, once.
    pub(super) async fn settle_ended_move(&self) {
        let latest = self.latest_home_move().await.ok().flatten();
        let Some(mut record) = latest.filter(|record| !record.settled) else {
            return;
        };
        let id = record.id.clone();
        let moved = match (&record.side, &record.step) {
            (Side::From, Step::Aborted) => {
                self.settle_move_agents(&MoveEnding::of(&record, false))
                    .await;
                if let Err(err) = self.forget_home_move(&id).await {
                    self.logf(&format!("home move {id}: forget the aborted move: {err}"));
                }
                return;
            }
            (Side::To, Step::Applied) => true,
            (Side::From, Step::RolledBack) if record.target_returned => false,
            _ => return,
        };
        self.settle_move_agents(&MoveEnding::of(&record, moved))
            .await;
        record.settled = true;
        if let Err(err) = self.write_home_move(&record).await {
            self.logf(&format!(
                "home move {id}: record that its agents are settled: {err}"
            ));
        }
    }
}

fn runs_command(snapshot_json: &str) -> bool {
    gojson::parse::<Snapshot>(snapshot_json.as_bytes())
        .is_ok_and(|snapshot| matches!(snapshot.target(), Target::Command(_)))
}
