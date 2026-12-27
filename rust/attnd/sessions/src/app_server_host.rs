//! The daemon, as the adapters of the harnesses see it.

use std::sync::Arc;

use attn_harness::RawJson;

use crate::prelude::*;
use attnd_api::sessions::app_server_host::{AdapterHost, HostParts};
use attnd_api::sessions::harness_events::HarnessEvents;
use attnd_macros::methods;

#[methods]
impl AdapterHost {
    pub fn new(of: &HostParts, owner: &str) -> Arc<AdapterHost> {
        Arc::new(AdapterHost {
            of: of.clone(),
            owner: owner.into(),
            events: HarnessEvents::new(of.daemon.clone()),
        })
    }
}

/// The message of a socket command with the caller's profile where it names none.
#[expect(dead_code, reason = "the commands of the adapters are not served yet")]
pub fn in_caller_profile(message: serde_json::Value, profile: &str) -> RawJson {
    let mut message = message;
    let field = match message["cmd"].as_str().unwrap_or_default() {
        "codex_status" | "codex_machines" => "profile",
        "restart_shared_codex" => "profile_id",
        _ => "",
    };
    let named = message[field]
        .as_str()
        .is_some_and(|named| !named.trim().is_empty());
    if !profile.is_empty() && !field.is_empty() && !named {
        message[field] = profile.into();
    }
    RawJson::new(message.to_string())
}
