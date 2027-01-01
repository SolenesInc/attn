//! Tells an agent which of its programs the kernel ended for their memory. An outpost lets its home tell it.

use std::sync::Arc;

use attn_foundation::sessionref;
use attn_garden::inbox;
use attn_garden::inbox::Item;
use attn_machine::agent_limits::{Hit, Met, said};
use attn_protocol::{AgentMemoryHit, AgentMemoryHitMessage, AgentMemoryMet, SessionID};
use attn_rt::CancelCtx;
use attn_rt::receive::PartError;
use attn_transcript::prompts;
use uuid::Uuid;

use crate::machine_processes::Nothing;
use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const SOURCE: &str = "memory_limit";

// Less than this is not why a program ended, and deleting it would not help.
const WORTH_DELETING: u64 = 100_000_000;

pub fn register(f: &mut Features) {
    f.commands.machine(false, Daemon::receive_memory_hit);
}

#[methods]
impl Daemon {
    pub(super) async fn report_memory_hit(self: &Arc<Self>, hit: Hit, agents: Vec<String>) {
        let largest = hit.largest.as_ref();
        self.logf(&format!(
            "agent limits: the kernel ended {} program(s) of agents {agents:?} (pid {}), the largest {largest:?}, met {:?}",
            hit.count, hit.root, hit.met
        ));
        if agents.is_empty() {
            return;
        }
        let shared = self.limits_now().await.ok().flatten();
        let sessions = self.chat_agent_pids().into_iter().chain(
            (self.backend.shell_pids().into_iter())
                .filter_map(|(terminal, pid)| Some((self.terminals.owner(&terminal)?, pid))),
        );
        let on_server = !sessions.into_iter().any(|(_, pid)| pid == hit.root);
        let report = AgentMemoryHitMessage {
            id: Uuid::new_v4().to_string(),
            hit: AgentMemoryHit {
                session_ids: agents.into_iter().map(SessionID::new).collect(),
                on_server,
                met: match hit.met {
                    Met::Agent => AgentMemoryMet::Agent,
                    Met::Shared => AgentMemoryMet::Shared,
                    Met::Machine => AgentMemoryMet::Machine,
                },
                count: hit.count as i64,
                limit: hit.limit.map(|limit| limit as i64),
                shared_limit: shared.map(|limits| limits.shared as i64),
                program: largest.map(|ended| ended.name.clone()),
                program_memory: largest.map(|ended| ended.memory as i64),
                memory_disks: hit.on_memory_disks as i64,
            },
            ..AgentMemoryHitMessage::new()
        };
        match self.enrollment_status().is_outpost() {
            true => self.enqueue_home_report(report, None),
            false => self.tell_of_memory_hit(report).await,
        }
    }

    async fn receive_memory_hit(
        self: Arc<Self>,
        _: CancelCtx,
        m: AgentMemoryHitMessage,
    ) -> Result<Nothing, PartError> {
        self.tell_of_memory_hit(m).await;
        Ok(Nothing {})
    }

    async fn tell_of_memory_hit(&self, m: AgentMemoryHitMessage) {
        for session in &m.hit.session_ids {
            let item = Item {
                id: format!("{}/{session}", m.id),
                to: self.inbox_address_of(session.as_str()).await,
                kind: inbox::NOTICE.into(),
                text: self.memory_hit_text(&m.hit, session).await,
                hint: String::new(),
                source: SOURCE.into(),
                key: String::new(),
                notice: None,
            };
            if let Err(err) = self.send_to_inbox(item).await {
                self.logf(&format!("agent limits: tell {session} of a hit: {err}"));
            }
        }
    }

    async fn memory_hit_text(&self, hit: &AgentMemoryHit, session: &SessionID) -> String {
        let size = |bytes: Option<i64>| bytes.map(|bytes| said(bytes as u64)).unwrap_or_default();
        let limit = match hit.met {
            AgentMemoryMet::Agent => hit.limit,
            AgentMemoryMet::Shared => hit.shared_limit,
            _ => None,
        };
        let more_helps = hit.met == AgentMemoryMet::Agent && hit.limit < hit.shared_limit;
        let disks = Some(hit.memory_disks).filter(|held| *held as u64 >= WORTH_DELETING);
        let tools = self.session_carries_agent_tools(session.as_str()).await;
        prompts::render_text(
            "memory",
            "hit",
            &[
                ("program", hit.program.as_deref().unwrap_or_default()),
                ("size", &size(hit.program_memory)),
                ("count", &hit.count.to_string()),
                ("several", &(hit.count > 1).to_string()),
                ("limit", &size(limit)),
                ("shared", &(hit.met == AgentMemoryMet::Shared).to_string()),
                ("on_server", &hit.on_server.to_string()),
                ("disks", &size(disks)),
                ("most", &size(hit.shared_limit.filter(|_| more_helps))),
                ("session", &sessionref::short(session.as_str())),
                ("agent_tools", &tools.to_string()),
            ],
        )
    }
}
