//! What the window knows of the accounts of chat harnesses' providers, from the daemon's last
//! answers: the providers each machine's harness lists, and the setup running for each
//! provider. The model picker and Settings → Agents draw each provider's setup from it.

use std::collections::{HashMap, HashSet};

use attn_protocol::{
    ChatInstallMessage, ChatInstallResultMessage, ChatProvider, ChatProvidersMessage,
    ChatProvidersResultMessage, ChatRemoveMessage, ChatSignIn, ChatSignInAnswerMessage,
    ChatSignInMessage, ChatSignInResultMessage, ChatSignOutMessage, SpawnSessionMessage,
};
use rune::{TextEdit, Tx};

use crate::State;
use crate::held_shell::{self, Owner};
use crate::requests::Answer;

/// A chat harness on one machine: `host` is empty for the home.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Harness {
    pub(crate) host: String,
    pub(crate) agent: String,
}

/// One provider of a chat harness on one machine.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Provider {
    pub(crate) host: String,
    pub(crate) agent: String,
    pub(crate) id: String,
}

impl Provider {
    pub(crate) fn harness(&self) -> Harness {
        Harness {
            host: self.host.clone(),
            agent: self.agent.clone(),
        }
    }

    pub(crate) fn shell(&self) -> Owner {
        Owner::SignIn {
            host: self.host.clone(),
            agent: self.agent.clone(),
            provider: self.id.clone(),
        }
    }
}

