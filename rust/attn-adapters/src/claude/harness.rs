use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::modeltiers::{DEEP, LIGHT, STANDARD};
use attn_harness::harness::{
    AdapterFacts, Executable, Harness, ModelChoice, Options, Provider, Signals, TitleKind,
    TurnStarts, apply_capability_env,
};
use attn_rt::golang::filepath;

use crate::marks;

pub const CLAUDE_ID: &str = "claude";
const CLAUDE_DISPLAY_NAME: &str = "Claude Code";
pub const CLAUDE_DEFAULT_EXECUTABLE: &str = "claude";
pub const CLAUDE_EXECUTABLE_ENV_VAR: &str = "ATTN_CLAUDE_EXECUTABLE";

/// Claude Code 2.1.332 binds ctrl+End to scroll:bottom. Its wheel scroll speeds up with the events' timing and drops the
/// first event after a turn, so equal wheel-downs left it 9 to 28 lines short in 3 of 3 runs on an Android phone.
const CLAUDE_SCROLL_TO_BOTTOM: &str = "\x1b[1;5F";

pub fn harness() -> Harness {
    Harness {
        id: CLAUDE_ID.into(),
        display_name: CLAUDE_DISPLAY_NAME.into(),
        logo: marks::claude(),
        provider: Some(Provider {
            id: "claude".into(),
            name: "Claude".into(),
            logo: marks::claude(),
        }),
        skill_dirs: Some(Arc::new(|_, home| {
            Ok(vec![filepath::join(&[home, ".claude", "skills"])])
        })),
        ..Harness::default()
    }
}

pub fn facts() -> AdapterFacts {
    let model = |model: &str| ModelChoice {
        model: model.into(),
        effort: String::new(),
    };
    let facts = AdapterFacts {
        options: Options {
            resume: true,
            yolo: true,
            auto_approve: true,
            automation_executable: true,
            initial_prompt: true,
            launch_instructions: true,
            model_pin: true,
            effort_pin: true,
            context_cap: true,
            picker: true,
            advisor: true,
            ..Options::default()
        },
        executable: Executable {
            default: CLAUDE_DEFAULT_EXECUTABLE.into(),
            env: CLAUDE_EXECUTABLE_ENV_VAR.into(),
            own: String::new(),
        },
        tiers: BTreeMap::from([
            (LIGHT, model("haiku")),
            (STANDARD, model("sonnet")),
            (DEEP, model("opus")),
        ]),
        crew_model: "fable".into(),
        signals: Signals {
            turn_starts: TurnStarts::Reported,
            heartbeat: Duration::from_millis(1500),
            reports_tools: true,
            reports_background_tasks: true,
            reports_steps: true,
            titles: Some(TitleKind::Claude),
            stops_readable: true,
            stops_classified: true,
            fork_start: "fork".into(),
            ..Signals::default()
        },
        model_discovery: true,
        activity: true,
        agent_tools: true,
        tool_images: true,
        conversation_is_session: true,
        scroll_to_bottom: CLAUDE_SCROLL_TO_BOTTOM.into(),
        ..AdapterFacts::default()
    };
    apply_capability_env(CLAUDE_ID, facts)
}
