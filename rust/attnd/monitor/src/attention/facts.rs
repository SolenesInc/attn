//! What a session is judged on: its state, what may wake it, whom its result goes to and what its agents do.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::command::{Caller, HandlerError};
use attn_foundation::who::{Actor, Party};
use attn_garden::garden::{Execution, Seed, closed};
use attn_garden::inbox::SEED_UPDATE;
use attn_harness::attention::{
    Automation, Background, Delegate, DoneWorker, Facts, LAST_MESSAGE_MAX_CHARS, Launch, Pr,
    Recipient, RunStarter, Task, Tool, Wake, WakeKind, age_of,
};
use attn_harness::harness::Kind;
use attn_harness::{Error, attention};
use attn_protocol::go_values::STATUS_GROWING;
use attn_protocol::{
    BuiltinDelegationRole, MonitorLastAssistantMessage, MonitorLastAssistantResult, Session,
    SessionID, SessionState,
};
use attn_rt::{CancelCtx, golang};
use attn_session_monitor::{BackgroundTask, TurnStamps, View};
use attn_store::InboxDelivery;
use futures_util::future::BoxFuture;

use crate::attention::ledger::{last_heard_from, turn_owed};
use crate::prelude::*;
use attnd_base::crew::automation_provenance::automation_provenance;
use attnd_base::garden::parties::wait_of;
use attnd_base::garden::read::GardenRead;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub struct Garden {
    read: GardenRead,
    by_id: HashMap<String, Arc<Seed>>,
}

impl Garden {
    pub fn seed(&self, id: &str) -> Option<attention::Seed> {
        let seed = self.by_id.get(id)?;
        let checks = self.read.plots().effective_check_tally(id);
        Some(attention::Seed {
            id: id.into(),
            slug: seed.step_slug.clone(),
            title: seed.title.clone(),
            status: seed.status.to_string(),
            checks_done: checks.reported + checks.confirmed,
            checks_total: checks.total,
        })
    }

    /// When the wait of a seed ends that its tender closed the session for.
    fn waits_until(&self, id: &str) -> Option<SystemTime> {
        let wait = self.read.parties.waits.get(id)?;
        let wait = wait_of(self.by_id.get(id)?, wait)?;
        Some(wait.wait.deadline.0)
    }
}

fn some_age(from: Option<SystemTime>, now: SystemTime) -> attention::Age {
    age_of(from.unwrap_or_else(golang::zero_time), now)
}

fn background_facts(tasks: &[BackgroundTask], now: SystemTime) -> Vec<Task> {
    let text = |text: &Option<String>| text.clone().unwrap_or_default();
    let fact = |known: &BackgroundTask| {
        let task = &known.task;
        Task {
            id: text(&task.id),
            kind: text(&task.kind),
            description: text(&task.description),
            command: text(&task.command),
            agent_type: text(&task.agent_type),
            name: text(&task.name),
            server: text(&task.server),
            tool: text(&task.tool),
            wakes_agent: task
                .wakes
                .as_ref()
                .map(|wakes| wakes.as_str().to_owned())
                .unwrap_or_default(),
            age: some_age(known.started_at, now),
        }
    };
    tasks.iter().map(fact).collect()
}

fn last_chars(text: &str, count: usize) -> &str {
    let start = text.char_indices().rev().take(count).last();
    start.map_or("", |(start, _)| &text[start..])
}

