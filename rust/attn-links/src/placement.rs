//! Where a command runs: here, at the home, or on the machine that a field of it names.

use attn_foundation::command;
use attn_protocol::{Locator, PLACEMENTS};
use serde_json::Value;

use crate::bridge;

pub fn is_placed(cmd: &str) -> bool {
    PLACEMENTS
        .binary_search_by_key(&cmd, |(cmd, _)| cmd)
        .is_ok()
}

/// The field that says where a command runs, and what it holds in the message. None for a command without one.
fn located(cmd: &str, message: &Value) -> Option<(Locator, &'static str, String)> {
    let places = PLACEMENTS
        .binary_search_by_key(&cmd, |(cmd, _)| cmd)
        .map(|at| PLACEMENTS[at].1)
        .ok()?;
    let (last, first) = places.split_last()?;
    let carried = |field: &str| message.get(field).filter(|value| !value.is_null());
    let (locator, field) = first
        .iter()
        .find(|(_, field)| carried(field).is_some())
        .unwrap_or(last);
    let named = carried(field).and_then(Value::as_str).unwrap_or_default();
    Some((*locator, *field, named.to_string()))
}

/// What a bridge call tells of its message before the message itself, when that is too large to come first.
pub fn route_of(cmd: &str, message: &Value) -> bridge::Route {
    let mut route = bridge::Route::new();
    if let Some((_, field, named)) = located(cmd, message) {
        route.insert("cmd".into(), cmd.into());
        if !field.is_empty() {
            route.insert(field.into(), named);
        }
    }
    route
}

/// The place that a message names: the field that says it, and what the field holds. None for a command without one.
pub fn placement(cmd: &str, message: &Value) -> Option<(Locator, String)> {
    let (locator, _, named) = located(cmd, message)?;
    match locator {
        Locator::Command => {
            let here = command::runs_here(&named).unwrap_or(false);
            Some((
                if here { Locator::Here } else { Locator::Home },
                String::new(),
            ))
        }
        locator => Some((locator, named)),
    }
}

#[cfg(test)]
mod tests {
    use attn_protocol::Locator;
    use serde_json::json;

    use super::placement;

    #[test]
    fn a_message_names_its_place() {
        let cases = [
            (
                "agent_catalog",
                json!({"host": "m-1"}),
                Locator::Machine,
                "m-1",
            ),
            (
                "agent_launch_close",
                json!({"session_id": "s"}),
                Locator::Session,
                "s",
            ),
            (
                "set_setting",
                json!({"key": "theme"}),
                Locator::Setting,
                "theme",
            ),
            (
                "run_command",
                json!({"command": "module guide"}),
                Locator::Here,
                "",
            ),
            (
                "run_command",
                json!({"command": "agent list"}),
                Locator::Home,
                "",
            ),
            (
                "run_command",
                json!({"command": "no such command"}),
                Locator::Home,
                "",
            ),
        ];
        for (cmd, message, locator, named) in cases {
            let place = placement(cmd, &message);
            assert_eq!(place, Some((locator, named.to_string())), "{cmd} {message}");
        }
        assert_eq!(placement("no_such_command", &json!({})), None);
    }
}
