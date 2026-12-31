use std::collections::{HashMap, HashSet};

use attn_protocol::{
    ChatInstallMessage, ChatInstallPhase, ChatInstallResultMessage, ChatProvider,
    ChatProviderStatus, ChatProvidersMessage, ChatProvidersResultMessage, ChatRemoveMessage,
    ChatSignIn, ChatSignInAnswerMessage, ChatSignInMessage, ChatSignInPhase,
    ChatSignInResultMessage, ChatSignOutMessage, SpawnSessionMessage,
};
use rune::Tx;

use crate::State;
use crate::held_shell::{self, Owner};
use crate::requests::Answer;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Harness {
    pub(crate) host: String,
    pub(crate) agent: String,
}

impl Harness {
    pub(crate) fn shell(&self) -> Owner {
        Owner::SignIn {
            host: self.host.clone(),
            agent: self.agent.clone(),
        }
    }
}

#[derive(Default)]
pub(crate) struct Accounts {
    pub(crate) checks: HashMap<String, Result<String, String>>,
    listed: HashMap<Harness, ChatProvider>,
    reads: HashMap<Harness, Read>,
    signing: HashMap<Harness, Signing>,
    signing_out: HashSet<Harness>,
    kept: HashSet<Harness>,
    installs: HashMap<Harness, Install>,
    signed_out: HashMap<String, String>,
    failed: HashMap<Harness, String>,
    pub(crate) revision: u64,
}

#[derive(Default)]
struct Read {
    answered: bool,
    asking: bool,
    again: Option<bool>,
}

enum Signing {
    Starting(String),
    Waiting(ChatSignIn),
    Ending(ChatSignIn),
    Failed(String),
}

enum Install {
    Running { refused: Option<String> },
    Failed(String),
}