#[derive(Default)]
pub(crate) struct Accounts {
    listed: HashMap<Harness, Vec<ChatProvider>>,
    listing: HashSet<Harness>,
    /// The harnesses whose listing the daemon refused, with how many times their machine's
    /// reach had changed when asked; asked again once it changes again.
    refused: HashMap<Harness, u64>,
    /// The reach of each machine asked for its providers, as last seen, with how many times it
    /// changed since.
    reaches: HashMap<String, (Reach, u64)>,
    signing: HashMap<Provider, Signing>,
    /// The providers whose running sign-in is a sign-out the person runs in a terminal.
    signing_out: HashSet<Provider>,
    /// The sign-ins a model picker outside any chat started: they run until they end or the
    /// person cancels them.
    kept: HashSet<Provider>,
    /// What the person pasted into each provider's sign-in, while it waits on a page.
    pasted: HashMap<Provider, TextEdit>,
    installs: HashMap<Provider, Install>,
    /// The last end row that said each chat's provider signed it out, by session.
    signed_out: HashMap<String, String>,
    /// What failed of each provider's last sign-out or remove, and why, until the next action on
    /// it.
    failed: HashMap<Provider, String>,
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

/// The step a provider's setup stands at; none while the provider is ready or not listed yet.
pub(crate) enum Card<'a> {
    SignedOut,
    Starting,
    /// The sign-in runs `command` in a shell on the provider's machine.
    Shell {
        command: &'a [String],
    },
    /// The sign-in waits on a page the person finishes in their browser, or on what they paste
    /// from it; `refused` says why the daemon refused the last paste.
    Browser {
        url: Option<&'a str>,
        paste: Option<&'a str>,
        refused: Option<&'a str>,
    },
    Checking,
    Failed(&'a str),
    /// The provider's program is not on the machine; `can_install` when attn can download it.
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
    /// The providers `harness` listed last, once it answered.
    pub(crate) fn listed(&self, harness: &Harness) -> Option<&[ChatProvider]> {
        self.listed.get(harness).map(Vec::as_slice)
    }

    /// What the harness of `provider` listed of it.
    pub(crate) fn listed_provider(&self, provider: &Provider) -> Option<&ChatProvider> {
        self.provider(provider)
    }

    /// The providers whose sign-in runs its command in a shell now.
    pub(crate) fn in_shells(&self) -> impl Iterator<Item = &Provider> {
        (self.signing.iter())
            .filter(|(_, signing)| matches!(signing, Signing::Waiting(s) if s.command.is_some()))
            .map(|(provider, _)| provider)
    }

    /// The hashes of the marks of every provider listed.
    pub(crate) fn logos(&self) -> impl Iterator<Item = &str> {
        (self.listed.values().flatten()).filter_map(|p| p.logo.as_deref())
    }

    fn provider(&self, provider: &Provider) -> Option<&ChatProvider> {
        (self.listed.get(&provider.harness())?.iter()).find(|p| p.id == provider.id)
    }

    pub(crate) fn card(&self, provider: &Provider) -> Option<Card<'_>> {
        match (self.signing.get(provider), self.installs.get(provider)) {
            (Some(Signing::Starting), _) => Some(Card::Starting),
            (Some(Signing::Waiting(sign_in)), _) if sign_in.command.is_some() => {
                Some(Card::Shell {
                    command: sign_in.command.as_deref().unwrap_or_default(),
                })
            }
            (Some(Signing::Waiting(sign_in)), _) => Some(Card::Browser {
                url: sign_in.url.as_deref(),
                paste: sign_in.paste.as_deref(),
                refused: sign_in.message.as_deref(),
            }),
            (Some(Signing::Ending(_)), _) => Some(Card::Checking),
            (Some(Signing::Failed(why)), _) => Some(Card::Failed(why)),
            (None, Some(Install::Running { refused })) if !self.updating(provider) => {
                Some(Card::Installing {
                    refused: refused.as_deref(),
                })
            }
            (None, Some(Install::Failed(why))) if !self.updating(provider) => {
                Some(Card::InstallFailed(why))
            }
            (None, _) => {
                let listed = self.provider(provider)?;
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

    /// What failed of the last sign-out or remove of `provider`, and why.
    pub(crate) fn failure(&self, provider: &Provider) -> Option<&str> {
        self.failed.get(provider).map(String::as_str)
    }

    /// Whether the install of `provider` updates a program it runs, which its chats keep using
    /// meanwhile, rather than fetching a missing one.
    pub(crate) fn updating(&self, provider: &Provider) -> bool {
        self.installs.contains_key(provider)
            && self
                .provider(provider)
                .is_some_and(|listed| listed.status != "not_installed")
    }

    /// Whether the sign-in running for `provider` signs it out.
    pub(crate) fn signing_out(&self, provider: &Provider) -> bool {
        self.signing_out.contains(provider)
    }

    /// What `provider` is called, as its harness names it once listed.
    pub(crate) fn name<'a>(&'a self, provider: &'a Provider) -> &'a str {
        self.provider(provider)
            .map_or(provider.id.as_str(), |listed| listed.name.as_str())
    }

    /// What the person pasted into the sign-in of `provider`.
    pub(crate) fn pasted(&self, provider: &Provider) -> TextEdit {
        self.pasted.get(provider).cloned().unwrap_or_default()
    }

    fn end_sign_in(&mut self, provider: &Provider) {
        self.signing.remove(provider);
        self.signing_out.remove(provider);
        self.kept.remove(provider);
        self.pasted.remove(provider);
    }

    /// Takes `provider` as ready once its sign-in succeeded, until the listing read again says
    /// how it stands.
    fn ready(&mut self, provider: &Provider, account: Option<String>) {
        let listed = (self.listed.get_mut(&provider.harness()))
            .and_then(|providers| providers.iter_mut().find(|p| p.id == provider.id));
        if let Some(listed) = listed {
            listed.status = "ready".into();
            listed.account = account.or(listed.account.take());
        }
    }

    fn keep(&mut self, harness: Harness, provider: ChatProvider) {
        let providers = self.listed.entry(harness).or_default();
        match providers.iter_mut().find(|p| p.id == provider.id) {
            Some(listed) => *listed = provider,
            None => providers.push(provider),
        }
    }

    fn changed(&mut self) {
        self.revision += 1;
    }
}

fn accounts(state: &mut State) -> &mut Accounts {
    &mut state.window.accounts
}

/// The provider the chat of `session` asks, on the chat's machine.
pub(crate) fn of_chat(facts: &attn_client::Facts, session: &str) -> Option<Provider> {
    let chat = facts.chats.get(session)?;
    let id = chat.state()?.get("model")?.get("provider")?.as_str()?;
    let session = facts.sessions.iter().find(|s| s.id == session)?;
    Some(Provider {
        host: session.host.clone().unwrap_or_default(),
        agent: session.agent.clone(),
        id: id.to_owned(),
    })
}

/// Whether the chat of `session` waits on its provider's setup before it takes words.
pub(crate) fn waits(state: &State, session: &str) -> bool {
    of_chat(&state.facts, session)
        .is_some_and(|provider| state.window.accounts.card(&provider).is_some())
}

/// The setup's next step for `provider`, as its main button or Return takes it: signing in, or
/// downloading the provider's program.
pub(crate) fn act(state: &mut State, provider: Provider, tx: &mut Tx) {
    match state.window.accounts.card(&provider) {
        Some(Card::SignedOut | Card::Failed(_)) => sign_in(state, provider, tx),
        Some(
            Card::NotInstalled {
                can_install: true, ..
            }
            | Card::InstallFailed(_),
        ) => install(state, provider, tx),
        _ => {}
    }
}

/// Stops what the setup of `provider` runs: its sign-in and shell, or its download.
pub(crate) fn stop(state: &mut State, provider: &Provider, tx: &mut Tx) {
    match state.window.accounts.card(provider) {
        Some(Card::Starting | Card::Shell { .. } | Card::Browser { .. }) => {
            cancel(state, provider, tx)
        }
        Some(Card::Installing { refused: None }) => cancel_install(state, provider.clone(), tx),
        _ => {}
    }
}

/// Whether the app is connected, and how the outpost `host` names is reached: what a refused
/// listing waits to change.
type Reach = (bool, Option<String>);

fn reach(facts: &attn_client::Facts, host: &str) -> Reach {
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

/// Asks the providers of `harness` once at a time; `refresh` reads their accounts again.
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
            let listed = answer.parse::<ChatProvidersResultMessage>();
            accounts(state).listing.remove(&harness);
            let Some(listed) = listed.filter(|l| l.success) else {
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
            accounts
                .listed
                .insert(harness.clone(), listed.providers.unwrap_or_default());
            accounts.changed();
            if refresh {
                crate::settings::discover_models_at(state, &harness.host, &harness.agent, true, tx);
            }
            follow_ready(state, tx);
            crate::chat::set_up_new(state, tx);
        },
        tx,
    );
}

/// Signs `provider` out on its machine, or starts the sign-out the person runs in its sign-in
/// shell; the answer lists the harness's providers as they are after, or says why the home
/// refused, which the provider's row then shows.
pub(crate) fn sign_out(state: &mut State, provider: Provider, tx: &mut Tx) {
    let message = ChatSignOutMessage {
        request_id: state.next_request_id(),
        host: provider.host.clone(),
        agent: provider.agent.clone(),
        provider: provider.id.clone(),
        ..ChatSignOutMessage::new()
    };
    ask_providers(
        state,
        provider,
        "Sign out",
        message.request_id.clone(),
        &message,
        tx,
    );
}

/// Deletes the program of `provider` that attn downloaded onto its machine; the answer lists the
/// harness's providers as they are after, or says why the home refused.
pub(crate) fn remove(state: &mut State, provider: Provider, tx: &mut Tx) {
    let message = ChatRemoveMessage {
        request_id: state.next_request_id(),
        host: provider.host.clone(),
        agent: provider.agent.clone(),
        provider: provider.id.clone(),
        ..ChatRemoveMessage::new()
    };
    ask_providers(
        state,
        provider,
        "Remove",
        message.request_id.clone(),
        &message,
        tx,
    );
}

/// Asks `message` of the home for `provider`, which answers the providers of its harness: a
/// refusal says on the provider's row that `action` failed, and a sign-out to run in a terminal
/// runs in the provider's sign-in shell.
fn ask_providers(
    state: &mut State,
    provider: Provider,
    action: &'static str,
    request: String,
    message: &impl serde::Serialize,
    tx: &mut Tx,
) {
    if accounts(state).failed.remove(&provider).is_some() {
        accounts(state).changed();
    }
    state.ask_as(
        request,
        message,
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            let accounts = accounts(state);
            match answer.parse::<ChatProvidersResultMessage>() {
                Some(listed) if listed.success => {
                    (accounts.listed)
                        .insert(provider.harness(), listed.providers.unwrap_or_default());
                    if let Some(sign_out) = listed.sign_out {
                        accounts.end_sign_in(&provider);
                        accounts.signing_out.insert(provider.clone());
                        accounts.changed();
                        wait_in_shell(state, provider, sign_out, tx);
                        return;
                    }
                }
                _ => {
                    let why = answer.outcome().err().unwrap_or_default();
                    accounts
                        .failed
                        .insert(provider, format!("{action} failed: {why}"));
                }
            }
            accounts.changed();
        },
        tx,
    );
}

/// The sign-in or sign-out of `provider` waits on `sign_in`'s command, which its sign-in shell
/// runs.
fn wait_in_shell(state: &mut State, provider: Provider, sign_in: ChatSignIn, tx: &mut Tx) {
    let command = (sign_in.command.as_ref()).map(|command| typed(command, sign_in.env.as_ref()));
    (accounts(state).signing).insert(provider.clone(), Signing::Waiting(sign_in));
    accounts(state).changed();
    if let Some(command) = command
        && held_shell::held(state, &provider.shell()).is_none()
    {
        open_shell(state, &provider, command, tx);
    }
}

/// Downloads the program of `provider` onto its machine; the answer comes once the install
/// ended, with the provider as it is after.
pub(crate) fn install(state: &mut State, provider: Provider, tx: &mut Tx) {
    let message = ChatInstallMessage {
        request_id: state.next_request_id(),
        host: provider.host.clone(),
        agent: provider.agent.clone(),
        provider: provider.id.clone(),
        ..ChatInstallMessage::new()
    };
    let running = Install::Running { refused: None };
    accounts(state).failed.remove(&provider);
    accounts(state).installs.insert(provider.clone(), running);
    accounts(state).changed();
    state.ask_as(
        message.request_id.clone(),
        &message,
        move |state: &mut State, answer: Answer, _tx: &mut Tx| {
            let result = answer.parse::<ChatInstallResultMessage>();
            let accounts = accounts(state);
            if let Some(listed) = result.as_ref().and_then(|r| r.provider.clone()) {
                accounts.keep(provider.harness(), listed);
            }
            let ended = match (answer.outcome(), result.and_then(|r| r.install)) {
                (Err(why), _) => Some(why),
                (Ok(_), Some(install)) if install.phase == "failed" => {
                    Some((install.message).unwrap_or_else(|| "The download failed.".into()))
                }
                (Ok(_), _) => None,
            };
            let updating = accounts.updating(&provider);
            accounts.installs.remove(&provider);
            match ended {
                Some(why) if updating => {
                    accounts
                        .failed
                        .insert(provider, format!("Update failed: {why}"));
                }
                Some(why) => {
                    accounts.installs.insert(provider, Install::Failed(why));
                }
                None => {}
            }
            accounts.changed();
        },
        tx,
    );
}

/// Asks the home to cancel the install of `provider`, which ends once the install answers; a
/// refused cancel says why on the card.
pub(crate) fn cancel_install(state: &mut State, provider: Provider, tx: &mut Tx) {
    let message = ChatInstallMessage {
        request_id: state.next_request_id(),
        host: provider.host.clone(),
        agent: provider.agent.clone(),
        provider: provider.id.clone(),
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
            if let Some(Install::Running { refused }) = accounts(state).installs.get_mut(&provider)
            {
                *refused = Some(why);
                accounts(state).changed();
            }
        },
        tx,
    );
}

