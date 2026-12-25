//! Records of what the app, the CLI and the daemon itself did, beside those of the event log.

use std::time::SystemTime;

use attn_machine::analytics::{
    CLI_FIELDS, Fields, RUN_FIELDS, Record, Stream, app_fields, hash_subject, redact, sample_fields,
};
use attn_protocol::RecordAnalyticsMessage;
use attn_rt::golang::{self, quote};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::daemon::Daemon;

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

    pub(super) async fn append_analytics_at(
        &self,
        stream: &str,
        name: &str,
        subject: &str,
        at: SystemTime,
        props: &(impl Serialize + Sync),
    ) -> Result<(), String> {
        let encoded =
            golang::json(props).map_err(|err| format!("encode {stream}/{name} props: {err}"))?;
        let secret = self.analytics_secret().await?;
        let record = Record {
            stream: Stream(stream.into()),
            seq: 0,
            name: name.into(),
            subject: hash_subject(&secret, subject),
            at,
            bytes: 0,
            props: redact(&encoded, fields_of(stream, name), &secret),
        };
        let (build, home) = (self.analytics_build(), self.analytics_copy_source());
        let kept = self
            .store
            .append_analytics_stream_record(record, build, secret, &home);
        kept.await
            .map_err(|err| format!("record {stream}/{name}: {err}"))
    }

    pub(super) async fn handle_record_analytics(&self, m: RecordAnalyticsMessage, caller: String) {
        let mut props: Map<String, Value> = m.props.unwrap_or_default().into_iter().collect();
        let mut session = String::new();
        match m.stream.as_str() {
            Stream::APP => {}
            Stream::CLI => {
                session = match caller.is_empty() {
                    true => m.session_id.unwrap_or_default(),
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
        let open = self.store.session(session).await;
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

fn fields_of(stream: &str, name: &str) -> &'static Fields {
    match stream {
        Stream::APP => app_fields(name),
        Stream::CLI => CLI_FIELDS,
        Stream::SAMPLE => sample_fields(name),
        Stream::RUN => RUN_FIELDS,
        _ => &[],
    }
}
