use attn_harness::runtime::{RuntimeCore, Settler};
use attn_rt::bus::Event;
use serde::{Deserialize, Serialize};

fn settler_name(settler: Option<Settler>) -> String {
    settler.map(Settler::as_str).unwrap_or_default().into()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RuntimeFactPayload {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub settled_by: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub core: Option<RuntimeCore>,
}

pub fn session_runtime_fact(
    name: &'static str,
    session: &str,
    core: RuntimeCore,
    settled_by: Option<Settler>,
) -> Event {
    let payload = RuntimeFactPayload {
        settled_by: settler_name(settled_by),
        core: Some(core),
    };
    Event::with_payload(name, session, &payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_fact_payload_keeps_settled_by_and_falls_back_on_pre_upgrade_snapshot() {
        let core = RuntimeCore {
            state: "waiting_input".into(),
            user_stop: true,
            ..RuntimeCore::default()
        };
        let event = session_runtime_fact(
            "session.state.changed",
            "s-1",
            core.clone(),
            Some(Settler::User),
        );
        let raw: serde_json::Value = serde_json::from_str(&event.payload).unwrap();
        assert_eq!(raw["settled_by"], "user");
        assert!(raw.get("snapshot").is_none());
        let decoded: RuntimeFactPayload = event.decode().unwrap();
        assert_eq!(decoded.settled_by, "user");
        assert_eq!(decoded.core, Some(core));

        let pre_upgrade = Event {
            payload: r#"{"settled_by":"agent","snapshot":{"state":"waiting_input","live":true}}"#
                .into(),
            ..Event::new("session.state.changed", "s-1")
        };
        let old: RuntimeFactPayload = pre_upgrade.decode().unwrap();
        assert_eq!(old.settled_by, "agent");
        assert!(old.core.is_none());
    }
}