/// Lists, once, the providers of each chat shown; lists again those whose chat a sign-out
/// ended; ends the sign-in shells of providers that read ready.
pub(crate) fn follow(state: &mut State, shown: &[String], tx: &mut Tx) {
    forget_refusals(state);
    for session in shown {
        let Some(provider) = of_chat(&state.facts, session) else {
            continue;
        };
        let harness = provider.harness();
        if !state.window.accounts.listed.contains_key(&harness) {
            list(state, harness.clone(), false, tx);
        }
        let ended = signed_out_row(state, session, &provider.id);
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
                list(state, harness, true, tx);
            }
            None if known.is_some() => {
                accounts(state).signed_out.remove(session.as_str());
                accounts(state).changed();
            }
            _ => {}
        }
        let left = matches!(state.window.accounts.card(&provider), Some(Card::SignedOut))
            && held_shell::held(state, &provider.shell()).is_some();
        if left {
            let shell = provider.shell();
            held_shell::close(state, |owner| *owner == shell, tx);
        }
    }
    follow_ready(state, tx);
    end_unasked(state, tx);
}

/// A sign-in that neither a chat on the window's desktops nor the model picker's setup asks for
/// any more, as when its tile closed, ends while Settings → Agents does not show it: a waiting
/// flow holds the provider's sign-in server until it is cancelled. A sign-in a picker outside
/// any chat started runs on.
pub(crate) fn end_unasked(state: &mut State, tx: &mut Tx) {
    if state.facts.connection != attn_client::Connection::Connected
        || crate::settings::accounts::open(state)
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
        .chain(crate::settings::route::setup_shown(state).map(|(_, provider)| provider.harness()))
        .collect();
    let unasked: Vec<Provider> = (state.window.accounts.signing.iter())
        .filter(|(provider, signing)| {
            !matches!(signing, Signing::Starting | Signing::Ending(_))
                && !asked.contains(&provider.harness())
                && !state.window.accounts.kept.contains(*provider)
        })
        .map(|(provider, _)| provider.clone())
        .collect();
    for provider in unasked {
        cancel(state, &provider, tx);
    }
}

