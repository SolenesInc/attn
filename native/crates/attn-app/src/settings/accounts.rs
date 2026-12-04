//! Settings → Agents' chat accounts: a row per machine and provider of each chat harness, with
//! its account and Sign in or Sign out, and the provider's sign-in card under its row while it
//! signs in.

use attn_ui::Tokens;
use attn_ui::blocks::{Block, Section, SettingRow, Stack};
use attn_ui::system::{Button, Look, Size, Type, words};
use rune::{El, Tx};

use crate::State;
use crate::accounts::{self, Card, Harness, Provider};
use crate::chat::{Place, Signs};

/// Whether Settings shows the chat accounts now.
pub(crate) fn open(state: &State) -> bool {
    super::is_open(state) && state.window.settings.section == super::Section::Agents
}

/// The chat harnesses on each machine the home reaches: the home's first, then each reachable
/// outpost's.
fn harnesses(state: &State) -> Vec<Harness> {
    let machines = std::iter::once(String::new()).chain(
        (state.facts.outposts.iter())
            .filter(|outpost| outpost.reach == "reachable")
            .map(|outpost| outpost.id.clone()),
    );
    let chats: Vec<&str> = (state.facts.harnesses.iter())
        .filter(|harness| harness.chat && harness.offered)
        .map(|harness| harness.id.as_str())
        .collect();
    machines
        .flat_map(|host| {
            chats.iter().map(move |agent| Harness {
                host: host.clone(),
                agent: (*agent).to_owned(),
            })
        })
        .collect()
}

/// Lists, once, the providers of each chat harness on each machine while the page shows them.
pub(super) fn follow(state: &mut State, tx: &mut Tx) {
    if !open(state) {
        return;
    }
    accounts::forget_refusals(state);
    for harness in harnesses(state) {
        if state.window.accounts.listed(&harness).is_none() {
            accounts::list(state, harness, false, tx);
        }
    }
}

fn providers(state: &State) -> Vec<Provider> {
    (harnesses(state).into_iter())
        .flat_map(|harness| {
            let ids: Vec<String> = (state.window.accounts.listed(&harness))
                .unwrap_or_default()
                .iter()
                .map(|p| p.id.clone())
                .collect();
            ids.into_iter().map(move |id| Provider {
                host: harness.host.clone(),
                agent: harness.agent.clone(),
                id,
            })
        })
        .collect()
}

fn row_key(provider: &Provider) -> String {
    let host = if provider.host.is_empty() {
        "home"
    } else {
        provider.host.as_str()
    };
    format!(
        "settings.accounts.{host}.{}.{}",
        provider.agent, provider.id
    )
}

fn card_key(provider: &Provider) -> String {
    format!("{}.card", row_key(provider))
}

/// Whether the row of `provider` draws its card: while a sign-in or an install runs or failed.
fn draws_card(state: &State, provider: &Provider) -> bool {
    !matches!(
        state.window.accounts.card(provider),
        None | Some(Card::SignedOut | Card::NotInstalled { .. })
    )
}

/// The cards the page shows now, by their keys.
pub(crate) fn cards_shown(state: &State) -> Vec<(String, Provider)> {
    if !open(state) {
        return Vec::new();
    }
    (providers(state).into_iter())
        .filter(|provider| draws_card(state, provider))
        .map(|provider| (card_key(&provider), provider))
        .collect()
}

type Run = fn(&mut State, Provider, &mut Tx);