#[methods]
impl Daemon {
    /// The facts, and why the last message is missing from them.
    pub(in crate::monitor) async fn attention_facts(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &Session,
        known: Option<&View>,
        now: SystemTime,
    ) -> (Facts, Option<Error>) {
        let id = session.id.as_str();
        let none = View::default();
        let view = known.unwrap_or(&none);
        let (state, since, reason) = match known {
            Some(view) => (
                &view.record.core.state,
                view.record.core.state_since,
                &*view.record.core.state_reason,
            ),
            None => (
                &session.state,
                golang::parse_rfc3339(&session.state_since),
                session.state_reason.as_deref().unwrap_or_default(),
            ),
        };
        let owed = turn_owed(view) || known.is_none() && session.turn_opened_at.is_some();
        let (last_message, unread) = match self.last_message(ctx, id).await {
            Ok(message) => (message, None),
            Err(err) => (String::new(), Some(err)),
        };
        let signals = self.signals_of(
            &session.agent,
            Kind::from_wire(&session.kind).unwrap_or(Kind::Terminal),
        );
        let notified = view.notification_run || view.record.core.notification_stop;
        let focused = self.session_focused_at(id).await;
        let (turn, heard) = (&view.record.core.turn, last_heard_from(view));
        let open_tool = (*state == attn_protocol::SessionState::PendingApproval).then(|| Tool {
            reason: reason.into(),
            open_for: some_age(since, now),
        });
        let mut facts = Facts {
            state: state.clone(),
            in_state_for: some_age(since, now),
            run_started_by: Some(match notified {
                true => RunStarter::Notification,
                false => RunStarter::User,
            }),
            since_model_request: heard.map(|heard| age_of(heard, now)),
            turn_owed: owed,
            report_unread: turn.opened_at.is_some() && turn.opened_at > focused,
            user_focused_after_stop: *state != attn_protocol::SessionState::Working
                && focused > since,
            open_tool,
            background: match signals.reports_background_tasks && view.record.background.reported {
                true => Background::Reported(background_facts(&view.record.background.tasks, now)),
                false => Background::Unknown,
            },
            launch: Launch::ByUser,
            result_goes_to: Recipient::User,
            last_message,
            ..Facts::default()
        };
        if let Some(until) = turn
            .snoozed_until
            .filter(|_| self.snoozing(turn.snoozed_until))
        {
            facts.wakes.push(Wake {
                due_in: Some(age_of(self.clock.now(), until)),
                ..Wake::of(WakeKind::Snooze)
            });
        }
        let seeds = self.attention_garden(session.profile_id.as_str()).await;
        if self.starter_open(id).await.is_some() {
            facts.result_goes_to = Recipient::Dispatcher;
        }
        if let Some(dispatch) = self.garden_dispatch(id).await {
            facts.launch = Launch::ByDelegation;
            let stake = self.dispatch_crown(id).await.unwrap_or_default();
            facts.result_goes_to = self.result_recipient(id, &stake, &dispatch).await;
            facts.stake = seeds.seed(&stake);
            let done = facts
                .stake
                .as_ref()
                .is_some_and(|stake| closed(&stake.status));
            if done && self.bot_of_worker(id).await.is_some() {
                facts.done_worker = Some(DoneWorker {
                    mail_waits: self.has_unread_mail(id).await,
                    background_untold: !signals.reports_background_tasks,
                    ..self.result_read(id, &stake, &dispatch, now).await
                });
            }
        }
        let tended = self.attention_tended_seeds(session).await;
        for id in &tended {
            if facts.stake.as_ref().is_none_or(|stake| stake.id != *id) {
                facts.tended.extend(seeds.seed(id));
            }
            if let Some(deadline) = seeds.waits_until(id) {
                facts.wakes.push(Wake {
                    seed: id.clone(),
                    due_in: Some(age_of(now, deadline)),
                    ..Wake::of(WakeKind::Wait)
                });
            }
        }
        let watched = self.seed_wakes(ctx, session, &tended, &seeds, now).await;
        facts.wakes.extend(watched);
        facts.wakes.extend(self.ask_wakes(id, now).await);
        facts.delegates = self.attention_delegates(ctx, id, &seeds, now).await;
        facts.watched_prs = self.watched_pull_requests(id).await;
        facts.automation = self.automation_of(id, now).await;
        (facts, unread)
    }