/// The chat's last row, when it is an end row that says `provider` signed the chat out.
fn signed_out_row(state: &State, session: &str, provider: &str) -> Option<String> {
    let row = state.facts.chats.get(session)?.rows().next_back()?;
    let value = row.value();
    (row.kind() == Some(attn_client::RowKind::End)
        && value.get("reason").and_then(|r| r.as_str()) == Some("signed_out")
        && value
            .get("provider")
            .and_then(|p| p.as_str())
            .is_none_or(|p| p == provider))
    .then(|| row.id().to_owned())
}

fn follow_ready(state: &mut State, tx: &mut Tx) {
    let accounts = &state.window.accounts;
    let ready: Vec<Provider> = (accounts.listed.iter())
        .flat_map(|(harness, providers)| {
            (providers.iter())
                .filter(|p| p.status == "ready")
                .map(|p| Provider {
                    host: harness.host.clone(),
                    agent: harness.agent.clone(),
                    id: p.id.clone(),
                })
        })
        .filter(|provider| !accounts.signing_out(provider))
        .collect();
    held_shell::close(
        state,
        |owner| ready.iter().any(|provider| provider.shell() == *owner),
        tx,
    );
}

/// Starts signing in to `provider`, or picks up the sign-in already running for it.
pub(crate) fn sign_in(state: &mut State, provider: Provider, tx: &mut Tx) {
    accounts(state).end_sign_in(&provider);
    accounts(state).failed.remove(&provider);
    accounts(state)
        .signing
        .insert(provider.clone(), Signing::Starting);
    if crate::settings::route::setup_outside_chat(state).as_ref() == Some(&provider) {
        accounts(state).kept.insert(provider.clone());
    }
    accounts(state).changed();
    let message = ChatSignInMessage {
        request_id: state.next_request_id(),
        host: provider.host.clone(),
        agent: provider.agent.clone(),
        provider: provider.id.clone(),
        ..ChatSignInMessage::new()
    };
    state.ask_as(
        message.request_id.clone(),
        &message,
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            signed(state, provider.clone(), answer, tx);
            started(state, &provider, tx);
        },
        tx,
    );
}

