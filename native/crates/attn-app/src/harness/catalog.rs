use std::collections::BTreeMap;

use attn_protocol::{Harness, HarnessAdapter, HarnessOptions};

pub(crate) const TERMINAL: &str = "shell";

pub(crate) const TERMINAL_KIND: &str = "terminal";
pub(crate) const CHAT_KIND: &str = "chat";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Availability {
    Available,
    Checking,
    Unavailable,
}

pub(crate) fn normalize(id: &str) -> String {
    id.trim().to_ascii_lowercase()
}

pub(crate) fn by_id<'a>(harnesses: &'a [Harness], id: &str) -> Option<&'a Harness> {
    let want = normalize(id);
    if want.is_empty() {
        return None;
    }
    harnesses.iter().find(|h| normalize(&h.id) == want)
}

pub(crate) fn adapter<'a>(harness: &'a Harness, kind: &str) -> Option<&'a HarnessAdapter> {
    match kind {
        TERMINAL_KIND => harness.terminal.as_ref(),
        CHAT_KIND => harness.chat.as_ref(),
        _ => None,
    }
}

pub(crate) fn kind_named(kind: Option<&str>) -> &'static str {
    if kind == Some(CHAT_KIND) {
        CHAT_KIND
    } else {
        TERMINAL_KIND
    }
}

pub(crate) fn new_session_kind(harness: &Harness) -> &'static str {
    let offers = |kind| adapter(harness, kind).is_some_and(|a| a.offered);
    if offers(CHAT_KIND) && !offers(TERMINAL_KIND) || harness.terminal.is_none() {
        CHAT_KIND
    } else {
        TERMINAL_KIND
    }
}

pub(crate) fn launch_kind(harnesses: &[Harness], id: &str) -> Option<String> {
    by_id(harnesses, id).map(|h| new_session_kind(h).to_owned())
}

pub(crate) fn opens_a_chat(harnesses: &[Harness], id: &str) -> bool {
    by_id(harnesses, id).is_some_and(|h| new_session_kind(h) == CHAT_KIND)
}

pub(crate) fn new_session_adapter(harness: &Harness) -> Option<&HarnessAdapter> {
    adapter(harness, new_session_kind(harness))
}

pub(crate) fn offered(harnesses: &[Harness]) -> impl Iterator<Item = &Harness> {
    harnesses
        .iter()
        .filter(|h| new_session_adapter(h).is_some_and(|a| a.offered))
}

pub(crate) fn availability(harness: &Harness) -> Availability {
    match new_session_adapter(harness).map(|a| a.installation.as_str()) {
        Some("installed") => Availability::Available,
        Some("checking") => Availability::Checking,
        _ => Availability::Unavailable,
    }
}

pub(crate) fn available(harness: &Harness) -> bool {
    new_session_adapter(harness).is_some_and(HarnessAdapter::available)
}

pub(crate) fn selectable(harness: &Harness) -> bool {
    new_session_adapter(harness).is_some_and(|a| a.offered)
        && availability(harness) != Availability::Unavailable
}

pub(crate) fn ordered<'a>(harnesses: &'a [Harness], preferred: Option<&str>) -> Vec<&'a Harness> {
    let preferred = preferred.map(normalize).filter(|p| !p.is_empty());
    let mut list: Vec<&Harness> = Vec::new();
    if let Some(ref pref) = preferred
        && let Some(found) = offered(harnesses).find(|h| normalize(&h.id) == *pref)
    {
        list.push(found);
    }
    for h in offered(harnesses) {
        if !list.iter().any(|existing| existing.id == h.id) {
            list.push(h);
        }
    }
    list
}

pub(crate) fn picked_default(settings: &BTreeMap<String, String>, harnesses: &[Harness]) -> String {
    let preferred = normalize(settings.get("new_session_agent").map_or("", String::as_str));
    if preferred.is_empty() || preferred == TERMINAL {
        return String::new();
    }
    if by_id(harnesses, &preferred).is_some_and(selectable) {
        preferred
    } else {
        String::new()
    }
}

pub(crate) fn name(harnesses: &[Harness], id: &str) -> String {
    let normalized = normalize(id);
    if normalized.is_empty() {
        return "Unknown harness".into();
    }
    if let Some(found) = by_id(harnesses, &normalized) {
        let trimmed = found.name.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    title_case(&normalized)
}

fn title_case(id: &str) -> String {
    id.split(['-', '_', ' '])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect::<String>())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn options<'a>(harnesses: &'a [Harness], id: &str) -> Option<&'a HarnessOptions> {
    new_session_options(by_id(harnesses, id)?)
}

pub(crate) fn new_session_options(harness: &Harness) -> Option<&HarnessOptions> {
    new_session_adapter(harness).map(|a| &a.options)
}