    async fn automation_of(&self, session: &str, now: SystemTime) -> Option<Automation> {
        let failed = |err: &dyn std::fmt::Display| {
            self.logf(&format!("attention facts: automation of {session}: {err}"));
        };
        let store = &self.store;
        let record = store
            .latest_automation_provenance_record_for_session(&SessionID::new(session))
            .await;
        let record = record.inspect_err(|err| failed(err)).ok()??;
        let (provenance, spec, complete) = automation_provenance(&record);
        complete.inspect_err(|err| failed(err)).ok()?;
        let name = record.definition_name.clone();
        if provenance.superseded.unwrap_or_default() {
            return Some(Automation {
                name,
                replaced: true,
                ..Automation::default()
            });
        }
        let schedule = spec
            .trigger
            .schedule
            .filter(|_| record.singleton_session_id.as_str() == session)?;
        let id = record.definition_id;
        let definition = store
            .across_profiles("attention facts reads the session's automation definition")
            .automation_definition(id)
            .await;
        let definition = definition.inspect_err(|err| {
            self.logf(&format!(
                "attention facts: automation {id} of {session}: {err}"
            ));
        });
        let definition = definition.ok()??;
        let next = self
            .automation_next_run(&definition, &schedule, now)
            .await?;
        Some(Automation {
            name,
            next_run_in: Some(age_of(now, next.at)),
            replaced: false,
        })
    }

    async fn last_message(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
    ) -> Result<String, Error> {
        let asked = MonitorLastAssistantMessage {
            cmd: "monitor_last_assistant".into(),
            session_id: SessionID::new(session),
        };
        let answer: MonitorLastAssistantResult = self.call(ctx, asked).await?;
        Ok(last_chars(&answer.text, LAST_MESSAGE_MAX_CHARS).into())
    }

    async fn session_focused_at(&self, session: &str) -> Option<SystemTime> {
        let times = self
            .store
            .across_profiles("attention facts reads session focus timestamps by session id")
            .session_focus_times()
            .await
            .unwrap_or_else(|err| {
                self.logf(&format!("attention facts: session focus: {err}"));
                HashMap::new()
            });
        golang::parse_rfc3339(times.get(session)?)
    }

    pub(super) async fn result_recipient(
        self: &Arc<Self>,
        session: &str,
        stake: &str,
        dispatch: &Execution,
    ) -> Recipient {
        let role = self.session_delegation_role(session).await;
        let builtin = role.and_then(|role| role.builtin);
        if matches!(
            builtin,
            Some(
                BuiltinDelegationRole::Pathfinder
                    | BuiltinDelegationRole::Orchestrator
                    | BuiltinDelegationRole::Prototyper
            )
        ) && self.bot_of_worker(session).await.is_none()
        {
            return Recipient::User;
        }
        match self.overseer_of(session, stake, dispatch).await {
            Some(_) => Recipient::Dispatcher,
            None => Recipient::Nobody,
        }
    }

    /// The agent that hears of a delegate: its dispatcher while that is awake and watches the seed, else the chat above a bot's worker.
    pub(super) async fn overseer_of(
        self: &Arc<Self>,
        session: &str,
        stake: &str,
        dispatch: &Execution,
    ) -> Option<SessionID> {
        if !stake.is_empty()
            && let Some(dispatcher) = self.dispatcher_awake(dispatch.dispatcher.as_ref()).await
        {
            let party = self.party_of_session(dispatcher.as_str()).await;
            if let Ok(true) = self.store.garden_seed_watching(&party, stake).await {
                return Some(dispatcher);
            }
        }
        self.chat_above_worker(session).await
    }

