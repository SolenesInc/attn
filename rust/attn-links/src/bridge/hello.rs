use std::sync::Arc;

use attn_foundation::DisplayReason;
use attn_rt::golang::{json, quote};
use attn_rt::{BoxFuture, gojson};
use parking_lot::Mutex;
use serde::Serialize;

use super::error::Error;

const VERSION: i64 = 2;

gojson::from_json! {
    /// Who a daemon says it is.
    #[derive(Clone, PartialEq, Eq, Serialize)]
    pub struct Identity {
        pub daemon_id: String,
        pub name: String,
        pub instance: String,
        pub build: Build,
        #[serde(skip_serializing_if = "String::is_empty")]
        pub home: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        pub home_id: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        pub projects_directory: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        pub machine_id: String,
        #[serde(rename = "move", skip_serializing_if = "Option::is_none")]
        pub moving: Option<MoveState>,
    }

    #[derive(Clone, PartialEq, Eq, Serialize)]
    pub struct MoveState {
        pub id: String,
        pub step: String,
    }

    #[derive(Clone, PartialEq, Eq, Serialize)]
    pub struct Build {
        pub version: String,
        pub source_fingerprint: String,
        pub protocol_version: String,
    }
}
gojson::to_json!(Identity, MoveState, Build);

impl std::fmt::Display for Build {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (source, protocol) = (&self.source_fingerprint, &self.protocol_version);
        write!(
            to,
            "{} (source {source}, protocol {protocol})",
            self.version
        )
    }
}

impl Build {
    /// How the builds of two machines differ, for a person. Two builds of one version differ in what they were made from.
    pub fn against(&self, machine: &str, other: &Build, other_machine: &str) -> String {
        let (own, others) = (&self.version, &other.version);
        match own == others {
            true => format!("{machine} and {other_machine} run different builds of {own}"),
            false => format!("{machine} runs build {own}; {other_machine} runs {others}"),
        }
    }
}

/// The version in a build that is kept as its text.
pub fn version_of(build: &str) -> &str {
    build.split(" (source ").next().unwrap_or(build)
}

pub type AfterSend = Box<dyn FnOnce() -> BoxFuture<()> + Send>;

/// Why a daemon does not take the other as its peer.
#[derive(Default)]
pub struct Refusal {
    pub peer: Option<Identity>,
    pub reason: String,
    pub detail: DisplayReason,
    pub move_id: Option<String>,
    pub err: Option<Arc<dyn std::error::Error + Send + Sync>>,
    after_send: Mutex<Option<AfterSend>>,
}

impl std::fmt::Debug for Refusal {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(to, "Refusal({}: {})", self.reason, self.detail)
    }
}

impl Refusal {
    pub fn new(reason: &str, detail: impl Into<DisplayReason>) -> Refusal {
        Refusal {
            reason: reason.into(),
            detail: detail.into(),
            ..Refusal::default()
        }
    }

    pub fn for_move(mut self, move_id: impl Into<String>) -> Refusal {
        self.move_id = Some(move_id.into());
        self
    }

    /// Runs once the peer has read the refusal, or is gone.
    pub fn after_send(self, run: AfterSend) -> Refusal {
        *self.after_send.lock() = Some(run);
        self
    }

    pub(super) fn from(mut self, peer: &Identity) -> Refusal {
        self.peer = Some(peer.clone());
        self
    }

    pub(super) async fn sent(&self) {
        let run = self.after_send.lock().take();
        if let Some(run) = run {
            run().await;
        }
    }
}

#[derive(Serialize)]
struct Greeting<'a> {
    bridge: i64,
    #[serde(flatten)]
    identity: &'a Identity,
    #[serde(skip_serializing_if = "str::is_empty")]
    host_key: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    refused: Option<Refused>,
}

gojson::from_json! {
    #[derive(Serialize)]
    struct Refused {
        reason: String,
        detail: DisplayReason,
        #[serde(skip_serializing_if = "Option::is_none")]
        move_id: Option<String>,
    }

    struct Head {
        bridge: i64,
        host_key: String,
        refused: Option<Refused>,
    }
}
gojson::to_json!(Refused);

/// The first line that a daemon says on a bridge.
pub(super) fn greeting(
    identity: &Identity,
    host_key: &str,
    refused: Option<&Refusal>,
) -> Result<Vec<u8>, Error> {
    let refused = refused.map(|refusal| Refused {
        reason: refusal.reason.clone(),
        detail: refusal.detail.clone(),
        move_id: refusal.move_id.clone(),
    });
    let greeting = Greeting {
        bridge: VERSION,
        identity,
        host_key,
        refused,
    };
    let line = json(&greeting).map_err(|err| Error::new(err.to_string()))?;
    Ok((line + "\n").into_bytes())
}

#[derive(Debug)]
pub(super) struct Hello {
    bridge: i64,
    pub identity: Identity,
    pub host_key: String,
    pub refused: Option<Refusal>,
}

impl Hello {
    pub fn read(line: &[u8]) -> Result<Hello, Error> {
        let words = |err: serde_json::Error| Error::new(err.to_string());
        let head: Head = gojson::parse(line).map_err(words)?;
        let identity: Identity = gojson::parse(line).map_err(words)?;
        let refused = head.refused.map(|refused| {
            let mut out = Refusal::new(&refused.reason, refused.detail).from(&identity);
            out.move_id = refused.move_id;
            out
        });
        Ok(Hello {
            bridge: head.bridge,
            identity,
            host_key: head.host_key,
            refused,
        })
    }

    pub fn check(&self) -> Result<(), Error> {
        if self.bridge != VERSION {
            return Err(Error::new(format!(
                "bridge version 2 required, received {}; choose Update in Settings → Machines at the home",
                self.bridge
            )));
        }
        if self.identity.daemon_id.is_empty() {
            return Err(Error::new(format!(
                "invalid bridge hello: bridge={}, daemon_id=\"\"",
                self.bridge
            )));
        }
        Ok(())
    }
}

pub(super) fn instance_refusal(home: &Identity, outpost: &Identity) -> Option<Refusal> {
    let home_instance = quote(&home.instance);
    let detail = if outpost.instance.is_empty() {
        format!(
            "outpost {} did not name its instance; choose Update in Settings → Machines at the home before connecting home instance {home_instance}",
            outpost.daemon_id
        )
    } else if home.instance != outpost.instance {
        let instance = quote(&outpost.instance);
        format!("home instance {home_instance} cannot use outpost instance {instance}")
    } else {
        return None;
    };
    Some(Refusal::new("instance", detail).from(outpost))
}

pub(super) fn build_refusal(own: &Identity, peer: &Identity) -> Option<Refusal> {
    if own.build == peer.build {
        return None;
    }
    Some(Refusal::new(
        "build",
        own.build.against(&own.name, &peer.build, &peer.name),
    ))
}
