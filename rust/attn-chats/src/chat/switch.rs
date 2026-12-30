use std::sync::Arc;
use std::time::Duration;

use attn_adapters::chatdef;
use attn_foundation::crashpoint;
use attn_foundation::launchmodel::LaunchModel;
use attn_harness::Error;
use attn_harness::chatlog::{
    AdmitRequest, Batch, Desired, Head, Model, Next, Notice, NoticeEvent, PickChange,
    RequestCommand, RequestOutcome, TaskStep, is_storage_failure, unswitched,
};
use attn_harness::harness::{CHAT_SWITCH_TIMER, Choice, PickTurn};
use attn_ptyhost::harnesshost;
use attn_rt::{CancelCtx, pausepoint};

use super::model::{pick_id, pick_notice, running_model};
use super::permission::mode_after_switch;
use super::{Agent, Chat, Harness, State, exists, journal_of, remove_folder};
use crate::points;

/// Receipt (2026-12-28): 60 switches took 2.6 to 9.1 ms on oma, 5 of them with the home on another daemon. One that also starts an agent
/// for words that wait adds that start, for which 25 s was the slowest seen, in a landing gate under load.
const SWITCH_TRIPWIRE: Duration = Duration::from_mins(2);

pub(super) fn switching(session: &str, to: &Choice) -> Error {
    let name = display_name(&to.harness);
    format!("chat {session} is switching to {name}: pick again once it has").into()
}

fn display_name(id: &str) -> &str {
    chatdef::of(id).map_or(id, |def| &def.harness.display_name)
}

impl Harness {
    pub async fn leave(
        &self,
        _ctx: &CancelCtx,
        session: &str,
        request: &str,
        mut to: Choice,
        turn: PickTurn,
    ) -> Result<(), Error> {
        let chat = self.held_chat(session).await?;
        let (id, name) = (self.id(), &self.def().harness.display_name);
        if to.harness == *id {
            return Err(format!("chat {session} runs on {name} already").into());
        }
        let mut head = chat.log.head().await?;
        if head.leaving_for.is_none() && head.picked_before.is_some() {
            let _state = chat.state.lock().await;
            chat.hold(&head).await?;
            head = chat.log.head().await?;
        }
        let waits = head.leaving_for.as_ref();
        if let Some(waits) = waits.filter(|waits| waits.harness == to.harness)
            && to.model.is_empty()
        {
            to.model = waits.model.clone();
        }
        if !head.harness.is_empty() && head.harness != *id {
            let holder = display_name(&head.harness);
            return Err(format!("{holder} holds chat {session}, not {name}").into());
        }
        let leaving = waits != Some(&to);
        let outcome = if leaving {
            if let Some(waits) = waits
                && head.harness.is_empty()
            {
                return chat
                    .refuse_request(request, RequestCommand::Model, switching(session, waits))
                    .await;
            }
            Some(chat.record_leaving(&head, request, to).await?)
        } else if !request.is_empty() {
            let batch = Batch {
                request: Some(AdmitRequest::pending(request, RequestCommand::Model)),
                ..Batch::default()
            };
            let (_, outcome) = chat.log.commit_request(batch).await?;
            Some(outcome)
        } else {
            None
        };
        if let Some(outcome) = &outcome
            && outcome.is_existing()
        {
            return outcome.request().into_result();
        }
        if leaving {
            chat.sync_pick_failure().await;
            crashpoint::at(points::CHAT_SWITCH_LEAVING).await;
        }
        chat.disarm_compact_timer().await;
        let life = chat.host().life().ctx();
        let Err(err) = chat
            .start_batch(life, None, Batch::default(), Some(turn), false)
            .await
        else {
            return Ok(());
        };
        chat.logf(&format!("start switch after commit: {err}"));
        let reply_for_stored = |stored: &attn_harness::chatlog::StoredRequest, fallback: Error| {
            if request.is_empty() {
                Err(fallback)
            } else {
                stored.into_result()
            }
        };
        let Some(outcome) = outcome else {
            return Err(err);
        };
        if is_storage_failure(&err) || life.err().is_some() {
            return reply_for_stored(outcome.request(), err);
        }
        let failed = {
            let state = chat.state.lock().await;
            if state.closing || state.follows.is_some() {
                None
            } else {
                match chat.log.head().await {
                    Ok(head) => match chat.leaves_for(&head) {
                        Some(waits) => {
                            let wanted = display_name(&waits.harness);
                            let why = format!(
                                "{name} still has this chat. The switch to {wanted} failed: {err}"
                            );
                            let batch = unswitched(&head, id, why, chat.now());
                            match chat.log.commit(batch).await {
                                Ok(head) => Some(head),
                                Err(err) => {
                                    chat.logf(&format!("unswitch after start error: {err}"));
                                    None
                                }
                            }
                        }
                        None => None,
                    },
                    Err(err) => {
                        chat.logf(&format!("read chat head after start error: {err}"));
                        None
                    }
                }
            }
        };
        if let Some(head) = failed {
            chat.sync_pick_failure().await;
            if head.open_journal().is_none() {
                chat.report(&head, false, true, false).await;
            }
            if !request.is_empty()
                && let Ok(Some(stored)) = chat.log.request(request).await
            {
                return stored.into_result();
            }
        }
        reply_for_stored(outcome.request(), err)
    }
}

