//! Every harness that attn itself knows, with its adapters.

use std::sync::Arc;

use attn_adapters::chatdef::{Definition, OPEN_CODE_ID, Protocol, definitions};
use attn_adapters::claude::ClaudeHarness;
use attn_adapters::{claude, codex, opencode};
use attn_harness::harness::{Adapter, ChatAdapter, Harness, Host};

use crate::chat::Deps;
use crate::{acp, attnx, streamjson};

pub use attn_adapters::claude::identity as claude_identity;

/// The harnesses. host gives the daemon as the owner of that name sees it.
pub fn all(host: &dyn Fn(&str) -> Arc<dyn Host>, chats: &Deps) -> Vec<Harness> {
    let terminal = |id: &str| -> Option<Arc<dyn Adapter>> {
        match id {
            claude::CLAUDE_ID => Some(Arc::new(ClaudeHarness::new(host("")))),
            codex::CODEX_ID => Some(codex::new(host)),
            OPEN_CODE_ID => Some(opencode::new(host)),
            _ => None,
        }
    };
    let harness = |def: &Definition| {
        let terminal = terminal(def.id());
        Harness {
            chat: Some(chat_adapter(
                def,
                terminal.clone(),
                host(def.id()),
                chats.clone(),
            )),
            terminal,
            ..def.harness.clone()
        }
    };
    definitions().iter().map(harness).collect()
}

fn chat_adapter(
    def: &Definition,
    terminal: Option<Arc<dyn Adapter>>,
    host: Arc<dyn Host>,
    chats: Deps,
) -> Arc<dyn ChatAdapter> {
    let def = def.clone();
    match def.protocol {
        Protocol::Acp => acp::new(def, terminal, host, chats),
        Protocol::StreamJson => streamjson::new(def, host, chats),
        Protocol::AttnxServe => attnx::new(def, host, chats),
    }
}
