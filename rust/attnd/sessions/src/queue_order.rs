//! What waits for the user in a profile's queue, and in which order.

use std::collections::HashMap;
use std::time::UNIX_EPOCH;

use attn_foundation::setting::{
    BOTS_ENABLED, QUEUE_CREW_ENABLED, QUEUE_FOLD, QUEUE_MODE_ENABLED, QUEUE_V2_ENABLED, parse_bool,
};
use attn_protocol::{QueueOrder, QueuePlace, Session, SessionID};
use attn_rt::golang::parse_rfc3339;
use attn_session_monitor::queue_order::{Place, Placed, Waiting, branch_of};
use serde_json::{Map, Value, json};

use crate::prelude::*;
use attnd_base::daemon::facts::{
    BOT_CHANGED, OUTPOST_CHANGED, PROFILE_ARRANGEMENT_CHANGED, SESSION_CLOSED, SESSION_RECONCILED,
    SESSION_REGISTERED, SESSION_REREGISTERED, SESSION_ROUTING_CHANGED, SESSION_STATE_CHANGED,
    SESSION_TERMINATED, SESSION_UNREGISTERED, WORKTREE_SESSIONS_REMOVED,
};
use attnd_base::sessions::projections::QUEUE_ORDER_UPDATED;
use attnd_macros::methods;
use attnd_state::asks::HeldAsks;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.snapshot_of_news(QUEUE_ORDER_UPDATED, |d, profile| async move {
        let mut fields = d.queue_order_fields(&profile).await;
        fields.insert("profile_id".into(), json!(profile));
        Ok(fields)
    });
    f.first_screen(|d, profile| async move { Ok(d.queue_order_fields(&profile).await) });
    f.projections.on(
        [
            SESSION_STATE_CHANGED,
            SESSION_REGISTERED,
            SESSION_REREGISTERED,
            SESSION_RECONCILED,
            SESSION_ROUTING_CHANGED,
            SESSION_TERMINATED,
            SESSION_UNREGISTERED,
            SESSION_CLOSED,
            WORKTREE_SESSIONS_REMOVED,
            PROFILE_ARRANGEMENT_CHANGED,
            OUTPOST_CHANGED,
            BOT_CHANGED,
        ],
        |d, _| async move {
            if d.queue_holds_asks() {
                d.project_snapshot(QUEUE_ORDER_UPDATED).await;
            }
        },
    );
    f.setting_changed(
        [
            &QUEUE_V2_ENABLED,
            &QUEUE_MODE_ENABLED,
            &QUEUE_CREW_ENABLED,
            &BOTS_ENABLED,
        ],
        |d, _| async move { d.project_snapshot(QUEUE_ORDER_UPDATED).await },
    );
}

#[methods]
impl Daemon {
    /// Whether the queue holds open asks beside turns, and comes in the order of `queue_order`.
    pub fn queue_holds_asks(&self) -> bool {
        self.on(&QUEUE_V2_ENABLED) && self.on(&QUEUE_MODE_ENABLED)
    }

    /// Whether the profile's queue leaves out the agents above those that wait.
    pub async fn queue_folds(&self, profile: &str) -> bool {
        let store = self.store.for_profile(profile);
        parse_bool(&store.setting(&QUEUE_FOLD.key).await)
    }

    /// Whether an owed turn alone puts the session in the queue.
    pub fn joins_queue(&self, session: &Session) -> bool {
        let member = session.crew_member.as_deref().unwrap_or_default();
        self.on(&QUEUE_MODE_ENABLED)
            && session.command_terminal != Some(true)
            && session.automations_queue != Some(true)
            && !(session.bot.is_some() && self.bots_on())
            && (member.is_empty() || self.on(&QUEUE_CREW_ENABLED))
    }

    async fn queue_order_fields(&self, profile: &str) -> Map<String, Value> {
        let order = self.queue_order(profile).await;
        let field = order.map(|order| ("queue_order".into(), json!(order)));
        field.into_iter().collect()
    }

    /// None while the queue holds turns alone.
    pub async fn queue_order(&self, profile: &str) -> Option<QueueOrder> {
        let mut queues = self.sessions.queues.lock().await;
        if !self.queue_holds_asks() || profile.is_empty() {
            queues.remove(profile);
            return None;
        }
        let waiting = self.waiting_in_queue(profile).await;
        let on_screen = self.current_agent_in_profile("", profile).await;
        let on_screen = on_screen.map(|at| at.session).unwrap_or_else(|err| {
            self.logf(&format!(
                "queue: what the user looks at in {profile}: {err}"
            ));
            String::new()
        });
        let on_screen = (!on_screen.is_empty()).then(|| SessionID::new(on_screen));
        let queue = queues.entry(profile.into()).or_default();
        let placed = queue.walk.order(waiting, on_screen);
        if queue.revision == 0 || queue.placed != placed {
            let now = self.clock.wall().duration_since(UNIX_EPOCH);
            let now = now.map_or(0, |now| now.as_millis() as i64);
            queue.revision = now.max(queue.revision + 1);
            queue.placed = placed;
        }
        Some(QueueOrder {
            revision: queue.revision,
            places: queue.placed.iter().map(wire_place).collect(),
        })
    }

