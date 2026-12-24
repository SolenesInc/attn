use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::modeltiers::{DEEP, LIGHT, STANDARD};
use attn_harness::harness::TerminalID;
use attn_harness::harness::{
    AdapterFacts, CallerEnv, Executable, Harness, ModelChoice, Options, Provider, Signals,
    TitleKind, TurnStarts, apply_capability_env,
};
use attn_rt::golang::filepath;

use super::caller::{SHARED_PROFILE_ENV, THREAD_ENV};
use crate::{marks, server};

pub const CODEX_ID: &str = "codex";
const CODEX_DISPLAY_NAME: &str = "Codex";
pub const CODEX_DEFAULT_EXECUTABLE: &str = "codex";
pub const CODEX_EXECUTABLE_ENV_VAR: &str = "ATTN_CODEX_EXECUTABLE";
pub const CODEX_SERVER_TERMINAL_PREFIX: &str = "codex-server-";

pub fn codex_server_terminal(profile: &str) -> TerminalID {
    server::terminal_id(CODEX_SERVER_TERMINAL_PREFIX, profile)
}

pub fn harness() -> Harness {
    Harness {
        id: CODEX_ID.into(),
        display_name: CODEX_DISPLAY_NAME.into(),
        logo: marks::codex(),
        provider: Some(Provider {
            id: "openai".into(),
            name: "ChatGPT".into(),
            logo: marks::openai(),
        }),
        skill_dirs: Some(Arc::new(|_, home| {
            Ok(vec![filepath::join(&[home, ".agents", "skills"])])
        })),
        ..Harness::default()
    }
}

pub fn facts() -> AdapterFacts {
    let model = |model: &str, effort: &str| ModelChoice {
        model: model.into(),
        effort: effort.into(),
    };
    let facts = AdapterFacts {
        options: Options {
            resume: true,
            yolo: true,
            auto_approve: true,
            automation_executable: false,
            initial_prompt: true,
            launch_instructions: true,
            model_pin: true,
            effort_pin: true,
            context_cap: true,
            picker: true,
            ..Options::default()
        },
        executable: Executable {
            default: CODEX_DEFAULT_EXECUTABLE.into(),
            env: CODEX_EXECUTABLE_ENV_VAR.into(),
            own: String::new(),
        },
        tiers: BTreeMap::from([
            (LIGHT, model("gpt-6-luna", "low")),
            (STANDARD, model("gpt-6.1-terra", "")),
            (DEEP, model("gpt-6.1-sol", "")),
        ]),
        signals: Signals {
            turn_starts: TurnStarts::Reported,
            heartbeat: Duration::from_millis(500),
            reviewer_dwell: Duration::from_secs(60),
            reports_tools: true,
            confirms_first_turn: true,
            titles: Some(TitleKind::Codex),
            stops_readable: true,
            stops_classified: true,
            forgets_recovered_claim: true,
            ..Signals::default()
        },
        model_discovery: true,
        activity: true,
        agent_tools: true,
        conversation_is_session: true,
        server_terminal: Some(Arc::new(codex_server_terminal)),
        caller: CallerEnv {
            scope: SHARED_PROFILE_ENV.into(),
            conversation: THREAD_ENV.into(),
        },
        ..AdapterFacts::default()
    };
    apply_capability_env(CODEX_ID, facts)
}
