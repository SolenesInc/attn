use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use attn_client::{Reply, ReplySink};
use rune::Tx;
use serde::Serialize;

use crate::State;
use crate::app_store::AppStore;

pub(crate) type Then<S = State> = Box<dyn FnOnce(&mut S, Answer, &mut Tx)>;

pub(crate) enum Answer {
    Reply(Reply),
    NotSent,
    Dropped,
}

impl Answer {
    pub(crate) fn parse<T: serde::de::DeserializeOwned>(&self) -> Option<T> {
        match self {
            Answer::Reply(reply) => reply.parse(),
            Answer::NotSent | Answer::Dropped => None,
        }
    }

    pub(crate) fn outcome(self) -> Result<Reply, String> {
        match self {
            Answer::Reply(reply) if reply.body["success"] == true => Ok(reply),
            Answer::Reply(reply) => Err(reply.body["error"]
                .as_str()
                .filter(|e| !e.is_empty())
                .map_or_else(|| format!("{} failed", reply.event), str::to_owned)),
            Answer::NotSent => Err("not connected to the daemon".into()),
            Answer::Dropped => Err("the daemon did not answer".into()),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Refused {
    Prefixed(&'static str),
    Bare,
    Quiet,
}

impl Refused {
    pub(crate) fn say(self, reason: String) -> Option<String> {
        match self {
            Refused::Prefixed(what) => Some(format!("{what}: {reason}")),
            Refused::Bare => Some(reason),
            Refused::Quiet => None,
        }
    }
}

pub fn reply_sink(shared: Arc<AppStore>) -> ReplySink {
    Box::new(move |reply| shared.route_reply(reply))
}

pub struct Requests<S = State> {
    pub(crate) inbox: Vec<Reply>,
    waiting: HashMap<String, VecDeque<Waiting<S>>>,
    sent: u64,
}

impl<S> Default for Requests<S> {
    fn default() -> Self {
        Requests {
            inbox: Vec::new(),
            waiting: HashMap::new(),
            sent: 0,
        }
    }
}

struct Waiting<S> {
    command: serde_json::Value,
    sent: u64,
    on: attn_client::Reach,
    then: Then<S>,
}

impl<S> Requests<S> {
    pub(crate) fn wait(
        &mut self,
        id: String,
        command: &impl Serialize,
        on: attn_client::Reach,
        then: Then<S>,
    ) {
        self.sent += 1;
        let waiting = Waiting {
            command: serde_json::to_value(command).unwrap_or_default(),
            sent: self.sent,
            on,
            then,
        };
        self.waiting.entry(id).or_default().push_back(waiting);
    }

    pub(crate) fn answered_by(&mut self, reply: &Reply) -> Option<Then<S>> {
        if reply.event == "command_error" && reply.body["terminal_id"].is_string() {
            return None;
        }
        let id = if reply.event == "command_error" {
            oldest_waiting(self, reply.body["cmd"].as_str().unwrap_or_default())
        } else {
            Some(reply.request_id.clone())
        }?;
        let queue = self.waiting.get_mut(&id)?;
        let waiting = queue.pop_front()?;
        if queue.is_empty() {
            self.waiting.remove(&id);
        }
        Some(waiting.then)
    }

    pub(crate) fn unanswerable(&mut self, on: attn_client::Reach) -> Vec<Then<S>> {
        let mut dropped = Vec::new();
        self.waiting.retain(|_, queue| {
            let mut kept = VecDeque::new();
            while let Some(waiting) = queue.pop_front() {
                if waiting.on == on {
                    dropped.push(waiting.then);
                } else {
                    kept.push_back(waiting);
                }
            }
            *queue = kept;
            !queue.is_empty()
        });
        dropped
    }
}

impl State {
    pub(crate) fn ask<M: Serialize>(
        &mut self,
        build: impl FnOnce(String) -> M,
        then: impl FnOnce(&mut State, Answer, &mut Tx) + 'static,
        tx: &mut Tx,
    ) {
        let id = self.next_request_id();
        let command = build(id.clone());
        self.ask_as(id, &command, then, tx);
    }

    pub(crate) fn ask_here<M: Serialize>(
        &mut self,
        build: impl FnOnce(String) -> M,
        then: impl FnOnce(&mut State, Answer, &mut Tx) + 'static,
        tx: &mut Tx,
    ) {
        let id = self.next_request_id();
        let command = build(id.clone());
        match self.daemon.send(&command) {
            Ok(()) => {
                self.claim_request(&id);
                self.requests
                    .wait(id, &command, attn_client::Reach::Home, Box::new(then));
            }
            Err(_) => then(self, Answer::NotSent, tx),
        }
    }

    pub(crate) fn claim_request(&self, id: &str) {
        if let Some(tile) = &self.window.tile {
            self.shared.claim_request(id, tile.key());
        }
    }

    pub(crate) fn next_request_id(&self) -> String {
        format!("native-{}", uuid::Uuid::new_v4())
    }

    pub(crate) fn ask_as(
        &mut self,
        id: String,
        command: &impl Serialize,
        then: impl FnOnce(&mut State, Answer, &mut Tx) + 'static,
        tx: &mut Tx,
    ) -> bool {
        self.ask_on(attn_client::Reach::Home, id, command, then, tx)
    }

    pub(crate) fn ask_on(
        &mut self,
        on: attn_client::Reach,
        id: String,
        command: &impl Serialize,
        then: impl FnOnce(&mut State, Answer, &mut Tx) + 'static,
        tx: &mut Tx,
    ) -> bool {
        let sent = match on {
            attn_client::Reach::Machine => self.terminals.links.to(on).send(command),
            attn_client::Reach::Home
                if self.facts.connection != attn_client::Connection::Connected =>
            {
                Err(attn_client::NotConnected)
            }
            attn_client::Reach::Home => self.daemon.send(command),
        };
        match sent {
            Ok(()) => {
                self.claim_request(&id);
                self.requests.wait(id, command, on, Box::new(then));
                true
            }
            Err(_) => {
                then(self, Answer::NotSent, tx);
                false
            }
        }
    }

    pub(crate) fn act<M: Serialize>(
        &mut self,
        build: impl FnOnce(String) -> M,
        refused: Refused,
        done: impl FnOnce(&mut State, Reply, &mut Tx) + 'static,
        tx: &mut Tx,
    ) {
        let id = self.next_request_id();
        let command = build(id.clone());
        self.act_as(id, &command, refused, done, tx);
    }

    pub(crate) fn act_as(
        &mut self,
        id: String,
        command: &impl Serialize,
        refused: Refused,
        done: impl FnOnce(&mut State, Reply, &mut Tx) + 'static,
        tx: &mut Tx,
    ) {
        self.act_on(attn_client::Reach::Home, id, command, refused, done, tx);
    }

    pub(crate) fn act_on(
        &mut self,
        on: attn_client::Reach,
        id: String,
        command: &impl Serialize,
        refused: Refused,
        done: impl FnOnce(&mut State, Reply, &mut Tx) + 'static,
        tx: &mut Tx,
    ) {
        self.ask_on(
            on,
            id,
            command,
            move |state, answer, tx| match answer.outcome() {
                Ok(reply) => done(state, reply, tx),
                Err(reason) => {
                    if let Some(text) = refused.say(reason) {
                        state.window.notify(text, tx);
                    }
                }
            },
            tx,
        );
    }
}

impl<S> Requests<S> {
    pub(crate) fn waits_for(&self, asks: impl Fn(&serde_json::Value) -> bool) -> bool {
        self.waiting
            .values()
            .flat_map(|q| q.iter())
            .any(|w| asks(&w.command))
    }
}

pub(crate) fn drain(state: &mut State, tx: &mut Tx) -> bool {
    let replies = std::mem::take(&mut state.requests.inbox);
    let mut answered = false;
    let mut unclaimed = Vec::new();
    for reply in replies {
        if crate::callouts::receive(state, &reply, tx)
            || crate::browser::receive(state, &reply, tx)
            || crate::view::agent::receive(state, &reply, tx)
            || crate::notebook::receive(state, &reply, tx)
            || crate::garden::receive(state, &reply, tx)
        {
            answered = true;
            continue;
        }
        if crate::settings::machines::progressed(state, &reply)
            || crate::ledger::worktrees::progressed(state, &reply)
        {
            answered = true;
            continue;
        }
        if let Some(then) = state.requests.answered_by(&reply) {
            then(state, Answer::Reply(reply), tx);
            answered = true;
        } else if crate::settings::machines::refused(state, &reply)
            || crate::desktop::refusal::receive(state, &reply, tx)
        {
            answered = true;
        } else if let Some(text) = unasked_refusal(&reply) {
            state.window.notify(text, tx);
            answered = true;
        } else {
            unclaimed.push(reply);
        }
    }
    if state.window.tile.is_none() {
        crate::quick_capture::hand(state, &unclaimed);
        state.shared.deliver_unclaimed_to_pop_outs(unclaimed);
    }
    answered
}

fn oldest_waiting<S>(requests: &Requests<S>, cmd: &str) -> Option<String> {
    requests
        .waiting
        .iter()
        .filter_map(|(id, q)| {
            let front = q.front()?;
            (!cmd.is_empty() && front.command["cmd"] == cmd).then_some((id, front.sent))
        })
        .min_by_key(|(_, sent)| *sent)
        .map(|(id, _)| id.clone())
}

fn unasked_refusal(reply: &Reply) -> Option<String> {
    if reply.event != "command_error" {
        return None;
    }
    let cmd = reply.body["cmd"].as_str().unwrap_or_default();
    let error = reply.body["error"].as_str().unwrap_or_default();
    let or_failed = || {
        if error.is_empty() {
            format!("Command {cmd} failed")
        } else {
            error.to_owned()
        }
    };
    match cmd {
        "unregister" => Some(format!("Could not close that session: {}", or_failed())),
        "settle_turn" | "snooze_turn" | "wait_session" | "wake_turn" | "cancel_countdown"
        | "spawn_session" => Some(or_failed()),
        _ => None,
    }
}

pub(crate) fn forget(state: &mut State, on: attn_client::Reach, tx: &mut Tx) {
    for then in state.requests.unanswerable(on) {
        then(state, Answer::Dropped, tx);
    }
}

pub(crate) fn receive(state: &mut State, replies: Vec<Reply>) {
    state.requests.inbox.extend(replies);
}