pub(crate) enum Card<'a> {
    SignedOut,
    Starting,
    Shell {
        command: &'a [String],
    },
    Checking,
    Failed(&'a str),
    NotInstalled {
        can_install: bool,
        message: Option<&'a str>,
    },
    Installing {
        refused: Option<&'a str>,
    },
    InstallFailed(&'a str),
}

impl Accounts {
    pub(crate) fn listed(&self, harness: &Harness) -> Option<&ChatProvider> {
        self.listed.get(harness)
    }

    pub(crate) fn in_shells(&self) -> impl Iterator<Item = &Harness> {
        (self.signing.iter())
            .filter(|(_, signing)| matches!(signing, Signing::Waiting(_)))
            .map(|(harness, _)| harness)
    }

    pub(crate) fn next_reset(&self, now_ms: i64) -> Option<i64> {
        self.listed
            .values()
            .flat_map(|account| account.connections.iter().flatten())
            .flat_map(|c| c.limits.iter().flatten())
            .map(|l| l.resets_at * 1000)
            .filter(|at| *at > now_ms)
            .min()
    }

    pub(crate) fn logos(&self) -> impl Iterator<Item = &str> {
        self.listed.values().flat_map(|p| {
            let connections = p
                .connections
                .iter()
                .flatten()
                .filter_map(|c| c.logo.as_deref());
            p.logo.as_deref().into_iter().chain(connections)
        })
    }

    pub(crate) fn card(&self, harness: &Harness) -> Option<Card<'_>> {
        match (self.signing.get(harness), self.installs.get(harness)) {
            (Some(Signing::Starting(_)), _) => Some(Card::Starting),
            (Some(Signing::Waiting(sign_in)), _) => Some(Card::Shell {
                command: sign_in.command.as_deref().unwrap_or_default(),
            }),
            (Some(Signing::Ending(_)), _) => Some(Card::Checking),
            (Some(Signing::Failed(why)), _) => Some(Card::Failed(why)),
            (None, Some(Install::Running { refused })) if !self.updating(harness) => {
                Some(Card::Installing {
                    refused: refused.as_deref(),
                })
            }
            (None, Some(Install::Failed(why))) if !self.updating(harness) => {
                Some(Card::InstallFailed(why))
            }
            (None, _) => {
                let listed = self.listed(harness)?;
                match listed.status {
                    ChatProviderStatus::SignedOut => Some(Card::SignedOut),
                    ChatProviderStatus::NotInstalled => Some(Card::NotInstalled {
                        can_install: listed.can_install == Some(true),
                        message: listed.message.as_deref(),
                    }),
                    ChatProviderStatus::Ready
                    | ChatProviderStatus::Unconfirmed
                    | ChatProviderStatus::Unavailable
                    | ChatProviderStatus::Unrecognized(_) => None,
                }
            }
        }
    }

    pub(crate) fn reading(&self, harness: &Harness) -> bool {
        self.reads.get(harness).is_some_and(|read| read.asking)
    }

    pub(crate) fn first_read(&self, harness: &Harness) -> bool {
        self.reads.get(harness).is_some_and(|read| !read.answered)
    }

    pub(crate) fn failure(&self, harness: &Harness) -> Option<&str> {
        self.failed.get(harness).map(String::as_str)
    }

    pub(crate) fn updating(&self, harness: &Harness) -> bool {
        self.installs.contains_key(harness)
            && self
                .listed(harness)
                .is_some_and(|listed| listed.status != ChatProviderStatus::NotInstalled)
    }

    pub(crate) fn signing_out(&self, harness: &Harness) -> bool {
        self.signing_out.contains(harness)
    }

    pub(crate) fn name<'a>(&'a self, harness: &'a Harness) -> &'a str {
        self.listed(harness)
            .map_or(harness.agent.as_str(), |listed| listed.name.as_str())
    }

    fn end_sign_in(&mut self, harness: &Harness) {
        self.signing.remove(harness);
        self.signing_out.remove(harness);
        self.kept.remove(harness);
    }

    fn ready(&mut self, harness: &Harness, account: Option<String>) {
        if let Some(listed) = self.listed.get_mut(harness) {
            listed.status = ChatProviderStatus::Ready;
            listed.account = account.or(listed.account.take());
        }
    }

    fn keep(&mut self, harness: Harness, mut account: ChatProvider) {
        if account.status == ChatProviderStatus::Unavailable
            && let Some(previous) = self.listed.get_mut(&harness)
            && previous.connections.is_some()
        {
            account.connections = previous.connections.take();
        }
        self.listed.insert(harness, account);
    }

    fn changed(&mut self) {
        self.revision += 1;
    }
}

fn accounts(state: &mut State) -> &mut Accounts {
    &mut state.window.accounts
}

pub(crate) fn of_chat(facts: &attn_client::Facts, session: &str) -> Option<Harness> {
    let chat = facts.chats.get(session)?;
    let named = chat.state()?.get("model")?.get("harness")?.as_str()?;
    let session = facts.sessions.iter().find(|s| s.id == session)?;
    (named == session.agent).then(|| Harness {
        host: session.host.clone().unwrap_or_default(),
        agent: session.agent.clone(),
    })
}

pub(crate) fn waits(state: &State, session: &str) -> bool {
    of_chat(&state.facts, session)
        .is_some_and(|harness| state.window.accounts.card(&harness).is_some())
}

pub(crate) fn act(state: &mut State, harness: Harness, tx: &mut Tx) {
    match state.window.accounts.card(&harness) {
        Some(Card::SignedOut | Card::Failed(_)) => sign_in(state, harness, tx),
        Some(
            Card::NotInstalled {
                can_install: true, ..
            }
            | Card::InstallFailed(_),
        ) => install(state, harness, tx),
        _ => {}
    }
}

pub(crate) fn stop(state: &mut State, harness: &Harness, tx: &mut Tx) {
    match state.window.accounts.card(harness) {
        Some(Card::Starting | Card::Shell { .. }) => cancel(state, harness, tx),
        Some(Card::Installing { refused: None }) => cancel_install(state, harness.clone(), tx),
        _ => {}
    }
}

