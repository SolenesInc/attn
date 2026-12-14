//! Reads the pushed harness catalog (`Facts::harnesses`) for Settings, and fetches delegation
//! preferences when the Delegation page needs them.

use attn_protocol::{
    ChatProvider, DelegationPreferences, DelegationPreferencesGetMessage,
    DelegationPreferencesResultMessage, DelegationRole, Harness,
};
use rune::Tx;

use super::route::{RouteHarness, Served};
use crate::State;
use crate::harness::catalog;

/// What the daemon last answered a read of the delegation preferences with.
#[derive(Clone, Debug)]
pub(crate) struct Read {
    pub(crate) preferences: DelegationPreferences,
    pub(crate) templates: Vec<DelegationRole>,
    pub(crate) expanded_roles: Vec<DelegationRole>,
}

type Signature = Vec<(String, Option<(bool, String, bool, bool, bool, bool)>)>;

#[derive(Default)]
pub(crate) struct Harnesses {
    pub(crate) read: Option<Read>,
    pub(crate) error: Option<String>,
    pub(crate) loading: bool,
    /// Rises with each delegation read, so only the newest read's answer lands.
    epoch: u64,
    /// The `Facts::delegation_changed` the last read followed.
    seen: Option<u64>,
    /// The last pushed catalog signature seen, so a harness change rediscovers model catalogs.
    signature: Option<Signature>,
}

fn signature(harnesses: &[Harness]) -> Signature {
    harnesses
        .iter()
        .map(|h| {
            let adapter = catalog::new_session_adapter(h).map(|a| {
                (
                    a.offered,
                    a.installation.clone(),
                    a.options.initial_prompt,
                    a.options.model_pin,
                    a.options.effort_pin,
                    a.options.discovery,
                )
            });
            (h.id.clone(), adapter)
        })
        .collect()
}

/// Rediscovers model catalogs when the pushed harness catalog changes while a dialog uses them.
pub(super) fn follow_catalog(state: &mut State) {
    if !state.facts.harnesses_loaded {
        return;
    }
    let next = signature(&state.facts.harnesses);
    let changed = state
        .window
        .settings
        .harnesses
        .signature
        .as_ref()
        .is_some_and(|prev| prev != &next);
    state.window.settings.harnesses.signature = Some(next);
    if changed {
        super::catalogs::rediscover(state);
    }
}

/// Reads the delegation preferences when the Delegation or Skills page opens or changes arrive.
pub(super) fn ensure(state: &mut State, tx: &mut Tx) -> bool {
    let harnesses = &state.window.settings.harnesses;
    if !(super::is_open(state)
        && matches!(
            state.window.settings.section,
            super::Section::Delegation | super::Section::Skills
        ))
        || harnesses.loading
        || state.facts.connection != attn_client::Connection::Connected
        || super::delegation::busy(state)
    {
        return false;
    }
    if harnesses.seen == Some(state.facts.delegation_changed) {
        return false;
    }
    read(state, tx);
    true
}

/// Reads the delegation preferences again once the dialog opens.
pub(super) fn opened(state: &mut State) {
    state.window.settings.harnesses.seen = None;
}

/// Reads the delegation preferences now.
pub(crate) fn read(state: &mut State, tx: &mut Tx) {
    let harnesses = &mut state.window.settings.harnesses;
    harnesses.epoch += 1;
    harnesses.loading = true;
    harnesses.seen = Some(state.facts.delegation_changed);
    let epoch = harnesses.epoch;
    state.ask(
        |request_id| DelegationPreferencesGetMessage {
            request_id,
            ..DelegationPreferencesGetMessage::new()
        },
        move |state, answer, tx: &mut Tx| {
            let harnesses = &mut state.window.settings.harnesses;
            if harnesses.epoch != epoch {
                return;
            }
            harnesses.loading = false;
            let read = answer
                .outcome()
                .and_then(|reply| answered(&reply, "Reading delegation preferences failed"));
            match &read {
                Ok(read) => remember(state, read.clone()),
                Err(why) => harnesses.error = Some(why.clone()),
            }
            super::invalidate(state);
            super::delegation::fetched(state, epoch, read.map(|r| r.preferences), tx);
        },
        tx,
    );
}

/// The table a reply to a read or a save of the delegation preferences carries, or `failed`
/// when it carries none.
pub(super) fn answered(reply: &attn_client::Reply, failed: &str) -> Result<Read, String> {
    match reply.parse::<DelegationPreferencesResultMessage>() {
        Some(DelegationPreferencesResultMessage {
            preferences: Some(preferences),
            templates,
            expanded_roles,
            ..
        }) => Ok(Read {
            preferences,
            templates: templates.unwrap_or_default(),
            expanded_roles: expanded_roles.unwrap_or_default(),
        }),
        _ => Err(failed.to_owned()),
    }
}

/// The read on its way, when one is.
pub(super) fn reading(state: &State) -> Option<u64> {
    let harnesses = &state.window.settings.harnesses;
    harnesses.loading.then_some(harnesses.epoch)
}

/// The newest read sent.
pub(super) fn epoch(state: &State) -> u64 {
    state.window.settings.harnesses.epoch
}