    /// Who hears of a worker, and whether they read all that the worker and its seed told them. What cannot be read counts
    /// as unread.
    async fn result_read(
        self: &Arc<Self>,
        worker: &str,
        stake: &str,
        dispatch: &Execution,
        now: SystemTime,
    ) -> DoneWorker {
        let Some(reader) = self.overseer_of(worker, stake, dispatch).await else {
            return DoneWorker::default();
        };
        let told_by = Party::session(worker);
        let reading = async {
            let unread = self.unread_mail(reader.as_str()).await?;
            let told = unread.iter().any(|delivery| {
                let item = &delivery.item.item;
                let sender = delivery.peer.as_ref().and_then(|peer| peer.sender.as_ref());
                item.kind == SEED_UPDATE && item.source == stake
                    || sender.and_then(Actor::party).as_ref() == Some(&told_by)
            });
            let read_at = self
                .store
                .news_read_at(&reader, stake, &told_by.actor())
                .await?;
            Ok::<_, HandlerError>((told, read_at))
        };
        let (unread, read_at) = reading.await.unwrap_or_else(|err| {
            self.logf(&format!(
                "attention facts: what {reader} has read of {worker}: {err}"
            ));
            (true, None)
        });
        DoneWorker {
            reader: Some(reader),
            unread,
            read_for: read_at.map(|at| age_of(at, now)),
            ..DoneWorker::default()
        }
    }

    async fn has_unread_mail(self: &Arc<Self>, session: &str) -> bool {
        match self.unread_mail(session).await {
            Ok(unread) => !unread.is_empty(),
            Err(err) => {
                self.logf(&format!("attention facts: unread mail of {session}: {err}"));
                true
            }
        }
    }

    async fn unread_mail(
        self: &Arc<Self>,
        session: &str,
    ) -> Result<Vec<InboxDelivery>, HandlerError> {
        drop(self.lock_garden_roles().await);
        let addresses = self.inbox_addresses_of(session).await?;
        Ok(self.store.unread_inbox_deliveries(addresses).await?)
    }

    pub(super) async fn attention_tended_seeds(self: &Arc<Self>, session: &Session) -> Vec<String> {
        let id = session.id.as_str();
        let caller = Caller {
            session: id.to_string(),
            profile: session.profile_id.to_string(),
            ..Caller::default()
        };
        self.presence_seeds(&caller).await.unwrap_or_else(|err| {
            self.logf(&format!("attention facts: tended seeds of {id}: {err}"));
            Vec::new()
        })
    }

    async fn attention_garden(&self, profile: &str) -> Garden {
        let read = self.read_garden(profile).await.unwrap_or_else(|err| {
            self.logf(&format!("attention facts: garden of {profile}: {err}"));
            GardenRead::default()
        });
        let by_id = read
            .seeds()
            .iter()
            .map(|seed| (seed.id.clone(), Arc::clone(seed)))
            .collect();
        Garden { read, by_id }
    }

    async fn watched_seeds(&self, session: &str) -> Vec<String> {
        let party = self.party_of_session(session).await;
        let watched = self.store.garden_seeds_watched_by(&party).await;
        watched.unwrap_or_else(|err| {
            self.logf(&format!(
                "attention facts: seeds watched by {session}: {err}"
            ));
            Vec::new()
        })
    }

    async fn seed_wakes(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &Session,
        tended: &[String],
        seeds: &Garden,
        now: SystemTime,
    ) -> Vec<Wake> {
        let mut wakes = Vec::new();
        for id in self.watched_seeds(session.id.as_str()).await {
            let Some(seed) = seeds.by_id.get(&id) else {
                continue;
            };
            if tended.contains(&id) || closed(&seed.status) {
                continue;
            }
            let mut wake = Wake {
                seed: id,
                seed_status: seed.status.to_string(),
                ..Wake::of(WakeKind::WatchedSeed)
            };
            if let Some(tender) = &seed.tender {
                let (tender, live) = self.party_live_session(ctx, tender).await;
                wake.tender_live = Some(live);
                if live {
                    wake.tender_state = self.session_state_of(tender.as_str()).await.0;
                    let mut visited = HashSet::from([session.id.clone()]);
                    let active =
                        self.makes_progress(ctx, tender.as_str(), seeds, now, &mut visited);
                    wake.tender_active = Some(active.await);
                }
            }
            wakes.push(wake);
        }
        wakes
    }

