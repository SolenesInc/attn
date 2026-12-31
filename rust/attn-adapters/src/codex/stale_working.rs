//! A terminal whose Codex still claims to work after its conversation has ended the turn.

use std::sync::Arc;
use std::time::Duration;

use attn_harness::harness::Turn;
use attn_network::codexshared::{CallError, Client, WORKING_CHECK_TIMER};
use attn_network::json::Raw;
use attn_rt::gojson;
use serde_json::json;

use super::shared::{CodexShared, ask, read_thread};

/// A healthy TUI and its server agree within 103 ms of a turn starting and 30 ms of it ending, measured on Codex 0.164.0.
const WORKING_CHECK_AFTER: Duration = Duration::from_secs(5);

gojson::from_json! {
    struct BackgroundTerminals {
        data: Vec<Raw>,
    }
}

impl CodexShared {
    pub async fn check_working_soon(self: &Arc<Self>, session: &str) {
        if !self.launched_shared(session).await {
            return;
        }
        let (shared, session) = (self.clone(), session.to_string());
        let (life, clock) = (self.host.life(), self.host.clock());
        let checking =
            life.after_func(clock, WORKING_CHECK_TIMER, WORKING_CHECK_AFTER, move || {
                Box::pin(async move { shared.check_working(&session).await })
            });
        checking.detach();
    }

    pub(super) async fn check_working(self: &Arc<Self>, session: &str) {
        let shown = self.host.sessions().get(session).await;
        let Some(shown) = shown.filter(|_| self.terminal_claims_working(session)) else {
            return;
        };
        let link = self.server(shown.profile_id.as_str());
        let Some(client) = link.state.client() else {
            return;
        };
        let conversation = self.conversation(session).await;
        match self.idle_alone(&client, &conversation).await {
            Ok(true) => {}
            Ok(false) => return,
            Err(err) => {
                return self.logf(&format!(
                    "checking the working terminal of session {session}: {err}"
                ));
            }
        }
        let (shared, session) = (self.clone(), session.to_string());
        link.state.events.run(&*self.host, async move {
            if shared.terminal_claims_working(&session)
                && !shared.mcp_server_starting(&conversation)
            {
                shared.report(&session, &shown, Turn::Ended).await;
            }
        });
    }

    pub(super) fn terminal_claims_working(&self, session: &str) -> bool {
        let evidence = self.host.sessions().evidence(session);
        evidence.is_some_and(|evidence| evidence.terminal_claims_working)
    }

    pub(super) fn follows_server(&self, session: &str) -> bool {
        let evidence = self.host.sessions().evidence(session);
        evidence.is_some_and(|evidence| evidence.follows_server)
    }

    /// Whether the conversation runs no turn, and no terminal in the background.
    async fn idle_alone(&self, client: &Client, conversation: &str) -> Result<bool, CallError> {
        let life = self.host.life().ctx();
        let thread = read_thread(life, client, conversation).await?;
        if thread.status.kind != "idle" {
            return Ok(false);
        }
        let params = json!({"threadId": conversation});
        let method = "thread/backgroundTerminals/list";
        let terminals: BackgroundTerminals = ask(life, client, method, &params).await?;
        Ok(terminals.data.is_empty())
    }
}