/// A sign-in that started without a command waits for its end: its page opens in the
/// person's browser, and the answer comes once the page calls back or the sign-in ends.
fn started(state: &mut State, provider: &Provider, tx: &mut Tx) {
    let url = match state.window.accounts.signing.get(provider) {
        Some(Signing::Waiting(sign_in)) if sign_in.command.is_none() => sign_in.url.clone(),
        Some(Signing::Ending(_)) => None,
        _ => return,
    };
    if let Some(url) = url {
        open_page(state, &url, tx);
        paste_field(state, provider).focused = true;
    }
    answer(state, provider, Reply::Wait, tx);
}

fn open_page(state: &mut State, url: &str, tx: &mut Tx) {
    if let Err(why) = tx.open_url(url) {
        state
            .window
            .notify(format!("Could not open the sign-in page: {why}"), tx);
    }
}

fn page(state: &State, provider: &Provider) -> Option<String> {
    match state.window.accounts.signing.get(provider) {
        Some(Signing::Waiting(sign_in)) => sign_in.url.clone(),
        _ => None,
    }
}

/// Opens the sign-in page of `provider` in the person's browser again.
pub(crate) fn open_again(state: &mut State, provider: Provider, tx: &mut Tx) {
    if let Some(url) = page(state, &provider) {
        open_page(state, &url, tx);
    }
}