impl Harness {
    /// Takes a chat on after a switch failed, and reports that.
    pub async fn goes_on_with(&self, session: &str) -> Result<(), Error> {
        let chat = self.chat(session).await?;
        let has_it = self.host().sessions().get(session).await;
        let stays = has_it.is_none_or(|session| session.agent == *self.id());
        let mut serve = false;
        let head = {
            let state = chat.state.lock().await;
            let head = chat.log.head().await?;
            if stays && !state.closing && head.leaving_for.is_none() {
                chat.hold(&head).await?;
                serve = !chat.log.due().await?.is_empty() || chat.log.going_back().await?.is_some();
            }
            chat.log.head().await?
        };
        chat.sync_pick_failure().await;
        if head.open_journal().is_none() {
            chat.report(&head, false, true, false).await;
        }
        if serve {
            chat.serve(self.host().life().ctx()).await?;
        }
        Ok(())
    }
}

impl Chat {
    pub(super) async fn switched(&self, who: &str, from: Option<&Model>, to: &Model) -> String {
        let to = self.route_name(to).await;
        match from {
            Some(from) => format!(
                "{who} switched from {} to {to}",
                self.route_name(from).await
            ),
            None => format!("{who} switched to {to}"),
        }
    }

    async fn route_name(&self, route: &Model) -> String {
        let host = self.host();
        let model = host.chat_model_name(&self.id, &route.harness, &route.id);
        let model = model.await;
        let parts = [display_name(&route.harness), &model, &route.effort];
        let parts: Vec<&str> = parts.into_iter().filter(|part| !part.is_empty()).collect();
        parts.join(" · ")
    }

    /// Says that the agent runs a model nobody picked.
    pub(crate) async fn runs_instead(&self, now: &str, before: &str) -> String {
        let (id, host) = (self.h.id(), self.host());
        let now = host.chat_model_name(&self.id, id, now).await;
        let before = host.chat_model_name(&self.id, id, before).await;
        format!("{} runs {now} instead of {before}", display_name(id))
    }

    async fn record_leaving(
        &self,
        head: &Head,
        request: &str,
        to: Choice,
    ) -> Result<RequestOutcome, Error> {
        let picked = Model {
            harness: to.harness.clone(),
            id: to.model.clone(),
            effort: to.effort.clone(),
        };
        let who = self.h.person().await;
        let mode = &head.desired.permission_mode;
        let text = self
            .switched(&who.name, running_model(head).as_ref(), &picked)
            .await;
        let notice = Notice {
            event: NoticeEvent::MODEL,
            text: text + &mode_after_switch(mode, &to.harness),
            author: Some(who),
            model: Some(picked),
            at: self.now(),
            ..Notice::default()
        };
        let next = Desired {
            harness: to.harness.clone(),
            model: LaunchModel::recorded(&to.model),
            effort: to.effort.clone(),
            instructions_version: self.instructions_version().await,
            permission_mode: mode.clone(),
            bot: self.is_bots_own().await,
            ..Desired::default()
        };
        let (entry, notice_id) = pick_notice(&head.model_pick, pick_id("model"), notice);
        let batch = Batch {
            entries: vec![entry],
            leaving: Some(to),
            desired: Some(next),
            pick: Some(PickChange::OpenModel(Some(notice_id))),
            request: (!request.is_empty())
                .then(|| AdmitRequest::pending(request, RequestCommand::Model)),
            ..Batch::default()
        };
        let (_, outcome) = self.log.commit_request(batch).await?;
        Ok(outcome)
    }

