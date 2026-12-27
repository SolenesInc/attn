use std::time::SystemTime;

use attn_machine::analytics::{Record, Stream, hash_subject, redact};
use attn_rt::golang;
use serde::Serialize;

use crate::prelude::*;
use attnd_base::home::analytics_records::fields_of;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub async fn append_analytics_at(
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
}