/// Copies the address of the sign-in page of `provider`, to open it in a browser elsewhere.
pub(crate) fn copy_link(state: &mut State, provider: Provider, tx: &mut Tx) {
    if let Some(url) = page(state, &provider) {
        tx.copy(url);
    }
}

/// The field the person pastes the page's code or address into, for the sign-in of
/// `provider`.
pub(crate) fn paste_field<'a>(state: &'a mut State, provider: &Provider) -> &'a mut TextEdit {
    let accounts = accounts(state);
    accounts.changed();
    accounts.pasted.entry(provider.clone()).or_default()
}

/// Answers the sign-in of `provider` with what the person pasted; a refusal brings the field
/// back with why.
pub(crate) fn send_pasted(state: &mut State, provider: Provider, tx: &mut Tx) {
    let pasted = state
        .window
        .accounts
        .pasted(&provider)
        .text
        .trim()
        .to_owned();
    if pasted.is_empty() {
        return;
    }
    let Some(Signing::Waiting(sign_in)) = accounts(state).signing.remove(&provider) else {
        return;
    };
    let checking = Signing::Ending(sign_in);
    accounts(state).signing.insert(provider.clone(), checking);
    accounts(state).changed();
    answer(state, &provider, Reply::Pasted(pasted), tx);
}

/// What the sign-in of `provider` stands at, as the daemon answered.
fn signed(state: &mut State, provider: Provider, answer: Answer, tx: &mut Tx) {
    if !state.window.accounts.signing.contains_key(&provider) {
        return;
    }
    let result = answer.parse::<ChatSignInResultMessage>();
    let signed_in = (result.as_ref().and_then(|r| r.sign_in.as_ref()))
        .filter(|sign_in| sign_in.phase == "succeeded")
        .map(|sign_in| sign_in.message.clone());
    let signing_out = state.window.accounts.signing_out(&provider);
    let mut refused = None;
    let next = match (answer.outcome(), result.and_then(|r| r.sign_in)) {
        (Err(why), _) if signing_out => {
            refused = Some(why);
            None
        }
        (Err(why), _) => Some(Signing::Failed(why)),
        (Ok(_), None) => None,
        (Ok(_), Some(sign_in)) => match sign_in.phase.as_str() {
            "starting" | "waiting" => Some(Signing::Waiting(sign_in)),
            "verifying" => Some(Signing::Ending(sign_in)),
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
            accounts(state).signing.insert(provider.clone(), next);
        }
        None => {
            accounts(state).end_sign_in(&provider);
            list(state, provider.harness(), true, tx);
        }
    }
    if let Some(account) = signed_in {
        accounts(state).ready(&provider, account);
    }
    if let Some(why) = refused {
        (accounts(state).failed).insert(provider.clone(), format!("Sign out failed: {why}"));
    }
    accounts(state).changed();
    match shell {
        Some(command) if held_shell::held(state, &provider.shell()).is_none() => {
            open_shell(state, &provider, command, tx)
        }
        Some(_) => {}
        None => held_shell::close(state, |owner| *owner == provider.shell(), tx),
    }
}