pub(crate) type Reach = (bool, Option<attn_protocol::OutpostReach>);

pub(crate) fn reach(facts: &attn_client::Facts, host: &str) -> Reach {
    let outpost = (facts.outposts.iter()).find(|outpost| outpost.id == host);
    (
        facts.connection == attn_client::Connection::Connected,
        outpost.map(|outpost| outpost.reach.clone()),
    )
}

pub(crate) fn reread(state: &mut State, changed: impl Fn(&Harness) -> bool, tx: &mut Tx) {
    let keys: Vec<_> = accounts(state)
        .reads
        .keys()
        .filter(|h| changed(h))
        .cloned()
        .collect();
    for key in keys {
        read(state, key, false, tx);
    }
}

pub(crate) fn list(state: &mut State, harness: Harness, refresh: bool, tx: &mut Tx) {
    if refresh || !accounts(state).reads.contains_key(&harness) {
        read(state, harness, refresh, tx);
    }
}

fn read(state: &mut State, harness: Harness, refresh: bool, tx: &mut Tx) {
    if state.facts.connection != attn_client::Connection::Connected {
        return;
    }
    let read = accounts(state).reads.entry(harness.clone()).or_default();
    if read.asking {
        read.again = Some(read.again.unwrap_or(false) || refresh);
        return;
    }
    read.asking = true;
    let message = ChatProvidersMessage {
        request_id: state.next_request_id(),
        host: harness.host.clone(),
        agent: harness.agent.clone(),
        refresh: refresh.then_some(true),
        ..ChatProvidersMessage::new()
    };
    state.ask_as(
        message.request_id.clone(),
        &message,
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            let Some(read) = accounts(state).reads.get_mut(&harness) else {
                return;
            };
            read.asking = false;
            if let Some(probe) = read.again.take() {
                self::read(state, harness, probe || refresh, tx);
                return;
            }
            read.answered |= matches!(answer, Answer::Reply(_));
            let Some(account) = (answer.parse::<ChatProvidersResultMessage>())
                .filter(|l| l.success)
                .and_then(|l| l.provider)
            else {
                crate::chat::follow_refusal(state, tx);
                return;
            };
            crate::settings::route::account_arriving(state, &harness, &account);
            let accounts = accounts(state);
            accounts.keep(harness.clone(), account);
            accounts.changed();
            if refresh {
                rediscover_models(state, &harness, tx);
            } else {
                crate::settings::chat::discover_payer(state, &harness, tx);
            }
            if state.window.tile.is_some() {
                state.tick_tile_window(tx);
            } else {
                state.tick(tx);
            }
            crate::settings::route::follow_choices(state, tx);
            crate::chat::follow_refusal(state, tx);
            follow_ready(state, tx);
            crate::chat::set_up_new(state, tx);
        },
        tx,
    );
}

pub(crate) fn sign_out(state: &mut State, harness: Harness, tx: &mut Tx) {
    let message = ChatSignOutMessage {
        request_id: state.next_request_id(),
        host: harness.host.clone(),
        agent: harness.agent.clone(),
        ..ChatSignOutMessage::new()
    };
    ask_account(
        state,
        harness,
        "Sign out",
        message.request_id.clone(),
        &message,
        tx,
    );
}

pub(crate) fn remove(state: &mut State, harness: Harness, tx: &mut Tx) {
    let message = ChatRemoveMessage {
        request_id: state.next_request_id(),
        host: harness.host.clone(),
        agent: harness.agent.clone(),
        ..ChatRemoveMessage::new()
    };
    ask_account(
        state,
        harness,
        "Remove",
        message.request_id.clone(),
        &message,
        tx,
    );
}