/// What the row of `provider` says of its account, and the actions it offers.
fn status(
    state: &State,
    provider: &Provider,
) -> (String, Vec<(&'static str, Look, &'static str, Run)>) {
    let accounts = &state.window.accounts;
    let listed = (accounts.listed(&provider.harness()))
        .and_then(|providers| providers.iter().find(|p| p.id == provider.id));
    let remove = (accounts.can_remove(provider)).then_some((
        "Remove",
        Look::Plain,
        "remove",
        accounts::remove as Run,
    ));
    match (accounts.card(provider), listed.map(|p| p.status.as_str())) {
        (Some(Card::Installing { .. } | Card::InstallFailed(_)), _) => {
            ("Installing".to_owned(), Vec::new())
        }
        _ if draws_card(state, provider) => ("Signing in".to_owned(), Vec::new()),
        (_, Some("ready")) => (
            listed
                .and_then(|p| p.account.clone())
                .unwrap_or_else(|| "Signed in".to_owned()),
            std::iter::once((
                "Sign out",
                Look::Plain,
                "sign_out",
                accounts::sign_out as Run,
            ))
            .chain(remove)
            .collect(),
        ),
        (_, Some("signed_out")) => (
            "Not signed in".to_owned(),
            std::iter::once((
                "Sign in",
                Look::Primary,
                "sign_in",
                accounts::sign_in as Run,
            ))
            .chain(remove)
            .collect(),
        ),
        (_, Some("not_installed")) => (
            "Not installed".to_owned(),
            (listed.and_then(|p| p.can_install) == Some(true))
                .then_some((
                    "Download",
                    Look::Primary,
                    "install",
                    accounts::install as Run,
                ))
                .into_iter()
                .collect(),
        ),
        _ => (
            listed
                .and_then(|p| p.message.clone())
                .unwrap_or_else(|| "Not available".to_owned()),
            Vec::new(),
        ),
    }
}

fn row(state: &State, provider: &Provider, signs: &Signs, t: &Tokens) -> Block {
    let key = row_key(provider);
    let (said, actions) = status(state, provider);
    let control = actions.into_iter().fold(
        attn_ui::blocks::Inline::loose(),
        |buttons, (label, look, name, run)| {
            let pressed = provider.clone();
            buttons.child(
                El::from(
                    Button::new(label)
                        .look(look)
                        .size(Size::Compact)
                        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                            run(state, pressed.clone(), tx)
                        })
                        .build(t),
                )
                .key(format!("{key}.{name}")),
            )
        },
    );
    let place = Place {
        key: card_key(provider),
        chat: None,
        asked: false,
        mid_chat: false,
        back_to: "back to Settings",
    };
    let under = Stack::tight()
        .w_full()
        .child(
            words(said.clone(), Type::Small, t.text_secondary)
                .key(format!("{key}.status"))
                .label(said)
                .wrap(),
        )
        .children(
            draws_card(state, provider)
                .then(|| crate::chat::provider_card(&place, provider, &state.facts, signs, t))
                .flatten(),
        );
    let name = state.window.accounts.name(provider).to_owned();
    SettingRow::new(key, name, "", control)
        .note(Some(under))
        .build(t)
}

/// A section per machine whose chat harnesses list providers, with a row per provider.
pub(super) fn page(state: &State, scale: f32, t: &Tokens) -> Vec<Block> {
    let colors = crate::color_scheme(&state.facts.settings)
        .colors(t.dark)
        .terminal;
    let signs = Signs {
        accounts: &state.window.accounts,
        shells: &state.window.shells,
        terminals: &state.terminals,
        colors: &colors,
        back: crate::chat::back_chord(state),
        draws_shell: true,
        scale,
    };
    let machines = crate::machine::Machines::of(&state.facts);
    let mut sections: Vec<(String, Vec<Provider>)> = Vec::new();
    for provider in providers(state) {
        match sections.last_mut() {
            Some((host, rows)) if *host == provider.host => rows.push(provider),
            _ => sections.push((provider.host.clone(), vec![provider])),
        }
    }
    (sections.into_iter())
        .map(|(host, rows)| {
            let host_key = if host.is_empty() {
                "home"
            } else {
                host.as_str()
            };
            let title = format!(
                "Chat accounts on {}",
                machines.name(Some(host.as_str()).filter(|h| !h.is_empty()))
            );
            (rows.iter())
                .fold(
                    Section::new(format!("settings.accounts.{host_key}"), title),
                    |section, provider| section.push(row(state, provider, &signs, t)),
                )
                .build(t)
        })
        .collect()
}