fn open_shell(state: &mut State, provider: &Provider, command: String, tx: &mut Tx) {
    let spawn = SpawnSessionMessage {
        id: uuid::Uuid::new_v4().to_string(),
        agent: "shell".into(),
        host: Some(provider.host.clone()).filter(|host| !host.is_empty()),
        cwd: "~".into(),
        typed: Some(command),
        cols: 80,
        rows: 24,
        profile_id: state.facts.profiles.selected.clone(),
        ..SpawnSessionMessage::new()
    };
    held_shell::open(state, provider.shell(), spawn, tx);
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
    /// Only waits for its end, as for a page that calls back.
    Wait,
    Exited(bool),
    Pasted(String),
    Cancel,
}

fn answer(state: &mut State, provider: &Provider, reply: Reply, tx: &mut Tx) {
    let flow = match state.window.accounts.signing.get(provider) {
        Some(Signing::Waiting(sign_in) | Signing::Ending(sign_in)) => sign_in.flow.clone(),
        _ => return,
    };
    let pasting = matches!(reply, Reply::Pasted(_));
    let (exited, pasted, cancel) = match reply {
        Reply::Wait => (None, None, None),
        Reply::Exited(exited) => (Some(exited), None, None),
        Reply::Pasted(pasted) => (None, Some(pasted), None),
        Reply::Cancel => (None, None, Some(true)),
    };
    let message = ChatSignInAnswerMessage {
        request_id: state.next_request_id(),
        host: provider.host.clone(),
        agent: provider.agent.clone(),
        provider: provider.id.clone(),
        flow,
        exited,
        pasted,
        cancel,
        ..ChatSignInAnswerMessage::new()
    };
    let answered = provider.clone();
    state.ask_as(
        message.request_id.clone(),
        &message,
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            signed(state, answered.clone(), answer, tx);
            let refused = matches!(
                state.window.accounts.signing.get(&answered),
                Some(Signing::Waiting(_))
            );
            if pasting && refused {
                let mut emptied = TextEdit::default();
                emptied.focused = true;
                *paste_field(state, &answered) = emptied;
            }
        },
        tx,
    );
}

/// The sign-in shell of `provider` ran its command: its exit answers the sign-in.
pub(crate) fn shell_exited(state: &mut State, provider: Provider, exit: Option<i32>, tx: &mut Tx) {
    let Some(Signing::Waiting(sign_in)) = accounts(state).signing.remove(&provider) else {
        return;
    };
    accounts(state)
        .signing
        .insert(provider.clone(), Signing::Ending(sign_in));
    accounts(state).changed();
    answer(state, &provider, Reply::Exited(exit == Some(0)), tx);
    held_shell::close(state, |owner| *owner == provider.shell(), tx);
}

/// Cancels the sign-in of `provider` and ends its shell; the setup shows the provider as it was.
pub(crate) fn cancel(state: &mut State, provider: &Provider, tx: &mut Tx) {
    answer(state, provider, Reply::Cancel, tx);
    accounts(state).end_sign_in(provider);
    accounts(state).changed();
    held_shell::close(state, |owner| *owner == provider.shell(), tx);
}