fn ask_account(
    state: &mut State,
    harness: Harness,
    action: &'static str,
    request: String,
    message: &impl serde::Serialize,
    tx: &mut Tx,
) {
    if accounts(state).failed.remove(&harness).is_some() {
        accounts(state).changed();
    }
    state.ask_as(
        request,
        message,
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            let accounts = accounts(state);
            match answer.parse::<ChatProvidersResultMessage>() {
                Some(listed) if listed.success => {
                    if let Some(account) = listed.provider {
                        accounts.keep(harness.clone(), account);
                    }
                    if let Some(sign_out) = listed.sign_out {
                        accounts.end_sign_in(&harness);
                        accounts.signing_out.insert(harness.clone());
                        accounts.changed();
                        wait_in_shell(state, harness, sign_out, tx);
                        return;
                    }
                    accounts.changed();
                    rediscover_models(state, &harness, tx);
                    return;
                }
                _ => {
                    let why = answer.outcome().err().unwrap_or_default();
                    accounts
                        .failed
                        .insert(harness, format!("{action} failed: {why}"));
                }
            }
            accounts.changed();
        },
        tx,
    );
}

fn wait_in_shell(state: &mut State, harness: Harness, sign_in: ChatSignIn, tx: &mut Tx) {
    let command = (sign_in.command.as_ref()).map(|command| typed(command, sign_in.env.as_ref()));
    (accounts(state).signing).insert(harness.clone(), Signing::Waiting(sign_in));
    accounts(state).changed();
    if let Some(command) = command
        && held_shell::held(state, &harness.shell()).is_none()
    {
        open_shell(state, &harness, command, tx);
    }
    crate::settings::route::sync_focus(state, tx);
}

pub(crate) fn install(state: &mut State, harness: Harness, tx: &mut Tx) {
    let message = ChatInstallMessage {
        request_id: state.next_request_id(),
        host: harness.host.clone(),
        agent: harness.agent.clone(),
        ..ChatInstallMessage::new()
    };
    let running = Install::Running { refused: None };
    accounts(state).failed.remove(&harness);
    accounts(state).installs.insert(harness.clone(), running);
    accounts(state).changed();
    state.ask_as(
        message.request_id.clone(),
        &message,
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            let result = answer.parse::<ChatInstallResultMessage>();
            let accounts = accounts(state);
            if let Some(listed) = result.as_ref().and_then(|r| r.provider.clone()) {
                accounts.keep(harness.clone(), listed);
            }
            let ended = match (answer.outcome(), result.and_then(|r| r.install)) {
                (Err(why), _) => Some(why),
                (Ok(_), Some(install)) if install.phase == ChatInstallPhase::Failed => {
                    Some((install.message).unwrap_or_else(|| "The download failed.".into()))
                }
                (Ok(_), _) => None,
            };
            let updating = accounts.updating(&harness);
            accounts.installs.remove(&harness);
            match ended {
                Some(why) if updating => {
                    accounts
                        .failed
                        .insert(harness, format!("Update failed: {why}"));
                }
                Some(why) => {
                    accounts.installs.insert(harness, Install::Failed(why));
                }
                None => {
                    accounts.changed();
                    rediscover_models(state, &harness, tx);
                    return;
                }
            }
            accounts.changed();
        },
        tx,
    );
}

fn rediscover_models(state: &mut State, harness: &Harness, tx: &mut Tx) {
    crate::settings::discover_models_at(
        state,
        &harness.host,
        false,
        &harness.agent,
        crate::harness::catalog::CHAT_KIND,
        true,
        tx,
    );
}

pub(crate) fn cancel_install(state: &mut State, harness: Harness, tx: &mut Tx) {
    let message = ChatInstallMessage {
        request_id: state.next_request_id(),
        host: harness.host.clone(),
        agent: harness.agent.clone(),
        cancel: Some(true),
        ..ChatInstallMessage::new()
    };
    state.ask_as(
        message.request_id.clone(),
        &message,
        move |state: &mut State, answer: Answer, _: &mut Tx| {
            let Err(why) = answer.outcome() else {
                return;
            };
            if let Some(Install::Running { refused }) = accounts(state).installs.get_mut(&harness) {
                *refused = Some(why);
                accounts(state).changed();
            }
        },
        tx,
    );
}