    async fn party_live_session(
        self: &Arc<Self>,
        _ctx: &CancelCtx,
        party: &Party,
    ) -> (SessionID, bool) {
        if let Some(session) = party.as_session() {
            return (SessionID::new(session), self.session_live(session).await);
        }
        let live = self.live_session_of(party).await;
        (live.clone().unwrap_or_default(), live.is_some())
    }

    async fn session_state_of(self: &Arc<Self>, session: &str) -> (SessionState, TurnStamps) {
        if let Some(view) = self.session_runtime_view(session).await {
            return (view.record.core.state, view.record.core.turn);
        }
        let record = self
            .store
            .across_profiles("attention facts reads the session state by id")
            .session(session)
            .await;
        let state = record.map(|record| record.state).unwrap_or_default();
        (state, TurnStamps::default())
    }

    async fn tended_in_garden(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        seeds: &Garden,
    ) -> Vec<String> {
        let crown = self.dispatch_crown(session).await;
        let crown = crown.filter(|stake| seeds.by_id.contains_key(stake));
        let mut tended: Vec<String> = crown.into_iter().collect();
        let party = self.party_of_session(session).await;
        for (id, seed) in &seeds.by_id {
            let Some(tender) = seed
                .tender
                .as_ref()
                .filter(|_| seed.status == STATUS_GROWING)
            else {
                continue;
            };
            if tended.contains(id) {
                continue;
            }
            if *tender == party
                || self.party_live_session(ctx, tender).await == (SessionID::new(session), true)
            {
                tended.push(id.clone());
            }
        }
        tended
    }