    async fn waiting_in_queue(&self, profile: &str) -> Vec<Waiting> {
        let held = self.held_asks().await;
        let mut sessions = self.sessions_shown_in(profile, false).await;
        sessions.retain_mut(|session| {
            self.decorate_session_with_monitor_state(session);
            session.turn_opened_at.is_some() || held.contains_key(&session.id)
        });
        let sessions = self.sessions_for_broadcast(sessions).await;
        let chats = self.chats_of_bots().await;
        let dispatches = self.dispatches().await;
        let chiefs = self.profile_chiefs().await;
        let members = self.crew_members_by_session().await;
        let pinned = |id: &SessionID| chiefs.get(profile) == Some(id) || members.contains_key(id);
        let mut waiting: Vec<Waiting> = Vec::new();
        for session in sessions {
            let Some(mut one) = self.waiting_session(&session, &held, &chats).await else {
                continue;
            };
            let Place::Agent(agent) = &one.place else {
                continue;
            };
            let chain = dispatches.chain(agent.as_str());
            one.branch = branch_of(agent, &chain, pinned).into_inner();
            match waiting.iter_mut().find(|other| other.place == one.place) {
                Some(other) => {
                    other.since = other.since.min(one.since);
                    other.with.extend(one.with);
                }
                None => waiting.push(one),
            }
        }
        let unheld = self.unheld_asks().await;
        let unheld = unheld.iter().filter(|ask| ask.profile == profile);
        waiting.extend(unheld.filter_map(|ask| {
            Some(Waiting {
                place: Place::Ask(ask.ask.id.clone()),
                branch: ask.ask.id.clone(),
                with: vec![ask.ask.id.clone()],
                since: ask.ask.since?,
                priority: false,
                offline: false,
            })
        }));
        waiting
    }

    /// The place of a session that waits, which is its bot's chat when it works for a bot. None when the queue leaves it out.
    async fn waiting_session(
        &self,
        session: &Session,
        held: &HeldAsks,
        chats: &HashMap<String, SessionID>,
    ) -> Option<Waiting> {
        let needs = session.needs_you.as_ref()?;
        let asks = needs.asks.as_deref().unwrap_or_default();
        let bot = [&session.worker_of, &session.bot];
        let bot = bot.into_iter().flatten().next();
        let chat = bot
            .and_then(|bot| chats.get(bot))
            .or_else(|| chats.get(session.id.as_str()));
        let joins = self.joins_queue(session) || session.automations_queue == Some(true);
        if asks.is_empty() && (chat.is_some() || !joins) {
            return None;
        }
        let host = session.host.as_deref().filter(|host| !host.is_empty());
        let offline = match host {
            Some(host) => !self.outpost_is_connected(host).await,
            None => false,
        };
        let turn = session.turn_opened_at.clone().filter(|_| chat.is_none());
        let asked = held.get(&session.id).and_then(|asks| asks.first()?.since);
        Some(Waiting {
            place: Place::Agent(chat.unwrap_or(&session.id).clone()),
            branch: String::new(),
            with: asks.iter().cloned().chain(turn).collect(),
            since: match chat {
                Some(_) => asked?,
                None => parse_rfc3339(&needs.since)?,
            },
            priority: session.priority == Some(true),
            offline,
        })
    }

    /// The chat of each bot by the bot, and by each session that runs a routine of it. Empty while bots are off.
    async fn chats_of_bots(&self) -> HashMap<String, SessionID> {
        if !self.bots_on() {
            return HashMap::new();
        }
        let bots = self.bots_by_session().await.into_iter();
        let mut chats: HashMap<String, SessionID> = bots
            .map(|(chat, bot)| (bot.id, SessionID::new(chat)))
            .collect();
        let routines = self.store.routine_chats().await.unwrap_or_else(|err| {
            self.logf(&format!("queue: read the routine chats: {err}"));
            Vec::new()
        });
        for routine in routines {
            if let Some(chat) = chats.get(&routine.bot).cloned() {
                chats.insert(routine.session.into_inner(), chat);
            }
        }
        chats
    }
}

fn wire_place(placed: &Placed) -> QueuePlace {
    let (session_id, ask_id) = match &placed.place {
        Place::Agent(id) => (Some(id.clone()), None),
        Place::Ask(id) => (None, Some(id.clone())),
    };
    QueuePlace {
        session_id,
        ask_id,
        next: placed.next.map(|at| at as i64),
    }
}
