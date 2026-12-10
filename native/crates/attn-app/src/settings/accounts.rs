//! Settings → Agents' chat accounts: a row per machine and provider of each chat harness, with
//! its account and Sign in or Sign out, and the provider's setup under its row while it signs in
//! or downloads.

use attn_ui::Tokens;
use attn_ui::blocks::{Block, Section, SettingRow, Stack};
use attn_ui::system::{Button, Look, Size, Type, words};
use rune::{El, Tx};

use crate::State;
use crate::accounts::{self, Card, Harness, Provider};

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

fn setup_key(provider: &Provider) -> String {
    format!("{}.setup", row_key(provider))
}

/// Whether the row of `provider` draws its setup: while a sign-in or an install runs or failed.
fn draws_setup(state: &State, provider: &Provider) -> bool {
    !matches!(
        state.window.accounts.card(provider),
        None | Some(Card::SignedOut | Card::NotInstalled { .. })
    )
}

/// The setups the page shows now, by the key of the Cancel that stops each.
pub(crate) fn setups_shown(state: &State) -> Vec<(String, Provider)> {
    if !open(state) {
        return Vec::new();
    }
    (providers(state).into_iter())
        .filter(|provider| draws_setup(state, provider))
        .map(|provider| (format!("{}.cancel", row_key(&provider)), provider))
        .collect()
}

type Run = fn(&mut State, Provider, &mut Tx);

fn stop(state: &mut State, provider: Provider, tx: &mut Tx) {
    accounts::stop(state, &provider, tx);
}

/// How tall a provider's setup stands under its row: as tall as the model picker's columns, whose
/// pane shows the same setup, so a sign-in shell holds a 24-row terminal.
const SETUP_TALL: f32 = 302.0;

/// What the row of `provider` says of its account, and the actions it offers.
fn status(state: &State, provider: &Provider) -> (String, Vec<(String, Look, &'static str, Run)>) {
    let accounts = &state.window.accounts;
    let listed = (accounts.listed(&provider.harness()))
        .and_then(|providers| providers.iter().find(|p| p.id == provider.id));
    let signing = if accounts.signing_out(provider) {
        "Signing out"
    } else {
        "Signing in"
    };
    let (said, mut actions): (String, Vec<(String, Look, &'static str, Run)>) =
        match (accounts.card(provider), listed.map(|p| p.status.as_str())) {
            (Some(Card::Installing { .. } | Card::InstallFailed(_)), _) => {
                return ("Installing".to_owned(), Vec::new());
            }
            _ if accounts.updating(provider) => {
                return (
                    "Updating".to_owned(),
                    vec![(
                        "Cancel".to_owned(),
                        Look::Plain,
                        "cancel",
                        accounts::cancel_install as Run,
                    )],
                );
            }
            (Some(Card::Shell { .. } | Card::Browser { .. } | Card::Starting), _) => {
                return (
                    signing.to_owned(),
                    vec![("Cancel".to_owned(), Look::Plain, "cancel", stop as Run)],
                );
            }
            _ if draws_setup(state, provider) => return (signing.to_owned(), Vec::new()),
            (_, Some("ready")) => (
                listed
                    .and_then(|p| p.account.clone())
                    .unwrap_or_else(|| "Signed in".to_owned()),
                Vec::new(),
            ),
            (_, Some("unconfirmed")) => (
                format!(
                    "{} does not say whether you are signed in",
                    accounts.name(provider)
                ),
                vec![sign_in(Look::Plain)],
            ),
            (_, Some("signed_out")) => ("Not signed in".to_owned(), vec![sign_in(Look::Primary)]),
            (_, Some("not_installed")) => {
                let download = (
                    "Download".to_owned(),
                    Look::Primary,
                    "install",
                    accounts::install as Run,
                );
                return (
                    "Not installed".to_owned(),
                    (listed.and_then(|p| p.can_install) == Some(true))
                        .then_some(download)
                        .into_iter()
                        .collect(),
                );
            }
            _ => (
                listed
                    .and_then(|p| p.message.clone())
                    .unwrap_or_else(|| "Not available".to_owned()),
                Vec::new(),
            ),
        };
    let Some(listed) = listed else {
        return (said, actions);
    };
    if let Some(version) = &listed.update {
        actions.push((
            format!("Update to {version}"),
            Look::Plain,
            "update",
            accounts::install as Run,
        ));
    }
    if listed.can_remove == Some(true) {
        actions.push((
            "Remove".to_owned(),
            Look::Plain,
            "remove",
            accounts::remove as Run,
        ));
    }
    if listed.can_sign_out == Some(true) && listed.status != "signed_out" {
        actions.push((
            "Sign out".to_owned(),
            Look::Plain,
            "sign_out",
            accounts::sign_out as Run,
        ));
    }
    (
        accounts.failure(provider).map_or(said, str::to_owned),
        actions,
    )
}

fn sign_in(look: Look) -> (String, Look, &'static str, Run) {
    (
        "Sign in".to_owned(),
        look,
        "sign_in",
        accounts::sign_in as Run,
    )
}

fn row(state: &State, provider: &Provider, scale: f32, t: &Tokens) -> Block {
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
    let key_of_setup = setup_key(provider);
    let place = crate::setup::Place {
        key: &key_of_setup,
        draws_shell: crate::settings::route::setup_shown(state)
            .is_none_or(|(_, shown)| shown != *provider),
        scale,
        field_keys: None,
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
            draws_setup(state, provider)
                .then(|| {
                    crate::setup::view(state, &place, provider, t).map(|setup| setup.h(SETUP_TALL))
                })
                .flatten(),
        );
    let name = state.window.accounts.name(provider).to_owned();
    SettingRow::new(key, name, "", control)
        .note(Some(under))
        .build(t)
}

/// A section per machine whose chat harnesses list providers, with a row per provider.
pub(super) fn page(state: &State, scale: f32, t: &Tokens) -> Vec<Block> {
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
                    |section, provider| section.push(row(state, provider, scale, t)),
                )
                .build(t)
        })
        .collect()
}
