use std::sync::Arc;

use attn_harness::harness::{AdapterFacts, CallerEnv, Executable, Options, TerminalID};

use super::caller::{CONVERSATION_ENV, PROFILE_ENV};
use crate::server;

pub const EXECUTABLE_ENV: &str = "ATTN_OPENCODE_EXECUTABLE";
pub const SERVER_TERMINAL_PREFIX: &str = "opencode-server-";

pub fn server_terminal(profile: &str) -> TerminalID {
    server::terminal_id(SERVER_TERMINAL_PREFIX, profile)
}

pub fn facts() -> AdapterFacts {
    AdapterFacts {
        options: Options {
            resume: true,
            yolo: true,
            auto_approve_unreviewed: true,
            initial_prompt: true,
            launch_instructions: true,
            model_pin: true,
            effort_pin: true,
            model_efforts: true,
            ..Options::default()
        },
        executable: Executable {
            default: "opencode".into(),
            env: EXECUTABLE_ENV.into(),
            own: String::new(),
        },
        model_discovery: true,
        server_terminal: Some(Arc::new(server_terminal)),
        caller: CallerEnv {
            scope: PROFILE_ENV.into(),
            conversation: CONVERSATION_ENV.into(),
        },
        ..AdapterFacts::default()
    }
}