    /// Whether the session, or one that it waits for, still does something by itself.
    fn makes_progress<'a>(
        self: &'a Arc<Self>,
        ctx: &'a CancelCtx,
        session: &'a str,
        seeds: &'a Garden,
        now: SystemTime,
        visited: &'a mut HashSet<SessionID>,
    ) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            if session.is_empty() || !visited.insert(SessionID::new(session)) {
                return false;
            }
            if self
                .store
                .across_profiles("attention facts checks whether a referenced session is open")
                .session(session)
                .await
                .is_none()
            {
                return false;
            }
            let (state, turn) = self.session_state_of(session).await;
            if attention::session_active(&state) || self.snoozing(turn.snoozed_until) {
                return true;
            }
            let tended = self.tended_in_garden(ctx, session, seeds).await;
            if tended.iter().any(|id| seeds.waits_until(id).is_some()) {
                return true;
            }
            let prs = self.watched_pull_requests(session).await;
            if prs.iter().any(|pr| pr.state == "open") {
                return true;
            }
            let automation = self.automation_of(session, now).await;
            if automation.is_some_and(|automation| automation.next_run_in.is_some()) {
                return true;
            }
            for (delegate, actor) in &self.dispatches().await.records.dispatchers {
                if self
                    .session_of_actor(actor)
                    .await
                    .as_ref()
                    .map(SessionID::as_str)
                    != Some(session)
                    || !self.session_live(delegate.as_str()).await
                {
                    continue;
                }
                if self.reports_to_dispatcher(delegate.as_str()).await != Some(true) {
                    continue;
                }
                if self
                    .makes_progress(ctx, delegate.as_str(), seeds, now, visited)
                    .await
                {
                    return true;
                }
            }
            for id in self.watched_seeds(session).await {
                let Some(seed) = seeds.by_id.get(&id) else {
                    continue;
                };
                if tended.contains(&id) || closed(&seed.status) {
                    continue;
                }
                let Some(tender) = &seed.tender else {
                    continue;
                };
                let (tender, live) = self.party_live_session(ctx, tender).await;
                if live
                    && self
                        .makes_progress(ctx, tender.as_str(), seeds, now, visited)
                        .await
                {
                    return true;
                }
            }
            false
        })
    }

    /// None for a delegate without a stake.
    async fn reports_to_dispatcher(self: &Arc<Self>, delegate: &str) -> Option<bool> {
        let stake = self.dispatch_crown(delegate).await?;
        let dispatch = self.garden_dispatch(delegate).await.unwrap_or_default();
        let recipient = self.result_recipient(delegate, &stake, &dispatch).await;
        Some(recipient == Recipient::Dispatcher)
    }

    async fn ask_wakes(&self, session: &str, now: SystemTime) -> Vec<Wake> {
        let asks = self.open_unanswered_asks_held_by(session).await;
        let asks = asks.unwrap_or_else(|err| {
            self.logf(&format!("attention facts: asks of {session}: {err}"));
            Vec::new()
        });
        let wake = |ask: attn_store::Ask| Wake {
            waited: golang::parse_rfc3339(&ask.created_at).map(|asked| age_of(asked, now)),
            subject: ask.subject,
            through_bot: !ask.bot.is_empty(),
            ..Wake::of(WakeKind::Ask)
        };
        asks.into_iter().map(wake).collect()
    }

    async fn attention_delegates(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        seeds: &Garden,
        now: SystemTime,
    ) -> Vec<Delegate> {
        let mut delegates = Vec::new();
        for (delegate, actor) in &self.dispatches().await.records.dispatchers {
            if self
                .session_of_actor(actor)
                .await
                .as_ref()
                .map(SessionID::as_str)
                != Some(session)
            {
                continue;
            }
            let Some(record) = self
                .store
                .across_profiles("attention facts reads a delegate session by id")
                .session(delegate.as_str())
                .await
            else {
                continue;
            };
            let (state, owes_user_turn) = match self.session_runtime_view(delegate.as_str()).await {
                Some(view) => (view.record.core.state.clone(), turn_owed(&view)),
                None => (record.state, record.turn_opened_at.is_some()),
            };
            let live = self.session_live(delegate.as_str()).await;
            let mut visited = HashSet::from([SessionID::new(session)]);
            let active = live
                && self
                    .makes_progress(ctx, delegate.as_str(), seeds, now, &mut visited)
                    .await;
            let stake = self
                .dispatch_crown(delegate.as_str())
                .await
                .unwrap_or_default();
            let reports_here = self
                .reports_to_dispatcher(delegate.as_str())
                .await
                .unwrap_or_default();
            delegates.push(Delegate {
                session: delegate.clone(),
                stake,
                live,
                state,
                active,
                owes_user_turn,
                reports_here,
            });
        }
        delegates.sort_by(|a, b| a.session.cmp(&b.session));
        delegates
    }

    async fn watched_pull_requests(&self, session: &str) -> Vec<Pr> {
        let addresses = self.inbox_role_addresses(session).await;
        let known = self
            .session_pull_requests_to(&SessionID::new(session), &addresses)
            .await;
        let watched = known
            .into_iter()
            .filter(|pr| pr.watching.unwrap_or_default());
        watched
            .map(|pr| Pr {
                url: pr.url,
                state: pr.state,
                ci: pr.ci_status.unwrap_or_default(),
                checked_at: pr.status_fetched_at.unwrap_or_default(),
            })
            .collect()
    }

    /// The dispatcher's session, while it runs or waits with its session closed.
    pub(super) async fn dispatcher_awake(&self, dispatcher: Option<&Actor>) -> Option<SessionID> {
        let dispatcher = dispatcher?;
        if let Some(live) = self.session_of_actor(dispatcher).await {
            return Some(live);
        }
        let party = dispatcher.party()?;
        let session = party.as_session()?;
        let stake = self.tended_stake_of(session).await?;
        let waits = self.open_wait_of(&stake).await.ok()?.is_some();
        waits.then(|| SessionID::new(session))
    }
}
