//! Reads the daemon's pushed harness catalog (`Facts::harnesses`).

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

/// The catalog entry for `id`, whether offered or not.
pub(crate) fn by_id<'a>(harnesses: &'a [Harness], id: &str) -> Option<&'a Harness> {
    let want = normalize(id);
    if want.is_empty() {
        return None;
    }
    harnesses.iter().find(|h| normalize(&h.id) == want)
}

/// How attn runs `harness` in a session of `kind`, when it runs in one.
pub(crate) fn adapter<'a>(harness: &'a Harness, kind: &str) -> Option<&'a HarnessAdapter> {
    match kind {
        TERMINAL_KIND => harness.terminal.as_ref(),
        CHAT_KIND => harness.chat.as_ref(),
        _ => None,
    }
}

/// The kind of session a new session of `harness` is: a terminal when it runs in one, else a chat.
pub(crate) fn new_session_kind(harness: &Harness) -> &'static str {
    if harness.terminal.is_some() {
        TERMINAL_KIND
    } else {
        CHAT_KIND
    }
}

/// The kind a new session of the harness `id` launches as, when the daemon lists it.
pub(crate) fn launch_kind(harnesses: &[Harness], id: &str) -> Option<String> {
    by_id(harnesses, id).map(|h| new_session_kind(h).to_owned())
}

/// The adapter a new session of `harness` runs in.
pub(crate) fn new_session_adapter(harness: &Harness) -> Option<&HarnessAdapter> {
    adapter(harness, new_session_kind(harness))
}

/// Every harness the daemon offers for new sessions, in catalog order.
pub(crate) fn offered(harnesses: &[Harness]) -> impl Iterator<Item = &Harness> {
    harnesses
        .iter()
        .filter(|h| new_session_adapter(h).is_some_and(|a| a.offered))
}

/// `harness`'s installation state as picker and Settings controls show it.
pub(crate) fn availability(harness: &Harness) -> Availability {
    match new_session_adapter(harness).map(|a| a.installation.as_str()) {
        Some("installed") => Availability::Available,
        Some("checking") => Availability::Checking,
        _ => Availability::Unavailable,
    }
}

/// Whether a launch may try a new session of `harness`: installed, or still being checked.
pub(crate) fn available(harness: &Harness) -> bool {
    new_session_adapter(harness).is_some_and(HarnessAdapter::available)
}

pub(crate) fn selectable(harness: &Harness) -> bool {
    new_session_adapter(harness).is_some_and(|a| a.offered)
        && availability(harness) != Availability::Unavailable
}

/// Offered harnesses in catalog order, with `preferred` moved first when present.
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

/// The harness the user picked for new sessions while it is offered and selectable, else empty.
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

/// Display name for `id`: the daemon's `Harness.name` when known, else `id` in title-cased words.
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

/// The launch options of a new session of `harness`.
pub(crate) fn new_session_options(harness: &Harness) -> Option<&HarnessOptions> {
    new_session_adapter(harness).map(|a| &a.options)
}