pub(crate) fn follow(state: &mut State, shown: &[String], tx: &mut Tx) {
    for session in shown {
        let failed_with = crate::chat::failure::failed_with(&state.facts, session)
            .filter(|harness| !state.window.accounts.listed.contains_key(harness));
        if let Some(harness) = failed_with {
            list(state, harness, false, tx);
        }
        let Some(harness) = of_chat(&state.facts, session) else {
            continue;
        };
        if !state.window.accounts.listed.contains_key(&harness) {
            list(state, harness.clone(), false, tx);
        }
        let ended = signed_out_row(state, session);
        let known = state
            .window
            .accounts
            .signed_out
            .get(session.as_str())
            .cloned();
        match ended {
            Some(row) if known.as_ref() != Some(&row) => {
                accounts(state).signed_out.insert(session.clone(), row);
                accounts(state).changed();
                list(state, harness.clone(), true, tx);
            }
            None if known.is_some() => {
                accounts(state).signed_out.remove(session.as_str());
                accounts(state).changed();
            }
            _ => {}
        }
        let left = matches!(state.window.accounts.card(&harness), Some(Card::SignedOut))
            && held_shell::held(state, &harness.shell()).is_some();
        if left {
            let shell = harness.shell();
            held_shell::close(state, |owner| *owner == shell, tx);
        }
    }
    follow_ready(state, tx);
    end_unasked(state, tx);
}

pub(crate) fn end_unasked(state: &mut State, tx: &mut Tx) {
    if state.facts.connection != attn_client::Connection::Connected
        || crate::settings::chat::open(state)
    {
        return;
    }
    let facts = &state.facts;
    let asked: HashSet<Harness> = (facts.desktops.iter().flat_map(|d| d.panes.iter()))
        .filter(|pane| pane.is_chat())
        .filter_map(|pane| facts.sessions.iter().find(|s| s.id == pane.session_id))
        .map(|session| Harness {
            host: session.host.clone().unwrap_or_default(),
            agent: session.agent.clone(),
        })
        .chain(crate::settings::route::setup_shown(state).map(|(_, harness)| harness))
        .collect();
    let unasked: Vec<Harness> = (state.window.accounts.signing.iter())
        .filter(|(harness, signing)| {
            !matches!(signing, Signing::Starting(_) | Signing::Ending(_))
                && !asked.contains(*harness)
                && !state.window.accounts.kept.contains(*harness)
        })
        .map(|(harness, _)| harness.clone())
        .collect();
    for harness in unasked {
        cancel(state, &harness, tx);
    }
}

fn signed_out_row(state: &State, session: &str) -> Option<String> {
    let row = state.facts.chats.get(session)?.rows().next_back()?;
    let value = row.value();
    (row.kind() == Some(attn_client::RowKind::End)
        && crate::chat::failure::said(value, "kind") == "signed_out")
        .then(|| row.id().to_owned())
}

pub(crate) fn answers_without_its_sign_in(account: &ChatProvider) -> bool {
    account.status == ChatProviderStatus::Ready
        && !account.sign_in.is_empty()
        && (account.can_sign_out != Some(true) || account.message.is_some())
}

fn follow_ready(state: &mut State, tx: &mut Tx) {
    let accounts = &state.window.accounts;
    let ready: Vec<Harness> = (accounts.listed.iter())
        .filter(|(harness, account)| {
            account.status == ChatProviderStatus::Ready
                && !answers_without_its_sign_in(account)
                && !accounts.signing_out(harness)
        })
        .map(|(harness, _)| harness.clone())
        .collect();
    held_shell::close(
        state,
        |owner| ready.iter().any(|harness| harness.shell() == *owner),
        tx,
    );
}