/// Counts every change the daemon announced so far as read: a save's answer carries it.
pub(super) fn caught_up(state: &mut State) {
    state.window.settings.harnesses.seen = Some(state.facts.delegation_changed);
}

/// Takes a read of the delegation preferences, from a read or a save's answer.
pub(crate) fn remember(state: &mut State, read: Read) {
    super::invalidate(state);
    let harnesses = &mut state.window.settings.harnesses;
    harnesses.read = Some(read);
    harnesses.error = None;
}

/// The offered harnesses that accept an initial prompt, in catalog order.
pub(crate) fn listed(state: &State) -> Vec<Harness> {
    catalog::offered(&state.facts.harnesses)
        .filter(|h| catalog::new_session_options(h).is_some_and(|o| o.initial_prompt))
        .cloned()
        .collect()
}

fn answers_one_shot(harness: &Harness) -> bool {
    catalog::available(harness) && catalog::new_session_options(harness).is_some_and(|o| o.one_shot)
}

fn activity_effort(harness: &Harness) -> &str {
    catalog::new_session_adapter(harness)
        .and_then(|a| a.activity_effort.as_deref())
        .unwrap_or_default()
}

/// The providers a background route offers, each with the harness that runs it: the chat
/// harness that is offered and signed in to the provider, else the installed harness that
/// answers through it, else the chat harness that can set it up. A chat harness's provider that
/// answers no one-shot call is left out.
pub(crate) fn served(state: &State) -> Vec<Served> {
    let preferred = catalog::picked_default(&state.facts.settings, &state.facts.harnesses);
    let runners: Vec<&Harness> = catalog::ordered(&state.facts.harnesses, Some(&preferred))
        .into_iter()
        .filter(|h| answers_one_shot(h))
        .collect();
    let runs_in_chat = |h: &Harness| catalog::new_session_kind(h) == catalog::CHAT_KIND;
    let listed: Vec<(&Harness, &ChatProvider)> = (runners.iter())
        .filter(|h| runs_in_chat(h))
        .flat_map(|h| {
            let at = crate::accounts::Harness {
                host: String::new(),
                agent: h.id.clone(),
            };
            (state.window.accounts.listed(&at).unwrap_or_default().iter())
                .filter(|p| p.one_shot != Some(false))
                .map(move |p| (*h, p))
        })
        .collect();
    let ready = |h: &Harness, p: &ChatProvider| {
        matches!(p.status.as_str(), "ready" | "unconfirmed")
            && (state.window.accounts)
                .card(&crate::accounts::Provider {
                    host: String::new(),
                    agent: h.id.clone(),
                    id: p.id.clone(),
                })
                .is_none()
    };
    let on_chat = |h: &Harness, p: &ChatProvider| Served {
        id: p.id.clone(),
        name: p.name.clone(),
        logo: p.logo.clone(),
        runner: h.id.clone(),
    };
    let mut out: Vec<Served> = Vec::new();
    for h in runners.iter().filter(|h| !runs_in_chat(h)) {
        let Some(p) = &h.provider else { continue };
        if out.iter().any(|s| s.id == p.id) {
            continue;
        }
        out.push(
            match listed.iter().find(|(c, l)| l.id == p.id && ready(c, l)) {
                Some((chat, l)) => on_chat(chat, l),
                None => Served {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    logo: p.logo.clone(),
                    runner: h.id.clone(),
                },
            },
        );
    }
    for (chat, p) in &listed {
        let sets_up =
            p.status == "signed_out" || p.status == "not_installed" && p.can_install == Some(true);
        if !out.iter().any(|s| s.id == p.id) && (ready(chat, p) || sets_up) {
            out.push(on_chat(chat, p));
        }
    }
    out
}

/// The harnesses a background route offers: offered harnesses that can answer one-shot calls here,
/// in catalog order (with preferred first), plus `configured` after them when saved but ineligible.
pub(crate) fn headless(state: &State, configured: &str) -> Vec<RouteHarness> {
    let preferred = catalog::picked_default(&state.facts.settings, &state.facts.harnesses);
    let mut out: Vec<RouteHarness> = catalog::ordered(&state.facts.harnesses, Some(&preferred))
        .into_iter()
        .filter(|h| answers_one_shot(h))
        .map(|h| {
            let mut route = RouteHarness::from(h);
            route.model_pin = true;
            route.effort_pin = true;
            route.default_effort = activity_effort(h).to_owned();
            route
        })
        .collect();
    let configured = catalog::normalize(configured);
    if !configured.is_empty() && !out.iter().any(|h| h.id == configured) {
        let entry = catalog::by_id(&state.facts.harnesses, &configured);
        out.push(RouteHarness {
            id: configured.clone(),
            name: catalog::name(&state.facts.harnesses, &configured),
            available: false,
            model_pin: true,
            effort_pin: true,
            discovery: entry
                .and_then(catalog::new_session_options)
                .is_some_and(|o| o.discovery),
            chat: entry.is_some_and(|h| catalog::new_session_kind(h) == catalog::CHAT_KIND),
            default_model: String::new(),
            default_effort: entry.map(activity_effort).unwrap_or_default().to_owned(),
        });
    }
    out
}