    /// The harness that the chat goes to, when it is not this one.
    pub(super) fn leaves_for<'a>(&self, head: &'a Head) -> Option<&'a Choice> {
        let to = head.leaving_for.as_ref();
        to.filter(|to| to.harness != *self.h.id())
    }

    /// The turn that a chat needs before it is given up to another harness. A pick that comes earlier still finds the chat here,
    /// and a later one finds where it went.
    pub(super) async fn turn_to_leave(&self, ctx: &CancelCtx) -> Result<Option<PickTurn>, Error> {
        let head = self.log.head().await?;
        if self.leaves_for(&head).is_none() {
            return Ok(None);
        }
        let turn = ctx.wait(self.host().events().pick_turn(&self.id)).await?;
        Ok(Some(turn))
    }

    pub(super) async fn claim(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        turn: Option<PickTurn>,
    ) -> Result<(), Error> {
        let goes_back = self.log.going_back().await?.is_some();
        if goes_back || !self.log.due().await?.is_empty() {
            self.serve_in_turn(ctx, turn).await?;
            let head = self.log.head().await?;
            if head.harness != *self.h.id() && self.leaves_for(&head).is_none() {
                return Err(self.not_held(&head));
            }
            return Ok(());
        }
        let mut state = self.state.lock().await;
        if state.follows.is_some() {
            return Ok(());
        }
        let head = self.log.head().await?;
        if self.leaves_for(&head).is_some() {
            self.go_back(ctx).await?;
            return self.park(&mut state, turn).await;
        }
        if self.hold(&head).await? {
            return Ok(());
        }
        let head = self.log.head().await?;
        Err(self.not_held(&head))
    }

    pub(super) fn not_held(&self, head: &Head) -> Error {
        let (chat, id) = (&self.id, self.h.id());
        let name = &self.h.def().harness.display_name;
        if !head.harness.is_empty() && head.harness != *id {
            let holder = display_name(&head.harness);
            return format!("{holder} holds chat {chat}, not {name}").into();
        }
        match self.leaves_for(head) {
            Some(to) => switching(chat, to),
            None => format!("{name} does not hold chat {chat}").into(),
        }
    }

    /// Takes the chat for this harness when no other holds it, and says whether this one does. The caller has the state.
    pub(super) async fn hold(&self, head: &Head) -> Result<bool, Error> {
        let id = self.h.id();
        if head.harness == *id {
            return Ok(true);
        }
        let owner = self.host().sessions().get(&self.id).await;
        if owner.is_some_and(|session| !session.agent.is_empty() && session.agent != *id) {
            return Ok(false);
        }
        let Some(left) = self.log.hold(id).await? else {
            return Ok(false);
        };
        if head.leaving_for.is_some() {
            crashpoint::at(points::CHAT_SWITCH_HELD).await;
            pausepoint::at(points::CHAT_SWITCH_HELD).await;
        }
        self.end_journal(&left.host).await;
        Ok(true)
    }

    /// Gives the chat up to the harness that it goes to.
    pub(super) async fn park(
        self: &Arc<Self>,
        state: &mut State,
        turn: Option<PickTurn>,
    ) -> Result<(), Error> {
        state.stop_compact_timer();
        let (left, to) = self.log.park(self.h.id()).await?;
        let Some(to) = to else {
            return Ok(());
        };
        crashpoint::at(points::CHAT_SWITCH_PARKED).await;
        self.remove_journal(&left.host).await;
        self.h.forget(self).await;
        self.switch_soon(to, turn);
        Ok(())
    }

    /// Keeps the turn until the switch is over, so that a pick that comes meanwhile finds where the chat went.
    fn switch_soon(self: &Arc<Self>, to: Choice, turn: Option<PickTurn>) {
        let chat = self.clone();
        self.host().life().go("chatSwitch", async move {
            let ctx = chat.host().life().ctx();
            let _turn = match turn {
                Some(turn) => turn,
                None => {
                    let events = chat.host().events();
                    let Ok(turn) = ctx.wait(events.pick_turn(&chat.id)).await else {
                        return;
                    };
                    turn
                }
            };
            let switch = chat.log.switch(chat.h.id(), &to.harness, chat.clone());
            let Ok(Err(err)) = ctx.wait(switch).await else {
                return;
            };
            chat.logf(&format!("switch to {}: {err}", to.harness));
            let has_it = chat.host().sessions().get(&chat.id).await;
            if has_it.is_some_and(|session| session.agent != *chat.h.id()) {
                chat.host().events().switch_failed(&chat.id).await;
            } else if let Err(err) = chat.h.goes_on_with(&chat.id).await {
                chat.logf(&format!("go on after a switch that failed: {err}"));
            }
        });
    }

    /// Waits until the harness that the chat was set aside for has it. It ends the switch as failed when that takes too long or
    /// goes wrong.
    pub(super) async fn step_switch(
        &self,
        ctx: &CancelCtx,
        to: &str,
        step: TaskStep,
    ) -> Result<(), Error> {
        let head = self.log.head().await?;
        let waits = head.leaving_for.filter(|waits| waits.harness == to);
        let Some(to) = waits.filter(|_| head.harness.is_empty()) else {
            return Ok(());
        };
        let clock = self.host().clock();
        let (within, _deadline) = clock.with_timeout(ctx, CHAT_SWITCH_TIMER, SWITCH_TRIPWIRE);
        let mut left = self.host().events().left(ctx, &self.id, to.clone());
        let switched = match within.wait(&mut left).await {
            Ok(switched) => switched,
            Err(_) if !self.log.head().await?.harness.is_empty() => left.await,
            Err(end) => Err(end.into()),
        };
        let Err(err) = switched else {
            return Ok(());
        };
        if ctx.err().is_some() || is_storage_failure(&err) {
            return Err(err);
        }
        let head = self.log.head().await?;
        if !head.harness.is_empty() || head.leaving_for.as_ref() != Some(&to) {
            self.logf(&format!("switch to {}: {err}", to.harness));
            return Ok(());
        }
        let has_it = self.host().sessions().get(&self.id).await;
        let has_it = has_it.map_or_else(|| self.h.id().to_string(), |session| session.agent);
        let (name, wanted) = (display_name(&has_it), display_name(&to.harness));
        let why = match has_it == to.harness {
            true => format!("{name} has this chat now, but could not take it over: {err}"),
            false => format!("{name} still has this chat. The switch to {wanted} failed: {err}"),
        };
        let batch = unswitched(&head, &has_it, why.clone(), self.now());
        step.commit(batch, Next::Failed(why)).await?;
        Ok(())
    }

    async fn end_journal(&self, mark: &str) {
        let Some((incarnation, agent)) = journal_of(mark) else {
            return;
        };
        let Ok(hosts) = (self.h.deps().hosts)().await else {
            return;
        };
        let Ok(host) = hosts.find(incarnation).await else {
            return;
        };
        let dir = host.agent_dir(agent);
        if exists(&dir).await.is_ok_and(|there| !there) {
            return;
        }
        let life = self.host().life();
        let ended = match host.discard(life.ctx(), agent).await {
            Err(err) if err.is_agent_stopping() => {
                let (left, ctx) = (Agent::on(host, agent), life.ctx().clone());
                life.go("chatLeft", async move {
                    if left.ended(&ctx).await.is_ok() {
                        let _ = remove_folder(&left.dir()).await;
                    }
                });
                return;
            }
            Err(harnesshost::Error::Gone) => remove_folder(&dir).await,
            Err(err) if err.is_agent_not_found() => remove_folder(&dir).await,
            answer => answer.map_err(Error::from),
        };
        if let Err(err) = ended {
            self.logf(&format!(
                "discard agent {agent} another harness left: {err}"
            ));
        }
    }
}
