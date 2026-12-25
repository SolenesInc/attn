//! What the built-in harnesses state of themselves, without an adapter that runs.

use attn_harness::harness::{AdapterFacts, CallerEnv, Harness, ID, Kind};
use attn_rt::golang::text;

use crate::{chatdef, claude, codex, opencode};

struct Builtin {
    harness: Harness,
    terminal: Option<AdapterFacts>,
    chat: AdapterFacts,
}

impl Builtin {
    fn adapter(self, kind: Kind) -> Option<AdapterFacts> {
        match kind {
            Kind::Terminal => self.terminal,
            Kind::Chat => Some(self.chat),
        }
    }
}

/// The facts of the adapter that runs a new session of the harness.
pub fn new_session_adapter(id: &str) -> Option<AdapterFacts> {
    let builtin = find(id)?;
    Some(builtin.terminal.unwrap_or(builtin.chat))
}

pub fn adapter(id: &str, kind: Kind) -> Option<AdapterFacts> {
    find(id)?.adapter(kind)
}

pub fn harness(id: &str) -> Option<Harness> {
    Some(find(id)?.harness)
}

pub fn has(id: &str) -> bool {
    find(id).is_some()
}

pub fn ids() -> Vec<ID> {
    let all = builtins().into_iter();
    all.map(|builtin| builtin.harness.id).collect()
}

fn find(id: &str) -> Option<Builtin> {
    let id = text::to_lower(id);
    let mut all = builtins().into_iter();
    all.find(|builtin| builtin.harness.id == id.trim())
}

fn builtins() -> Vec<Builtin> {
    let builtin = |def: &chatdef::Definition| Builtin {
        harness: def.harness.clone(),
        terminal: match &def.id()[..] {
            claude::CLAUDE_ID => Some(claude::facts()),
            codex::CODEX_ID => Some(codex::facts()),
            chatdef::OPEN_CODE_ID => Some(opencode::facts()),
            _ => None,
        },
        chat: def.facts(),
    };
    chatdef::definitions().iter().map(builtin).collect()
}

pub fn caller_envs() -> Vec<CallerEnv> {
    let callers = builtins().into_iter().flat_map(|builtin| {
        let adapters = builtin.terminal.into_iter().chain([builtin.chat]);
        adapters.map(|facts| facts.caller)
    });
    callers
        .filter(|caller| *caller != CallerEnv::default())
        .collect()
}
