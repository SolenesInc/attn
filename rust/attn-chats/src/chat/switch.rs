use std::sync::Arc;

use attn_adapters::chatdef;
use attn_foundation::crashpoint;
use attn_foundation::launchmodel::LaunchModel;
use attn_harness::Error;
use attn_harness::chatlog::{Add, Batch, Change, Data, Desired, Head, Model, Notice, NoticeEvent};
use attn_harness::harness::Choice;
use attn_ptyhost::harnesshost;
use attn_rt::{CancelCtx, pausepoint};

use super::model::{from_model, pick_id};
use super::permission::mode_after_switch;
use super::{Agent, Chat, Harness, State, exists, journal_of, remove_folder};
use crate::points;

pub(super) fn switching(session: &str, to: &Choice) -> Error {
    let name = display_name(&to.harness);
    format!("chat {session} is switching to {name}: pick again once it has").into()
}

pub(super) fn switched(who: &str, from: Option<&Model>, to: &Model) -> String {
    let from = from.map(|from| format!("from {} ", model_name(from)));
    format!(
        "{who} switched {}to {}",
        from.unwrap_or_default(),
        model_name(to)
    )
}

fn model_name(model: &Model) -> String {
    let harness = display_name(&model.harness);
    let named = [&model.id[..], &model.effort].into_iter();
    let parts = named.filter(|part| !part.is_empty());
    let parts: Vec<&str> = std::iter::once(harness).chain(parts).collect();
    parts.join(" · ")
}

fn display_name(id: &str) -> &str {
    chatdef::of(id).map_or(id, |def| &def.harness.display_name)
}

impl Harness {
    pub async fn leave(&self, ctx: &CancelCtx, session: &str, mut to: Choice) -> Result<(), Error> {
        let chat = self.held_chat(session).await?;
        let (id, name) = (self.id(), &self.def().harness.display_name);
        if to.harness == *id {
            return Err(format!("chat {session} runs on {name} already").into());
        }
        let head = chat.log.head().await?;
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
        if waits != Some(&to) {
            if let Some(waits) = waits
                && head.harness.is_empty()
            {
                return Err(switching(session, waits));
            }
            chat.record_leaving(&head, to).await?;
            crashpoint::at(points::CHAT_SWITCH_LEAVING).await;
        }
        chat.disarm_compact_timer().await;
        chat.start(ctx).await
    }
}

impl Chat {
    async fn record_leaving(&self, head: &Head, to: Choice) -> Result<(), Error> {
        let picked = Model {
            harness: to.harness.clone(),
            id: to.model.clone(),
            effort: to.effort.clone(),
        };
        let who = self.h.person().await;
        let mode = &head.desired.permission_mode;
        let text = switched(&who.name, from_model(head).as_ref(), &picked);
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
        let batch = Batch {
            entries: vec![Change::Add(Add {
                id: pick_id("model"),
                data: Data::Notice(notice),
            })],
            leaving: Some(to),
            desired: Some(next),
            ..Batch::default()
        };
        self.log.commit(batch).await?;
        Ok(())
    }

    /// The harness that the chat goes to, when it is not this one.
    pub(super) fn leaves_for<'a>(&self, head: &'a Head) -> Option<&'a Choice> {
        let to = head.leaving_for.as_ref();
        to.filter(|to| to.harness != *self.h.id())
    }

    pub(super) async fn claim(self: &Arc<Self>, ctx: &CancelCtx) -> Result<(), Error> {
        let goes_back = self.log.going_back().await?.is_some();
        if goes_back || !self.log.due().await?.is_empty() {
            self.serve(ctx).await?;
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
            return self.park(&mut state).await;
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
    pub(super) async fn park(self: &Arc<Self>, state: &mut State) -> Result<(), Error> {
        state.stop_compact_timer();
        let (left, to) = self.log.park(self.h.id()).await?;
        let Some(to) = to else {
            return Ok(());
        };
        crashpoint::at(points::CHAT_SWITCH_PARKED).await;
        self.remove_journal(&left.host).await;
        self.h.forget(self).await;
        self.host().events().left(&self.id, to).await;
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
