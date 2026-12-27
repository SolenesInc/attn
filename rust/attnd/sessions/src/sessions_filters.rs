//! What the app keeps of how its user filters the list of sessions.

use attn_foundation::setting::SESSIONS_FILTERS;
use attn_rt::golang;
use attn_rt::golang::{quote, timeparse};
use serde::Deserialize;

use crate::prelude::*;
use attnd_state::daemon::features::Features;

const SCOPES: [&str; 3] = ["live", "closed", "all"];

const RANGES: [&str; 6] = ["any", "today", "yesterday", "7d", "30d", "custom"];

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct SessionsFilters {
    #[serde(deserialize_with = "golang::zero_if_null")]
    scope: String,
    #[serde(deserialize_with = "golang::zero_if_null")]
    range: String,
    #[serde(deserialize_with = "golang::zero_if_null")]
    custom_from: String,
    #[serde(deserialize_with = "golang::zero_if_null")]
    custom_to: String,
    #[serde(rename = "profileId", deserialize_with = "golang::zero_if_null")]
    _profile_id: String,
    #[serde(rename = "repository", deserialize_with = "golang::zero_if_null")]
    _repository: String,
}

pub fn register(f: &mut Features) {
    f.setting_check(&SESSIONS_FILTERS, |_, _, value| async move {
        validate_sessions_filters(&value)
    });
}

fn is_day(value: &str) -> bool {
    value.len() == "2006-01-02".len()
        && timeparse::rfc3339(format!("{value}T00:00:00Z").as_bytes()).is_ok()
}

fn validate_sessions_filters(value: &str) -> Result<(), String> {
    let key = &SESSIONS_FILTERS.key;
    let value = value.trim();
    if value.is_empty() {
        return Ok(());
    }
    let filters: SessionsFilters = serde_json::from_str(value)
        .map_err(|err| format!("{key} must be a session filter object: {err}"))?;
    let one_of = |field: &str, known: &[&str], got: &str| match known.contains(&got) {
        true => Ok(()),
        false => Err(format!(
            "{key}: {field} must be one of {}, got {}",
            known.join(", "),
            quote(got)
        )),
    };
    one_of("scope", &SCOPES, &filters.scope)?;
    one_of("range", &RANGES, &filters.range)?;
    for (field, day) in [
        ("customFrom", &filters.custom_from),
        ("customTo", &filters.custom_to),
    ] {
        if !day.is_empty() && !is_day(day) {
            return Err(format!(
                "{key}: {field} must be a date like 2026-09-05, got {}",
                quote(day)
            ));
        }
    }
    Ok(())
}