pub(crate) fn sign_in(state: &mut State, harness: Harness, tx: &mut Tx) {
    accounts(state).end_sign_in(&harness);
    accounts(state).failed.remove(&harness);
    let request_id = state.next_request_id();
    accounts(state)
        .signing
        .insert(harness.clone(), Signing::Starting(request_id.clone()));
    if crate::settings::route::setup_outside_chat(state).as_ref() == Some(&harness) {
        accounts(state).kept.insert(harness.clone());
    }
    accounts(state).changed();
    let message = ChatSignInMessage {
        request_id: request_id.clone(),
        host: harness.host.clone(),
        agent: harness.agent.clone(),
        ..ChatSignInMessage::new()
    };
    state.ask_as(
        request_id.clone(),
        &message,
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            if matches!(
                state.window.accounts.signing.get(&harness),
                Some(Signing::Starting(current)) if *current == request_id
            ) {
                signed(state, harness, answer, tx);
            }
        },
        tx,
    );
}

fn signed(state: &mut State, harness: Harness, answer: Answer, tx: &mut Tx) {
    if !state.window.accounts.signing.contains_key(&harness) {
        return;
    }
    let result = answer.parse::<ChatSignInResultMessage>();
    let signed_in = (result.as_ref().and_then(|r| r.sign_in.as_ref()))
        .filter(|sign_in| sign_in.phase == ChatSignInPhase::Succeeded)
        .map(|sign_in| sign_in.message.clone());
    let signing_out = state.window.accounts.signing_out(&harness);
    let mut refused = None;
    let next = match (answer.outcome(), result.and_then(|r| r.sign_in)) {
        (Err(why), _) if signing_out => {
            refused = Some(why);
            None
        }
        (Err(why), _) => Some(Signing::Failed(why)),
        (Ok(_), None) => None,
        (Ok(_), Some(sign_in)) => match sign_in.phase {
            ChatSignInPhase::Waiting => Some(Signing::Waiting(sign_in)),
            ChatSignInPhase::Failed if signing_out => {
                refused = Some((sign_in.message).unwrap_or_else(|| "The sign-out failed.".into()));
                None
            }
            ChatSignInPhase::Cancelled if signing_out => None,
            ChatSignInPhase::Failed => Some(Signing::Failed(
                (sign_in.message).unwrap_or_else(|| "The sign-in failed.".into()),
            )),
            ChatSignInPhase::Cancelled => Some(Signing::Failed(
                (sign_in.message).unwrap_or_else(|| "The sign-in was cancelled.".into()),
            )),
            ChatSignInPhase::Succeeded
            | ChatSignInPhase::SignedOut
            | ChatSignInPhase::Unrecognized(_) => None,
        },
    };
    let shell = match &next {
        Some(Signing::Waiting(sign_in)) => sign_in
            .command
            .as_ref()
            .map(|command| typed(command, sign_in.env.as_ref())),
        _ => None,
    };
    match next {
        Some(next) => {
            accounts(state).signing.insert(harness.clone(), next);
        }
        None => {
            accounts(state).end_sign_in(&harness);
            list(state, harness.clone(), true, tx);
        }
    }
    if let Some(account) = signed_in {
        accounts(state).ready(&harness, account);
        if !signing_out {
            crate::settings::route::signed_in(state, &harness);
        }
    }
    if let Some(why) = refused {
        (accounts(state).failed).insert(harness.clone(), format!("Sign out failed: {why}"));
    }
    accounts(state).changed();
    if matches!(
        state.window.accounts.signing.get(&harness),
        Some(Signing::Waiting(_))
    ) {
        end_unasked(state, tx);
    }
    match shell {
        Some(command)
            if state.window.accounts.signing.contains_key(&harness)
                && held_shell::held(state, &harness.shell()).is_none() =>
        {
            open_shell(state, &harness, command, tx)
        }
        Some(_) => {}
        None => held_shell::close(state, |owner| *owner == harness.shell(), tx),
    }
    crate::settings::route::sync_focus(state, tx);
}

