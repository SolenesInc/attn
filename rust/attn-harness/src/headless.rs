//! Questions that attn asks a harness's model on its own: when they may run, and how the harness's program is run for one.

mod run;

pub use run::*;

use std::sync::atomic::{AtomicBool, Ordering};

use attn_foundation::{config, setting};

use crate::names::names;

pub const ENV_VAR: &str = "ATTN_HEADLESS_TASKS";

/// A task that was not run because headless tasks are off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub caller: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let caller = &self.caller;
        write!(
            to,
            "headless task refused ({caller}): headless tasks are off"
        )
    }
}

impl std::error::Error for Refused {}

pub fn refusal(caller: impl Into<String>) -> Refused {
    Refused {
        caller: caller.into(),
    }
}

names! {
    pub enum Task {
        Classifier = "classifier",
        SessionTitle = "session-title",
        SessionActivity = "session-activity",
        AttentionSupervisor = "attention-supervisor",
        SessionInstructions = "session-instructions",
        PairedSender = "paired-sender",
        EditorRefine = "editor-refine",
    }
}

static STORED_OFF: AtomicBool = AtomicBool::new(false);

pub fn set_stored_enabled(enabled: bool) {
    STORED_OFF.store(!enabled, Ordering::SeqCst);
}

pub fn enabled() -> bool {
    resolve().0
}

pub fn describe() -> String {
    match resolve() {
        (true, _) => "on".into(),
        (false, source) => format!("off ({source})"),
    }
}

/// Whether tasks run, and what says so.
fn resolve() -> (bool, &'static str) {
    if let Some(on) = parse_switch(&config::env(ENV_VAR)) {
        return (on, ENV_VAR);
    }
    match STORED_OFF.load(Ordering::SeqCst) {
        true => (false, &setting::HEADLESS_TASKS_ENABLED.key),
        false => (true, "default"),
    }
}

/// What the environment says in place of the setting, as it is written there.
pub fn environment_override() -> Option<String> {
    let raw = config::env(ENV_VAR).trim().to_string();
    parse_switch(&raw).map(|_| raw)
}

pub fn parse_switch(raw: &str) -> Option<bool> {
    match raw.to_lowercase().trim() {
        "on" | "1" | "true" | "yes" | "enabled" => Some(true),
        "off" | "0" | "false" | "no" | "disabled" => Some(false),
        _ => None,
    }
}
