//! What the window knows of the account of each harness that runs in a chat, on each machine,
//! from the daemon's last answers, and the setup running for each. The model picker and
//! Settings → Chat draw each harness's setup from it.

use std::collections::{HashMap, HashSet};

use attn_protocol::{
    ChatInstallMessage, ChatInstallResultMessage, ChatProvider, ChatProvidersMessage,
    ChatProvidersResultMessage, ChatRemoveMessage, ChatSignIn, ChatSignInAnswerMessage,
    ChatSignInMessage, ChatSignInResultMessage, ChatSignOutMessage, SpawnSessionMessage,
};
use rune::Tx;

use crate::State;
use crate::held_shell::{self, Owner};
use crate::requests::Answer;

/// A harness's chat adapter on one machine, whose one account it signs in to: `host` is empty for
/// the home.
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
    listed: HashMap<Harness, ChatProvider>,
    listing: HashSet<Harness>,
    /// The harnesses whose listing the daemon refused, with how many times their machine's
    /// reach had changed when asked; asked again once it changes again.
    refused: HashMap<Harness, u64>,
    /// The reach of each machine asked for its accounts, as last seen, with how many times it
    /// changed since.
    reaches: HashMap<String, (Reach, u64)>,
    signing: HashMap<Harness, Signing>,
    /// The harnesses whose running sign-in is a sign-out the person runs in a terminal.
    signing_out: HashSet<Harness>,
    /// The sign-ins a model picker outside any chat started: they run until they end or the
    /// person cancels them.
    kept: HashSet<Harness>,
    installs: HashMap<Harness, Install>,
    /// The last end row that said each chat's harness signed it out, by session.
    signed_out: HashMap<String, String>,
    /// What failed of each harness's last sign-out or remove, and why, until the next action on
    /// it.
    failed: HashMap<Harness, String>,
    /// Counts each change to what the setups show.
    pub(crate) revision: u64,
}

enum Signing {
    Starting,
    Waiting(ChatSignIn),
    Ending(ChatSignIn),
    Failed(String),
}

enum Install {
    /// Running until its own answer ends it; `refused` says why the home refused the last
    /// Cancel.
    Running {
        refused: Option<String>,
    },
    Failed(String),
}

/// The step a harness's setup stands at; none while the harness is ready or not listed yet.
pub(crate) enum Card<'a> {
    SignedOut,
    Starting,
    /// The sign-in runs `command` in a shell on the harness's machine.
    Shell {
        command: &'a [String],
    },
    Checking,
    Failed(&'a str),
    /// The harness's program is not on the machine; `can_install` when attn can download it.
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
    /// The account `harness` answered last, once it answered.
    pub(crate) fn listed(&self, harness: &Harness) -> Option<&ChatProvider> {
        self.listed.get(harness)
    }

    /// The harnesses whose sign-in runs its command in a shell now.
    pub(crate) fn in_shells(&self) -> impl Iterator<Item = &Harness> {
        (self.signing.iter())
            .filter(|(_, signing)| matches!(signing, Signing::Waiting(_)))
            .map(|(harness, _)| harness)
    }

    /// The hashes of the marks of every harness listed.
    pub(crate) fn logos(&self) -> impl Iterator<Item = &str> {
        (self.listed.values()).filter_map(|p| p.logo.as_deref())
    }

    pub(crate) fn card(&self, harness: &Harness) -> Option<Card<'_>> {
        match (self.signing.get(harness), self.installs.get(harness)) {
            (Some(Signing::Starting), _) => Some(Card::Starting),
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
                match listed.status.as_str() {
                    "signed_out" => Some(Card::SignedOut),
                    "not_installed" => Some(Card::NotInstalled {
                        can_install: listed.can_install == Some(true),
                        message: listed.message.as_deref(),
                    }),
                    _ => None,
                }
            }
        }
    }

    /// What failed of the last sign-out or remove of `harness`, and why.
    pub(crate) fn failure(&self, harness: &Harness) -> Option<&str> {
        self.failed.get(harness).map(String::as_str)
    }

    /// Whether the install of `harness` updates a program it runs, which its chats keep using
    /// meanwhile, rather than fetching a missing one.
    pub(crate) fn updating(&self, harness: &Harness) -> bool {
        self.installs.contains_key(harness)
            && self
                .listed(harness)
                .is_some_and(|listed| listed.status != "not_installed")
    }

    /// Whether the sign-in running for `harness` signs it out.
    pub(crate) fn signing_out(&self, harness: &Harness) -> bool {
        self.signing_out.contains(harness)
    }

    /// What `harness` is called, as its account names it once answered.
    pub(crate) fn name<'a>(&'a self, harness: &'a Harness) -> &'a str {
        self.listed(harness)
            .map_or(harness.agent.as_str(), |listed| listed.name.as_str())
    }

    fn end_sign_in(&mut self, harness: &Harness) {
        self.signing.remove(harness);
        self.signing_out.remove(harness);
        self.kept.remove(harness);
    }

    /// Takes `harness` as ready once its sign-in succeeded, until the listing read again says
    /// how it stands.
    fn ready(&mut self, harness: &Harness, account: Option<String>) {
        if let Some(listed) = self.listed.get_mut(harness) {
            listed.status = "ready".into();
            listed.account = account.or(listed.account.take());
        }
    }

    fn keep(&mut self, harness: Harness, account: ChatProvider) {
        self.listed.insert(harness, account);
    }

    fn changed(&mut self) {
        self.revision += 1;
    }
}

