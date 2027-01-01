use attn_foundation::config;

use super::{AdapterFacts, TurnStarts};

pub const AGENT_CREDENTIAL_ENV: &str = "ATTN_AGENT_CREDENTIAL";

/// The name under which each agent has attn's own MCP server.
pub const ATTN_SERVER: &str = "attn";

pub const APPROVED_AGENT_TOOLS: [&str; 9] = [
    "attn_record",
    "skill",
    "ask",
    "tell",
    "say",
    "react",
    "ask_answer",
    "ask_pass",
    "bot_msg",
];

/// The tools that attn serves to bots in their own chat and in those of their routines.
pub const BOT_TOOLS: [&str; 2] = ["ask_answer", "ask_pass"];

/// The tools that attn serves to a bot only in its own chat, as a routine's has nobody to write to or to react to.
pub const BOT_CHAT_TOOLS: [&str; 3] = ["say", "react", "bot_msg"];

pub fn resolve_executable(env_var: &str, configured: &str, fallback: &str) -> String {
    let named = match env_var {
        "" => String::new(),
        name => config::env(name),
    };
    let candidates = [configured.trim(), named.trim()];
    let set = candidates.into_iter().find(|name| !name.is_empty());
    set.unwrap_or(fallback).into()
}

/// The user's own word on what a harness can do, or None when the environment has none.
pub fn capability_env(id: &str, suffix: &str) -> Option<bool> {
    let name = format!("ATTN_AGENT_{}_{suffix}", variable_part(id));
    let value = std::env::var_os(name)?.to_string_lossy().to_lowercase();
    match value.trim() {
        "1" | "true" | "yes" | "on" | "t" => Some(true),
        "0" | "false" | "no" | "off" | "f" => Some(false),
        _ => None,
    }
}

fn variable_part(id: &str) -> String {
    let upper = id.trim().chars().map(|c| {
        let mut upper = c.to_uppercase();
        match (upper.next(), upper.next()) {
            (Some(upper), None) => upper,
            _ => c,
        }
    });
    let upper: String = upper.collect();
    let words = upper.split(|c: char| !c.is_ascii_alphanumeric());
    let words: Vec<_> = words.filter(|word| !word.is_empty()).collect();
    match words.is_empty() {
        true => "UNKNOWN".into(),
        false => words.join("_"),
    }
}

pub fn apply_capability_env(id: &str, mut facts: AdapterFacts) -> AdapterFacts {
    let said = |suffix| capability_env(id, suffix);
    let (signals, options) = (&mut facts.signals, &mut facts.options);
    match said("HOOKS") {
        Some(true) => {
            signals.turn_starts = TurnStarts::Reported;
            signals.reports_tools = true;
        }
        Some(false) => {
            signals.turn_starts = TurnStarts::Inferred;
            signals.reports_tools = false;
            signals.reports_background_tasks = false;
            signals.reports_steps = false;
        }
        None => {}
    }
    if said("HARNESS_SIGNALS") == Some(false) {
        signals.titles = None;
    }
    let switches = [
        ("TRANSCRIPT", &mut signals.stops_readable),
        ("CLASSIFIER", &mut signals.stops_classified),
        ("RESUME", &mut options.resume),
        ("YOLO", &mut options.yolo),
        ("INITIAL_PROMPT", &mut options.initial_prompt),
        ("LAUNCH_INSTRUCTIONS", &mut options.launch_instructions),
        ("MODEL_PIN", &mut options.model_pin),
        ("EFFORT_PIN", &mut options.effort_pin),
    ];
    for (suffix, switch) in switches {
        *switch = said(suffix).unwrap_or(*switch);
    }
    facts
}
