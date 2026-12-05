//! What the window knows of the accounts of chat harnesses' providers, from the daemon's last
//! answers: the providers each machine's harness lists, and the sign-in running for each
//! provider. A chat's dock and Settings → Agents draw their sign-in cards from it.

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
    /// What the person pasted into each provider's sign-in, while it waits on a page.
    pasted: HashMap<Provider, TextEdit>,
    /// The chat whose dock started each sign-in, by session: the one whose composer takes the
    /// keyboard back once it succeeds.
    started_in: HashMap<Provider, String>,
    /// The provider each chat's model picker asked to sign in to, by session: its card stands in
    /// that chat's dock in place of the chat's own provider's until it is ready.
    asked_in: HashMap<String, Provider>,
    installs: HashMap<Provider, Install>,
    /// The last end row that said each chat's provider signed it out, by session.
    signed_out: HashMap<String, String>,
    /// Counts each change to what the cards show.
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

/// What a provider's card shows; none while the provider is ready or not listed yet.
pub(crate) enum Card<'a> {
    SignedOut,
    Starting,
    Shell,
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

    fn provider(&self, provider: &Provider) -> Option<&ChatProvider> {
        (self.listed.get(&provider.harness())?.iter()).find(|p| p.id == provider.id)
    }

    pub(crate) fn card(&self, provider: &Provider) -> Option<Card<'_>> {
        match (self.signing.get(provider), self.installs.get(provider)) {
            (Some(Signing::Starting), _) => Some(Card::Starting),
            (Some(Signing::Waiting(sign_in)), _) if sign_in.command.is_some() => Some(Card::Shell),
            (Some(Signing::Waiting(sign_in)), _) => Some(Card::Browser {
                url: sign_in.url.as_deref(),
                paste: sign_in.paste.as_deref(),
                refused: sign_in.message.as_deref(),
            }),
            (Some(Signing::Ending(_)), _) => Some(Card::Checking),
            (Some(Signing::Failed(why)), _) => Some(Card::Failed(why)),
            (None, Some(Install::Running { refused })) => Some(Card::Installing {
                refused: refused.as_deref(),
            }),
            (None, Some(Install::Failed(why))) => Some(Card::InstallFailed(why)),
            (None, None) => {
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

    /// What `provider` is called, as its harness names it once listed.
    /// The provider the model picker of the chat of `session` asked to sign in to.
    pub(crate) fn asked(&self, session: &str) -> Option<&Provider> {
        self.asked_in.get(session)
    }

    pub(crate) fn name<'a>(&'a self, provider: &'a Provider) -> &'a str {
        self.provider(provider)
            .map_or(provider.id.as_str(), |listed| listed.name.as_str())
    }

    /// Whether `provider` can be removed from its machine: attn installed its program.
    pub(crate) fn can_remove(&self, provider: &Provider) -> bool {
        self.provider(provider)
            .is_some_and(|listed| listed.can_remove == Some(true))
    }

    /// What the person pasted into the sign-in of `provider`.
    pub(crate) fn pasted(&self, provider: &Provider) -> TextEdit {
        self.pasted.get(provider).cloned().unwrap_or_default()
    }

    fn end_sign_in(&mut self, provider: &Provider) {
        self.signing.remove(provider);
        self.pasted.remove(provider);
        self.started_in.remove(provider);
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

    /// Whether the chat's last run ended because its provider signed it out.
    pub(crate) fn signed_out_mid_chat(&self, session: &str) -> bool {
        self.signed_out.contains_key(session)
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

/// The provider whose card the dock of the chat of `session` stands for: the one its model
/// picker asked to sign in to while that has a card, else the chat's own.
pub(crate) fn in_dock(
    facts: &attn_client::Facts,
    accounts: &Accounts,
    session: &str,
) -> Option<Provider> {
    (accounts.asked_in.get(session))
        .filter(|asked| accounts.card(asked).is_some())
        .cloned()
        .or_else(|| of_chat(facts, session))
}

/// Whether the chat of `session` waits on its provider's account before it takes words.
pub(crate) fn waits(state: &State, session: &str) -> bool {
    in_dock(&state.facts, &state.window.accounts, session)
        .is_some_and(|provider| state.window.accounts.card(&provider).is_some())
}

/// Shows the card of `provider` in the dock of the chat of `session`, as its model picker asked,
/// and presses its main button.
pub(crate) fn ask_in_chat(state: &mut State, session: &str, provider: Provider, tx: &mut Tx) {
    accounts(state)
        .asked_in
        .insert(session.to_owned(), provider);
    accounts(state).changed();
    press_main(state, session, tx);
}

/// The dock of the chat of `session` stands for its own provider again: the person picked a
/// model, or left the card the model picker asked for.
pub(crate) fn dock_own_provider(state: &mut State, session: &str) {
    if accounts(state).asked_in.remove(session).is_some() {
        accounts(state).changed();
    }
}

/// Return in the composer of a chat that waits on its provider presses the card's main button.
pub(crate) fn press_main(state: &mut State, session: &str, tx: &mut Tx) {
    let Some(provider) = in_dock(&state.facts, &state.window.accounts, session) else {
        return;
    };
    match state.window.accounts.card(&provider) {
        Some(Card::SignedOut | Card::Failed(_)) => {
            sign_in_from(state, provider, Some(session.to_owned()), tx)
        }
        Some(
            Card::NotInstalled {
                can_install: true, ..
            }
            | Card::InstallFailed(_),
        ) => install(state, provider, tx),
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
        },
        tx,
    );
}

/// Signs `provider` out on its machine; the answer lists the harness's providers as they are
/// after.
pub(crate) fn sign_out(state: &mut State, provider: Provider, tx: &mut Tx) {
    let message = ChatSignOutMessage {
        request_id: state.next_request_id(),
        host: provider.host.clone(),
        agent: provider.agent.clone(),
        provider: provider.id.clone(),
        ..ChatSignOutMessage::new()
    };
    let failed = format!("Could not sign out of {}", accounts(state).name(&provider));
    ask_listed(
        state,
        provider.harness(),
        (message.request_id.clone(), &message),
        failed,
        tx,
    );
}

/// Removes the program of `provider` that attn installed on its machine; the answer lists the
/// harness's providers as they are after.
pub(crate) fn remove(state: &mut State, provider: Provider, tx: &mut Tx) {
    let message = ChatRemoveMessage {
        request_id: state.next_request_id(),
        host: provider.host.clone(),
        agent: provider.agent.clone(),
        provider: provider.id.clone(),
        ..ChatRemoveMessage::new()
    };
    let failed = format!("Could not remove {}", accounts(state).name(&provider));
    ask_listed(
        state,
        provider.harness(),
        (message.request_id.clone(), &message),
        failed,
        tx,
    );
}

/// Sends `message`, whose answer lists the providers of `harness` as they are after it, or
/// tells the person `failed` and why.
fn ask_listed(
    state: &mut State,
    harness: Harness,
    (request_id, message): (String, &impl serde::Serialize),
    failed: String,
    tx: &mut Tx,
) {
    state.ask_as(
        request_id,
        message,
        move |state: &mut State, answer: Answer, tx: &mut Tx| match answer
            .parse::<ChatProvidersResultMessage>()
        {
            Some(listed) if listed.success => {
                let accounts = accounts(state);
                (accounts.listed).insert(harness, listed.providers.unwrap_or_default());
                accounts.changed();
            }
            _ => {
                let why = answer.outcome().err().unwrap_or_default();
                state.window.notify(format!("{failed}: {why}"), tx);
            }
        },
        tx,
    );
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
            match ended {
                Some(why) => accounts.installs.insert(provider, Install::Failed(why)),
                None => accounts.installs.remove(&provider),
            };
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
    let known = &state.window.accounts;
    let answered: Vec<String> = (known.asked_in.iter())
        .filter(|(_, asked)| known.card(asked).is_none())
        .map(|(session, _)| session.clone())
        .collect();
    for session in answered {
        dock_own_provider(state, &session);
    }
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

/// A sign-in that no chat on the window's desktops asks for any more, as when its tile closed,
/// ends while Settings → Agents does not show it: a waiting flow holds the provider's sign-in server until it is cancelled.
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
        .collect();
    let unasked: Vec<Provider> = (state.window.accounts.signing.iter())
        .filter(|(provider, signing)| {
            !matches!(signing, Signing::Starting | Signing::Ending(_))
                && !asked.contains(&provider.harness())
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
    let ready: Vec<Provider> = (state.window.accounts.listed.iter())
        .flat_map(|(harness, providers)| {
            (providers.iter())
                .filter(|p| p.status == "ready")
                .map(|p| Provider {
                    host: harness.host.clone(),
                    agent: harness.agent.clone(),
                    id: p.id.clone(),
                })
        })
        .collect();
    held_shell::close(
        state,
        |owner| ready.iter().any(|provider| provider.shell() == *owner),
        tx,
    );
}

/// Starts signing in to `provider`, or picks up the sign-in already running for it.
pub(crate) fn sign_in(state: &mut State, provider: Provider, tx: &mut Tx) {
    sign_in_from(state, provider, None, tx);
}

/// Hands the keyboard to the chat whose dock started the sign-in of `provider`, while it is
/// with the sign-in.
fn keep_keyboard(state: &State, provider: &Provider, tx: &mut Tx) {
    if let Some(session) = state.window.accounts.started_in.get(provider) {
        crate::chat::hand_keyboard_to_chat(state, provider, session, tx);
    }
}

/// `sign_in`, started from the dock of the chat of `session`, when one.
pub(crate) fn sign_in_from(
    state: &mut State,
    provider: Provider,
    session: Option<String>,
    tx: &mut Tx,
) {
    accounts(state).end_sign_in(&provider);
    if let Some(session) = session {
        (accounts(state).started_in).insert(provider.clone(), session);
    }
    accounts(state)
        .signing
        .insert(provider.clone(), Signing::Starting);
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
/// What the person pasted changed, so the cards show it.
pub(crate) fn paste_changed(state: &mut State) {
    accounts(state).changed();
}

pub(crate) fn paste_field<'a>(state: &'a mut State, provider: &Provider) -> &'a mut TextEdit {
    accounts(state).pasted.entry(provider.clone()).or_default()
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
    keep_keyboard(state, &provider, tx);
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
    let started_in = state.window.accounts.started_in.get(&provider).cloned();
    let result = answer.parse::<ChatSignInResultMessage>();
    let signed_in = (result.as_ref().and_then(|r| r.sign_in.as_ref()))
        .filter(|sign_in| sign_in.phase == "succeeded")
        .map(|sign_in| sign_in.message.clone());
    let next = match (answer.outcome(), result.and_then(|r| r.sign_in)) {
        (Err(why), _) => Some(Signing::Failed(why)),
        (Ok(_), None) => None,
        (Ok(_), Some(sign_in)) => match sign_in.phase.as_str() {
            "starting" | "waiting" => Some(Signing::Waiting(sign_in)),
            "verifying" => Some(Signing::Ending(sign_in)),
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
        if let Some(session) = started_in {
            crate::chat::hand_keyboard_to_chat(state, &provider, &session, tx);
        }
        let asked: Vec<String> = (state.window.accounts.asked_in.iter())
            .filter(|(_, asked)| **asked == provider)
            .map(|(session, _)| session.clone())
            .collect();
        for session in asked {
            accounts(state).asked_in.remove(&session);
            crate::chat::offer_models_of(state, &session, &provider.id, tx);
        }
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
    keep_keyboard(state, &provider, tx);
    accounts(state)
        .signing
        .insert(provider.clone(), Signing::Ending(sign_in));
    accounts(state).changed();
    answer(state, &provider, Reply::Exited(exit == Some(0)), tx);
    held_shell::close(state, |owner| *owner == provider.shell(), tx);
}

/// Cancels the sign-in of `provider` and ends its shell; the card shows the provider as it was.
pub(crate) fn cancel(state: &mut State, provider: &Provider, tx: &mut Tx) {
    answer(state, provider, Reply::Cancel, tx);
    accounts(state).end_sign_in(provider);
    accounts(state).changed();
    held_shell::close(state, |owner| *owner == provider.shell(), tx);
}
