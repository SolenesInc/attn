use std::collections::BTreeMap;

use attn_foundation::launchenv;
use attn_rt::golang::text::equal_fold;

use super::{Host, user_env};

pub async fn user_env_lookup(host: &dyn Host) -> impl Fn(&str) -> String + Send + Sync + use<> {
    let env = user_env(host).await;
    move |name| launchenv::lookup(&env, name).into()
}

/// The variable that a value of the form `${NAME}` names.
pub fn single_env_ref(value: &str) -> Option<&str> {
    let name = value.strip_prefix("${")?.strip_suffix('}')?;
    valid_env_ref_name(name).then_some(name)
}

const BEARER: &str = "Bearer ";

/// The variable that an Authorization header takes its bearer token from.
pub fn bearer_env_ref<'a>(header_name: &str, value: &'a str) -> Option<&'a str> {
    if !equal_fold(header_name.trim(), "Authorization") {
        return None;
    }
    let (scheme, token) = value.split_at_checked(BEARER.len())?;
    if token.is_empty() || !equal_fold(scheme, BEARER) {
        return None;
    }
    single_env_ref(token.trim())
}

/// The parts of a text before, in and after its first reference to a variable.
fn first_env_ref(text: &str) -> Option<(&str, &str, &str)> {
    let starts = text.match_indices("${");
    let mut refs = starts.filter_map(|(at, open)| {
        let (name, after) = text[at + open.len()..].split_once('}')?;
        valid_env_ref_name(name).then_some((&text[..at], name, after))
    });
    refs.next()
}

pub fn has_env_ref(value: &str) -> bool {
    first_env_ref(value).is_some()
}

pub fn expand_env_template(value: &str, lookup: &dyn Fn(&str) -> String) -> String {
    let mut expanded = String::with_capacity(value.len());
    let mut rest = value;
    while let Some((before, name, after)) = first_env_ref(rest) {
        expanded.push_str(before);
        expanded.push_str(&lookup(name));
        rest = after;
    }
    expanded + rest
}

pub fn expand_env_map(
    values: &BTreeMap<String, String>,
    lookup: &dyn Fn(&str) -> String,
) -> BTreeMap<String, String> {
    let expand =
        |(name, value): (&String, &String)| (name.clone(), expand_env_template(value, lookup));
    values.iter().map(expand).collect()
}

fn valid_env_ref_name(name: &str) -> bool {
    let plain = name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    plain && !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit())
}