fn open_shell(state: &mut State, harness: &Harness, command: String, tx: &mut Tx) {
    let spawn = SpawnSessionMessage {
        id: uuid::Uuid::new_v4().to_string(),
        agent: "shell".into(),
        host: Some(harness.host.clone()).filter(|host| !host.is_empty()),
        cwd: "~".into(),
        typed: Some(command),
        cols: 80,
        rows: 24,
        profile_id: state.facts.profiles.selected.clone(),
        ..SpawnSessionMessage::new()
    };
    held_shell::open_sized(state, harness.shell(), spawn, tx);
}

fn typed(command: &[String], env: Option<&std::collections::BTreeMap<String, String>>) -> String {
    let assignments = (env.into_iter().flatten())
        .map(|(name, value)| format!("{name}={}", crate::held_shell::quoted(value)));
    let words = command.iter().map(|word| crate::held_shell::quoted(word));
    assignments.chain(words).collect::<Vec<_>>().join(" ")
}

enum Reply {
    Exited(bool),
    Cancel,
}

fn answer(state: &mut State, harness: &Harness, reply: Reply, tx: &mut Tx) {
    let flow = match state.window.accounts.signing.get(harness) {
        Some(Signing::Waiting(sign_in) | Signing::Ending(sign_in)) => sign_in.flow.clone(),
        _ => return,
    };
    let (exited, cancel) = match reply {
        Reply::Exited(exited) => (Some(exited), None),
        Reply::Cancel => (None, Some(true)),
    };
    let message = ChatSignInAnswerMessage {
        request_id: state.next_request_id(),
        host: harness.host.clone(),
        agent: harness.agent.clone(),
        flow,
        exited,
        cancel,
        ..ChatSignInAnswerMessage::new()
    };
    let apply = matches!(reply, Reply::Exited(_));
    let answered = harness.clone();
    state.ask_as(
        message.request_id.clone(),
        &message,
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            if apply {
                signed(state, answered, answer, tx);
            }
        },
        tx,
    );
}

pub(crate) fn shell_exited(state: &mut State, harness: Harness, exit: Option<i32>, tx: &mut Tx) {
    let waiting = (accounts(state).signing.iter())
        .any(|(p, s)| *p == harness && matches!(s, Signing::Waiting(_)));
    if !waiting {
        return;
    }
    let Some(Signing::Waiting(sign_in)) = accounts(state).signing.remove(&harness) else {
        return;
    };
    accounts(state)
        .signing
        .insert(harness.clone(), Signing::Ending(sign_in));
    accounts(state).changed();
    answer(state, &harness, Reply::Exited(exit == Some(0)), tx);
    held_shell::close(state, |owner| *owner == harness.shell(), tx);
    crate::settings::route::sync_focus(state, tx);
}

pub(crate) fn cancel(state: &mut State, harness: &Harness, tx: &mut Tx) {
    answer(state, harness, Reply::Cancel, tx);
    accounts(state).end_sign_in(harness);
    accounts(state).changed();
    held_shell::close(state, |owner| *owner == harness.shell(), tx);
    crate::settings::route::sync_focus(state, tx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_read_answer_for_missing_entry_is_dropped() {
        let mut state = State::default();
        std::sync::Arc::make_mut(&mut state.facts).connection = attn_client::Connection::Connected;
        let harness = Harness {
            host: String::new(),
            agent: "opencode".into(),
        };
        let mut tx = Tx::default();

        read(&mut state, harness.clone(), false, &mut tx);
        assert!(state.window.accounts.reading(&harness));
        state.window.accounts.reads.remove(&harness);
        crate::requests::drain(&mut state, &mut tx);

        assert!(!state.window.accounts.reading(&harness));
        assert!(state.window.accounts.listed(&harness).is_none());
    }
}