fn accounts(state: &mut State) -> &mut Accounts {
    &mut state.window.accounts
}

/// The harness of the chat of `session` on the chat's machine, once the chat says the model it
/// runs on.
pub(crate) fn of_chat(facts: &attn_client::Facts, session: &str) -> Option<Harness> {
    let chat = facts.chats.get(session)?;
    let named = chat.state()?.get("model")?.get("harness")?.as_str()?;
    let session = facts.sessions.iter().find(|s| s.id == session)?;
    (named == session.agent).then(|| Harness {
        host: session.host.clone().unwrap_or_default(),
        agent: session.agent.clone(),
    })
}

/// Whether the chat of `session` waits on its harness's setup before it takes words.
pub(crate) fn waits(state: &State, session: &str) -> bool {
    of_chat(&state.facts, session)
        .is_some_and(|harness| state.window.accounts.card(&harness).is_some())
}

/// The setup's next step for `harness`, as its main button or Return takes it: signing in, or
/// downloading the harness's program.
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

/// Stops what the setup of `harness` runs: its sign-in and shell, or its download.
pub(crate) fn stop(state: &mut State, harness: &Harness, tx: &mut Tx) {
    match state.window.accounts.card(harness) {
        Some(Card::Starting | Card::Shell { .. }) => cancel(state, harness, tx),
        Some(Card::Installing { refused: None }) => cancel_install(state, harness.clone(), tx),
        _ => {}
    }
}

/// Whether the app is connected, and how the outpost `host` names is reached: what a refused
/// listing waits to change.
pub(crate) type Reach = (bool, Option<String>);

pub(crate) fn reach(facts: &attn_client::Facts, host: &str) -> Reach {
    let outpost = (facts.outposts.iter()).find(|outpost| outpost.id == host);
    (
        facts.connection == attn_client::Connection::Connected,
        outpost.map(|outpost| outpost.reach.clone()),
    )
}

impl Accounts {
    /// How many times the reach of `host` changed since this window first asked it.
    fn reach_changes(&mut self, facts: &attn_client::Facts, host: &str) -> u64 {
        let now = reach(facts, host);
        let (seen, changes) = (self.reaches.entry(host.to_owned())).or_insert((now.clone(), 0));
        if *seen != now {
            *seen = now;
            *changes += 1;
        }
        *changes
    }
}

/// Forgets the refused listings whose machine's reach changed since they were asked, even when
/// it changed back, so they are asked again.
pub(crate) fn forget_refusals(state: &mut State) {
    let facts = &state.facts;
    let accounts = &mut state.window.accounts;
    let hosts: Vec<String> = accounts.reaches.keys().cloned().collect();
    for host in hosts {
        accounts.reach_changes(facts, &host);
    }
    let reaches = &accounts.reaches;
    (accounts.refused).retain(|harness, asked| {
        reaches
            .get(&harness.host)
            .is_some_and(|(_, changes)| changes == asked)
    });
}

