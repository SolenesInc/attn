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
        self.settled().map_err(String::from)
    }

    pub(crate) fn settled(self) -> Result<Reply, Failure> {
        match self {
            Answer::Reply(reply) if reply.body["success"] == true => Ok(reply),
            Answer::Reply(reply) => {
                let failure = &reply.body["failure"];
                let said = [&reply.body["error"], &failure["details"], &failure["text"]];
                let mut said = said.into_iter().filter_map(|said| said.as_str());
                Err(Failure::Refused(
                    said.find(|said| !said.is_empty())
                        .map_or_else(|| format!("{} failed", reply.event), str::to_owned),
                ))
            }
            Answer::NotSent => Err(Failure::Lost("not connected to the daemon")),
            Answer::Dropped => Err(Failure::Lost("the daemon did not answer")),
        }
    }
}

/// Why a request did not go through: the daemon was out of reach, so it can go again as it is, or
/// something refused it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Failure {
    Lost(&'static str),
    Refused(String),
}

impl From<Failure> for String {
    fn from(failure: Failure) -> String {
        match failure {
            Failure::Lost(why) => why.into(),
            Failure::Refused(why) => why,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct ProfileGen(u64);

impl ProfileGen {
    pub(crate) fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SlotKey {
    ChatSend(String),
    MachineProcesses(String),
    NotificationsList,
    NotificationsLeaving(String),
    AutomationsList,
    AutomationsRuns(i64),
    GardenSearch,
    LedgerWorktrees,
    ConversationSearch,
    ConversationRead,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Scope {
    pub(crate) profile: Option<ProfileGen>,
    pub(crate) slot: Option<SlotKey>,
}

pub fn reply_sink(shared: Arc<AppStore>) -> ReplySink {
    Box::new(move |reply| shared.route_reply(reply))
}

pub struct Requests<S = State> {
    pub(crate) inbox: Vec<Reply>,
    deferred: Vec<Deferred<S>>,
    waiting: HashMap<String, VecDeque<Waiting<S>>>,
    sent: u64,
}

impl<S> Default for Requests<S> {
    fn default() -> Self {
        Requests {
            inbox: Vec::new(),
            deferred: Vec::new(),
            waiting: HashMap::new(),
            sent: 0,
        }
    }
}

struct Deferred<S> {
    scope: Scope,
    then: Then<S>,
    answer: Answer,
}

struct Waiting<S> {
    command: serde_json::Value,
    sent: u64,
    on: attn_client::Reach,
    scope: Scope,
    then: Then<S>,
}

struct Matched<S> {
    profile: Option<ProfileGen>,
    then: Then<S>,
}

impl<S> Requests<S> {
    pub(crate) fn cancel_slot(&mut self, slot: &SlotKey) {
        self.waiting.retain(|_, queue| {
            queue.retain(|w| w.scope.slot.as_ref() != Some(slot));
            !queue.is_empty()
        });
        self.deferred
            .retain(|d| d.scope.slot.as_ref() != Some(slot));
    }

    fn defer(&mut self, scope: Scope, then: Then<S>, answer: Answer, tx: &mut Tx) {
        if let Some(slot) = &scope.slot {
            self.cancel_slot(slot);
        }
        self.deferred.push(Deferred {
            scope,
            then,
            answer,
        });
        tx.wake_at(tx.clock());
    }

    pub(crate) fn wait(
        &mut self,
        id: String,
        command: &impl Serialize,
        on: attn_client::Reach,
        then: Then<S>,
    ) {
        self.wait_scoped(id, command, on, Scope::default(), then);
    }

    fn wait_scoped(
        &mut self,
        id: String,
        command: &impl Serialize,
        on: attn_client::Reach,
        scope: Scope,
        then: Then<S>,
    ) {
        if let Some(slot) = &scope.slot {
            self.cancel_slot(slot);
        }
        self.sent += 1;
        let waiting = Waiting {
            command: serde_json::to_value(command).unwrap_or_default(),
            sent: self.sent,
            on,
            scope,
            then,
        };
        self.waiting.entry(id).or_default().push_back(waiting);
    }

    pub(crate) fn answered_by(&mut self, reply: &Reply) -> Option<Then<S>> {
        self.answered_matched(reply).map(|matched| matched.then)
    }

    fn answered_matched(&mut self, reply: &Reply) -> Option<Matched<S>> {
        if reply.event == "command_error" && reply.body["terminal_id"].is_string() {
            return None;
        }
        if reply.event == "command_error" {
            let cmd = reply.body["cmd"].as_str().unwrap_or_default();
            let (id, index) = oldest_waiting(self, cmd)?;
            return self.take_at(&id, index);
        }
        let id = &reply.request_id;
        let queue = self.waiting.get(id)?;
        let index = match_in_queue(queue, reply)?;
        self.take_at(id, index)
    }

    fn take_at(&mut self, id: &str, index: usize) -> Option<Matched<S>> {
        let queue = self.waiting.get_mut(id)?;
        let waiting = queue.remove(index)?;
        if queue.is_empty() {
            self.waiting.remove(id);
        }
        Some(Matched {
            profile: waiting.scope.profile,
            then: waiting.then,
        })
    }

    pub(crate) fn unanswerable(&mut self, on: attn_client::Reach) -> Vec<Then<S>> {
        self.unanswerable_matched(on)
            .into_iter()
            .map(|matched| matched.then)
            .collect()
    }

    fn unanswerable_matched(&mut self, on: attn_client::Reach) -> Vec<Matched<S>> {
        let mut dropped = Vec::new();
        self.waiting.retain(|_, queue| {
            let mut kept = VecDeque::new();
            while let Some(waiting) = queue.pop_front() {
                if waiting.on == on {
                    dropped.push(Matched {
                        profile: waiting.scope.profile,
                        then: waiting.then,
                    });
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
        self.claim_request(&id);
        match self.daemon.send(&command) {
            Ok(()) => {
                self.requests.wait_scoped(
                    id,
                    &command,
                    attn_client::Reach::Home,
                    Scope::default(),
                    Box::new(then),
                );
            }
            Err(_) => {
                self.shared.release_request(&id);
                self.requests
                    .defer(Scope::default(), Box::new(then), Answer::NotSent, tx);
            }
        }
    }

    pub(crate) fn ask_scoped<M: Serialize>(
        &mut self,
        scope: Scope,
        build: impl FnOnce(String) -> M,
        then: impl FnOnce(&mut State, Answer, &mut Tx) + 'static,
        tx: &mut Tx,
    ) -> bool {
        let id = self.next_request_id();
        let command = build(id.clone());
        self.ask_scoped_as(id, scope, &command, then, tx)
    }

    pub(crate) fn ask_scoped_as(
        &mut self,
        id: String,
        scope: Scope,
        command: &impl Serialize,
        then: impl FnOnce(&mut State, Answer, &mut Tx) + 'static,
        tx: &mut Tx,
    ) -> bool {
        self.ask_on_scoped(attn_client::Reach::Home, id, scope, command, then, tx)
    }

    pub(crate) fn claim_request(&self, id: &str) {
        match &self.window.tile {
            Some(tile) => self.shared.claim_request(id, tile.key()),
            None => self.shared.release_request(id),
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
        self.ask_on_scoped(on, id, Scope::default(), command, then, tx)
    }

    fn ask_on_scoped(
        &mut self,
        on: attn_client::Reach,
        id: String,
        scope: Scope,
        command: &impl Serialize,
        then: impl FnOnce(&mut State, Answer, &mut Tx) + 'static,
        tx: &mut Tx,
    ) -> bool {
        self.claim_request(&id);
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
                self.requests
                    .wait_scoped(id, command, on, scope, Box::new(then));
                true
            }
            Err(_) => {
                self.shared.release_request(&id);
                self.requests
                    .defer(scope, Box::new(then), Answer::NotSent, tx);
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

fn deliver_matched(
    state: &mut State,
    matched: Matched<State>,
    answer: Answer,
    tx: &mut Tx,
) -> bool {
    if matched
        .profile
        .is_some_and(|profile| profile != state.current_profile_gen())
    {
        return false;
    }
    (matched.then)(state, answer, tx);
    true
}

pub(crate) fn deliver_direct(state: &mut State, reply: &Reply, tx: &mut Tx) -> bool {
    let Some(matched) = state.requests.answered_matched(reply) else {
        return false;
    };
    deliver_matched(state, matched, Answer::Reply(reply.clone()), tx)
}

pub(crate) fn drain(state: &mut State, tx: &mut Tx) -> bool {
    let deferred = std::mem::take(&mut state.requests.deferred);
    let mut answered = false;
    for deferred in deferred {
        let matched = Matched {
            profile: deferred.scope.profile,
            then: deferred.then,
        };
        answered |= deliver_matched(state, matched, deferred.answer, tx);
    }
    let replies = std::mem::take(&mut state.requests.inbox);
    let mut unclaimed = Vec::new();
    for reply in replies {
        if crate::callouts::receive(state, &reply, tx)
            || crate::browser::receive(state, &reply, tx)
            || crate::tile_agent::receive(state, &reply, tx)
            || crate::attndoc::leaving::receive(state, &reply)
            || crate::notebook::receive(state, &reply, tx)
            || crate::garden::receive(state, &reply, tx)
        {
            answered = true;
            continue;
        }
        if crate::settings::machines::progressed(state, &reply)
            || crate::ledger::worktrees::progressed(state, &reply)
            || crate::files::progressed(state, &reply, tx)
        {
            answered = true;
            continue;
        }
        if let Some(matched) = state.requests.answered_matched(&reply) {
            answered |= deliver_matched(state, matched, Answer::Reply(reply), tx);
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

fn command_for_event(event: &str) -> Option<&'static str> {
    match event {
        "spawn_result" => Some("spawn_session"),
        "rename_result" => Some("rename_session"),
        "reload_session_result" => Some("reload_session"),
        "session_context_window_cap_result" => Some("set_session_context_window_cap"),
        "refresh_prs_result" => Some("refresh_prs"),
        "fetch_pr_details_result" => Some("fetch_pr_details"),
        "plugins_updated" => Some("list_plugins"),
        _ => None,
    }
}

fn matches_command<S>(waiting: &Waiting<S>, reply: &Reply) -> bool {
    let cmd = waiting.command["cmd"].as_str();
    if let Some(expected) = command_for_event(&reply.event) {
        return cmd == Some(expected);
    }
    if reply.event == "pr_action_result" {
        return match reply.body["action"].as_str() {
            Some("approve") => cmd == Some("approve_pr"),
            Some("merge") => cmd == Some("merge_pr"),
            _ => true,
        };
    }
    true
}

fn match_in_queue<S>(queue: &VecDeque<Waiting<S>>, reply: &Reply) -> Option<usize> {
    if reply.event == "fetch_pr_details_result"
        && let Some(prs) = reply.body["prs"].as_array()
    {
        if let Some(index) = queue.iter().position(|w| {
            matches_command(w, reply)
                && w.command["id"].as_str().is_some_and(|id| {
                    prs.iter().any(|pr| {
                        pr["id"].as_str() == Some(id)
                            && pr["head_branch"]
                                .as_str()
                                .is_some_and(|branch| !branch.is_empty())
                    })
                })
        }) {
            return Some(index);
        }
        if let Some(index) = queue.iter().position(|w| {
            matches_command(w, reply)
                && w.command["id"]
                    .as_str()
                    .is_some_and(|id| prs.iter().any(|pr| pr["id"].as_str() == Some(id)))
        }) {
            return Some(index);
        }
    }
    queue.iter().position(|w| matches_command(w, reply))
}

fn oldest_waiting<S>(requests: &Requests<S>, cmd: &str) -> Option<(String, usize)> {
    if cmd.is_empty() {
        return None;
    }
    requests
        .waiting
        .iter()
        .flat_map(|(id, q)| {
            q.iter()
                .enumerate()
                .filter(|(_, w)| w.command["cmd"] == cmd)
                .map(move |(index, w)| (id, index, w.sent))
        })
        .min_by_key(|(_, _, sent)| *sent)
        .map(|(id, index, _)| (id.clone(), index))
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
    for matched in state.requests.unanswerable_matched(on) {
        deliver_matched(state, matched, Answer::Dropped, tx);
    }
}

pub(crate) fn receive(state: &mut State, replies: Vec<Reply>) {
    state.requests.inbox.extend(replies);
}
