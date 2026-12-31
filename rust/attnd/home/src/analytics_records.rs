//! Records of what the app, the CLI and the daemon itself did, beside those of the event log.

use attn_machine::analytics::Stream;
use attn_protocol::{RecordAnalyticsMessage, SessionID};
use attn_rt::golang::quote;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub(super) async fn record_analytics(
        &self,
        stream: &str,
        name: &str,
        subject: &str,
        props: &(impl Serialize + Sync),
    ) {
        if !self.analytics_enabled() {
            return;
        }
        let kept = self.append_analytics_at(stream, name, subject, self.clock.wall(), props);
        if let Err(err) = kept.await {
            self.logf(&format!("analytics: {err}"));
        }
    }

    /// Keeps what the daemon itself saw in a session.
    pub async fn record_sample(&self, name: &str, session: &str, props: Value) {
        self.record_analytics(Stream::SAMPLE, name, session, &props)
            .await;
    }

    pub(super) async fn handle_record_analytics(&self, m: RecordAnalyticsMessage, caller: String) {
        let mut props: Map<String, Value> = m.props.unwrap_or_default().into_iter().collect();
        let mut session = String::new();
        match m.stream.as_str() {
            Stream::APP => {}
            Stream::CLI => {
                session = match caller.is_empty() {
                    true => m.session_id.map(SessionID::into_inner).unwrap_or_default(),
                    false => caller,
                };
                self.add_analytics_caller(&mut props, &session).await;
            }
            other => {
                return self.logf(&format!(
                    "analytics: record_analytics refused stream {}: use app or cli",
                    quote(other)
                ));
            }
        }
        self.record_analytics(&m.stream, &m.name, &session, &props)
            .await;
    }

    async fn add_analytics_caller(&self, props: &mut Map<String, Value>, session: &str) {
        if session.is_empty() {
            props.insert("caller".into(), json!("human"));
            return;
        }
        props.insert("caller".into(), json!("agent"));
        let open = self
            .store
            .across_profiles("analytics caller enrichment reads session harness by id")
            .session(session)
            .await;
        let harness = match open {
            Some(session) => Some(session.agent),
            None => {
                let profile = self.session_profile_owner(session).await;
                let closed = self.store.for_profile(&profile);
                let closed = closed.session_ledger_entry(session).await;
                closed.map(|closed| closed.agent)
            }
        };
        if let Some(harness) = harness {
            props.insert("harness".into(), json!(harness));
        }
    }
}