/// Asks `harness` for its account once at a time; `refresh` reads it again.
pub(crate) fn list(state: &mut State, harness: Harness, refresh: bool, tx: &mut Tx) {
    if state.facts.connection != attn_client::Connection::Connected
        || !refresh && state.window.accounts.refused.contains_key(&harness)
        || !accounts(state).listing.insert(harness.clone())
    {
        return;
    }
    let message = ChatProvidersMessage {
        request_id: state.next_request_id(),
        host: harness.host.clone(),
        agent: harness.agent.clone(),
        refresh: refresh.then_some(true),
        ..ChatProvidersMessage::new()
    };
    let asked_under = (state.window.accounts).reach_changes(&state.facts, &harness.host);
    state.ask_as(
        message.request_id.clone(),
        &message,
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            if matches!(answer, Answer::Dropped | Answer::NotSent) {
                accounts(state).listing.remove(&harness);
                return;
            }
            let account = (answer.parse::<ChatProvidersResultMessage>())
                .filter(|l| l.success)
                .and_then(|l| l.providers?.into_iter().next());
            accounts(state).listing.remove(&harness);
            let Some(account) = account else {
                let now = (state.window.accounts).reach_changes(&state.facts, &harness.host);
                if now == asked_under {
                    accounts(state).refused.insert(harness, asked_under);
                } else {
                    list(state, harness, refresh, tx);
                }
                return;
            };
            let accounts = accounts(state);
            accounts.refused.remove(&harness);
            accounts.listed.insert(harness.clone(), account);
            accounts.changed();
            if refresh {
                crate::settings::discover_models_at(
                    state,
                    &harness.host,
                    &harness.agent,
                    crate::harness::catalog::CHAT_KIND,
                    true,
                    tx,
                );
            }
            follow_ready(state, tx);
            crate::chat::set_up_new(state, tx);
        },
        tx,
    );
}

/// Signs `harness` out on its machine, or starts the sign-out the person runs in its sign-in
/// shell; the answer gives the account as it is after, or says why the home refused, which the
/// harness's row then shows.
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

/// Deletes the program of `harness` that attn downloaded onto its machine; the answer gives the
/// account as it is after, or says why the home refused.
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

/// Asks `message` of the home for `harness`, which answers with its account: a
/// refusal says on the harness's row that `action` failed, and a sign-out to run in a terminal
/// runs in the harness's sign-in shell.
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
                    if let Some(account) = listed.providers.into_iter().flatten().next() {
                        accounts.listed.insert(harness.clone(), account);
                    }
                    if let Some(sign_out) = listed.sign_out {
                        accounts.end_sign_in(&harness);
                        accounts.signing_out.insert(harness.clone());
                        accounts.changed();
                        wait_in_shell(state, harness, sign_out, tx);
                        return;
                    }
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

/// The sign-in or sign-out of `harness` waits on `sign_in`'s command, which its sign-in shell
/// runs.
fn wait_in_shell(state: &mut State, harness: Harness, sign_in: ChatSignIn, tx: &mut Tx) {
    let command = (sign_in.command.as_ref()).map(|command| typed(command, sign_in.env.as_ref()));
    (accounts(state).signing).insert(harness.clone(), Signing::Waiting(sign_in));
    accounts(state).changed();
    if let Some(command) = command
        && held_shell::held(state, &harness.shell()).is_none()
    {
        open_shell(state, &harness, command, tx);
    }
}

/// Downloads the program of `harness` onto its machine; the answer comes once the install
/// ended, with the harness as it is after.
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
        move |state: &mut State, answer: Answer, _tx: &mut Tx| {
            let result = answer.parse::<ChatInstallResultMessage>();
            let accounts = accounts(state);
            if let Some(listed) = result.as_ref().and_then(|r| r.provider.clone()) {
                accounts.keep(harness.clone(), listed);
            }
            let ended = match (answer.outcome(), result.and_then(|r| r.install)) {
                (Err(why), _) => Some(why),
                (Ok(_), Some(install)) if install.phase == "failed" => {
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
                None => {}
            }
            accounts.changed();
        },
        tx,
    );
}

/// Asks the home to cancel the install of `harness`, which ends once the install answers; a
/// refused cancel says why on the card.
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

/// Asks, once, the account of each chat's harness shown; asks again those whose chat a sign-out
/// ended; ends the sign-in shells of accounts that read ready.
pub(crate) fn follow(state: &mut State, shown: &[String], tx: &mut Tx) {
    forget_refusals(state);
    for session in shown {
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

/// A sign-in that neither a chat on the window's desktops nor the model picker's setup asks for
/// any more, as when its tile closed, ends while Settings → Chat does not show it: a waiting
/// flow holds the harness's sign-in server until it is cancelled. A sign-in a picker outside
/// any chat started runs on.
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
            !matches!(signing, Signing::Starting | Signing::Ending(_))
                && !asked.contains(*harness)
                && !state.window.accounts.kept.contains(*harness)
        })
        .map(|(harness, _)| harness.clone())
        .collect();
    for harness in unasked {
        cancel(state, &harness, tx);
    }
}

/// The chat's last row, when it is an end row that says its harness signed the chat out.
fn signed_out_row(state: &State, session: &str) -> Option<String> {
    let row = state.facts.chats.get(session)?.rows().next_back()?;
    let value = row.value();
    (row.kind() == Some(attn_client::RowKind::End)
        && value.get("reason").and_then(|r| r.as_str()) == Some("signed_out"))
    .then(|| row.id().to_owned())
}

