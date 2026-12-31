use attn_protocol::{
    ChatProvider, DelegationPreferences, DelegationPreferencesGetMessage,
    DelegationPreferencesResultMessage, DelegationRole, Harness, HarnessInstallation,
};
use rune::Tx;

use super::route::{RouteHarness, Served};
use crate::State;
use crate::harness::catalog;

#[derive(Clone, Debug)]
pub(crate) struct Read {
    pub(crate) preferences: DelegationPreferences,
    pub(crate) templates: Vec<DelegationRole>,
    pub(crate) expanded_roles: Vec<DelegationRole>,
}

type Signature = Vec<(
    String,
    Option<(bool, HarnessInstallation, bool, bool, bool, bool)>,
)>;

#[derive(Default)]
pub(crate) struct Harnesses {
    pub(crate) read: Option<Read>,
    pub(crate) error: Option<String>,
    pub(crate) loading: bool,
    epoch: u64,
    seen: Option<u64>,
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

pub(super) fn opened(state: &mut State) {
    state.window.settings.harnesses.seen = None;
}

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

pub(super) fn reading(state: &State) -> Option<u64> {
    let harnesses = &state.window.settings.harnesses;
    harnesses.loading.then_some(harnesses.epoch)
}

pub(super) fn epoch(state: &State) -> u64 {
    state.window.settings.harnesses.epoch
}

pub(super) fn caught_up(state: &mut State) {
    state.window.settings.harnesses.seen = Some(state.facts.delegation_changed);
}

pub(crate) fn remember(state: &mut State, read: Read) {
    super::invalidate(state);
    let harnesses = &mut state.window.settings.harnesses;
    harnesses.read = Some(read);
    harnesses.error = None;
}

pub(crate) fn listed(state: &State) -> Vec<Harness> {
    catalog::offered(&state.facts.harnesses)
        .filter(|h| catalog::new_session_options(h).is_some_and(|o| o.initial_prompt))
        .cloned()
        .collect()
}

fn takes_a_brief(harness: &Harness, kind: &str) -> bool {
    catalog::adapter(harness, kind).is_some_and(|a| a.offered && a.options.initial_prompt)
}

pub(crate) fn chats_offered(state: &State) -> bool {
    (state.facts.harnesses.iter()).any(|h| takes_a_brief(h, catalog::CHAT_KIND))
}

pub(crate) fn through(
    state: &State,
    kind: &'static str,
    stored: Option<&str>,
) -> Vec<RouteHarness> {
    let other = if kind == catalog::CHAT_KIND {
        catalog::TERMINAL_KIND
    } else {
        catalog::CHAT_KIND
    };
    (state.facts.harnesses.iter())
        .filter_map(|h| {
            let runs = [kind, other].into_iter().find(|k| takes_a_brief(h, k))?;
            let keeps = stored == Some(h.id.as_str()) && catalog::adapter(h, kind).is_some();
            Some(RouteHarness::through(h, if keeps { kind } else { runs }).launching(state))
        })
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

pub(crate) fn served(state: &State) -> Vec<Served> {
    let preferred = catalog::picked_default(&state.facts.settings, &state.facts.harnesses);
    let runners: Vec<&Harness> = catalog::ordered(&state.facts.harnesses, Some(&preferred))
        .into_iter()
        .filter(|h| answers_one_shot(h))
        .collect();
    let runs_in_chat = |h: &Harness| catalog::new_session_kind(h) == catalog::CHAT_KIND;
    let account_of = |h: &Harness| crate::accounts::Harness {
        host: String::new(),
        agent: h.id.clone(),
    };
    let listed: Vec<(&Harness, &ChatProvider)> = (runners.iter())
        .filter(|h| runs_in_chat(h))
        .filter_map(|h| {
            let account = state.window.accounts.listed(&account_of(h))?;
            (account.one_shot != Some(false)).then_some((*h, account))
        })
        .collect();
    let ready = |h: &Harness, p: &ChatProvider| {
        matches!(
            p.status,
            attn_protocol::ChatProviderStatus::Ready
                | attn_protocol::ChatProviderStatus::Unconfirmed
        ) && state.window.accounts.card(&account_of(h)).is_none()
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
        let sets_up = p.status == attn_protocol::ChatProviderStatus::SignedOut
            || p.status == attn_protocol::ChatProviderStatus::NotInstalled
                && p.can_install == Some(true);
        if !out.iter().any(|s| s.id == p.id) && (ready(chat, p) || sets_up) {
            out.push(on_chat(chat, p));
        }
    }
    out
}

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