fn follow_ready(state: &mut State, tx: &mut Tx) {
    let accounts = &state.window.accounts;
    let ready: Vec<Harness> = (accounts.listed.iter())
        .filter(|(harness, account)| account.status == "ready" && !accounts.signing_out(harness))
        .map(|(harness, _)| harness.clone())
        .collect();
    held_shell::close(
        state,
        |owner| ready.iter().any(|harness| harness.shell() == *owner),
        tx,
    );
}

/// Starts signing in to `harness`, or picks up the sign-in already running for it.
pub(crate) fn sign_in(state: &mut State, harness: Harness, tx: &mut Tx) {
    accounts(state).end_sign_in(&harness);
    accounts(state).failed.remove(&harness);
    accounts(state)
        .signing
        .insert(harness.clone(), Signing::Starting);
    if crate::settings::route::setup_outside_chat(state).as_ref() == Some(&harness) {
        accounts(state).kept.insert(harness.clone());
    }
    accounts(state).changed();
    let message = ChatSignInMessage {
        request_id: state.next_request_id(),
        host: harness.host.clone(),
        agent: harness.agent.clone(),
        ..ChatSignInMessage::new()
    };
    state.ask_as(
        message.request_id.clone(),
        &message,
        move |state: &mut State, answer: Answer, tx: &mut Tx| signed(state, harness, answer, tx),
        tx,
    );
}

/// What the sign-in of `harness` stands at, as the daemon answered.
fn signed(state: &mut State, harness: Harness, answer: Answer, tx: &mut Tx) {
    if !state.window.accounts.signing.contains_key(&harness) {
        return;
    }
    let result = answer.parse::<ChatSignInResultMessage>();
    let signed_in = (result.as_ref().and_then(|r| r.sign_in.as_ref()))
        .filter(|sign_in| sign_in.phase == "succeeded")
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
        (Ok(_), Some(sign_in)) => match sign_in.phase.as_str() {
            "waiting" => Some(Signing::Waiting(sign_in)),
            "failed" if signing_out => {
                refused = Some((sign_in.message).unwrap_or_else(|| "The sign-out failed.".into()));
                None
            }
            "cancelled" if signing_out => None,
            "failed" => Some(Signing::Failed(
                (sign_in.message).unwrap_or_else(|| "The sign-in failed.".into()),
            )),
            "cancelled" => Some(Signing::Failed(
                (sign_in.message).unwrap_or_else(|| "The sign-in was cancelled.".into()),
            )),
            _ => None,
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
    }
    if let Some(why) = refused {
        (accounts(state).failed).insert(harness.clone(), format!("Sign out failed: {why}"));
    }
    accounts(state).changed();
    match shell {
        Some(command) if held_shell::held(state, &harness.shell()).is_none() => {
            open_shell(state, &harness, command, tx)
        }
        Some(_) => {}
        None => held_shell::close(state, |owner| *owner == harness.shell(), tx),
    }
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
    held_shell::open(state, harness.shell(), spawn, tx);
}

/// The line the sign-in shell types: the command with its environment, each word quoted for a
/// POSIX shell.
fn typed(command: &[String], env: Option<&std::collections::BTreeMap<String, String>>) -> String {
    let assignments =
        (env.into_iter().flatten()).map(|(name, value)| format!("{name}={}", quoted(value)));
    let words = command.iter().map(|word| quoted(word));
    assignments.chain(words).collect::<Vec<_>>().join(" ")
}

fn quoted(word: &str) -> String {
    let plain = !word.is_empty()
        && (word.chars()).all(|c| c.is_ascii_alphanumeric() || "_-./:@%+=,".contains(c));
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

/// How the app answers a sign-in that waits.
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
    let answered = harness.clone();
    state.ask_as(
        message.request_id.clone(),
        &message,
        move |state: &mut State, answer: Answer, tx: &mut Tx| signed(state, answered, answer, tx),
        tx,
    );
}

/// The sign-in shell of `harness` ran its command: its exit answers the sign-in.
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
}

/// Cancels the sign-in of `harness` and ends its shell; the setup shows the harness as it was.
pub(crate) fn cancel(state: &mut State, harness: &Harness, tx: &mut Tx) {
    answer(state, harness, Reply::Cancel, tx);
    accounts(state).end_sign_in(harness);
    accounts(state).changed();
    held_shell::close(state, |owner| *owner == harness.shell(), tx);
}
