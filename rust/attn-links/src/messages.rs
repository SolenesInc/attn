//! What the machines of one home write to each other ahead of what a bridge channel carries.

use std::collections::{BTreeMap, BTreeSet};

use attn_rt::golang::{json, quote, rfc3339_nano, tolerant_text};
use attn_rt::{Clock, Lifetime, gojson};
use attn_terminals::ptybackend::SessionInfo;
use serde::Serialize;

use crate::bridge::{AnswerDeadline, Error, Raw};

// A tripwire: a header holds a machine name.
const MAX_HEADER: usize = 4 << 10;

const TRANSPORT: &str = "tls";

const NO_TIME: &str = "0001-01-01T00:00:00Z";

gojson::from_json! {
    /// What an app has to know at the machine that it runs on. The home checks its hello against them.
    #[derive(Clone, Serialize)]
    pub struct Credentials {
        pub client_token: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        pub browser_host_token: String,
    }
}
gojson::to_json!(Credentials);

gojson::from_json! {
    /// Who makes the call on the machine it comes from.
    #[derive(Serialize)]
    pub struct ForwardRequest {
        pub caller: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        pub caller_profile: String,
    }
}

gojson::to_json!(ForwardRequest);

gojson::from_json! {
    /// The line that a machine writes ahead of the bridge.
    #[derive(Clone, PartialEq, Eq, Serialize)]
    pub struct Header {
        #[serde(skip_serializing_if = "String::is_empty")]
        pub join: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        pub daemon_id: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        pub transport: String,
    }
}
gojson::to_json!(Header);

impl Header {
    /// `join` is the name under which the machine joins, and empty once it has.
    pub fn new(daemon_id: &str, join: &str) -> Header {
        Header {
            join: join.into(),
            daemon_id: daemon_id.into(),
            transport: TRANSPORT.into(),
        }
    }

    pub fn line(&self) -> Result<Vec<u8>, Error> {
        let line = json(self).map_err(|err| Error::new(err.to_string()))?;
        Ok((line + "\n").into_bytes())
    }

    /// Whether the machine speaks the bridge of builds before 2026-12-21, which this daemon does not.
    pub fn over_ssh(&self) -> bool {
        self.transport.is_empty()
    }

    pub async fn read(raw: &mut Raw, life: &Lifetime, clock: &Clock) -> Result<Header, Error> {
        let deadline = AnswerDeadline::start(life, clock, raw.control());
        let reading = |err: Error| err.within("read reverse bridge header");
        let mut line = Vec::new();
        while line.last() != Some(&b'\n') {
            if line.len() > MAX_HEADER {
                return Err(Error::new(format!(
                    "reverse bridge header is longer than {MAX_HEADER} bytes"
                )));
            }
            let mut next = [0];
            raw.read_exact(&mut next).await.map_err(reading)?;
            line.extend(next);
        }
        let header = gojson::parse(&line).map_err(|err| {
            let line = quote(&tolerant_text(&line));
            Error::new(format!("parse reverse bridge header {line}: {err}"))
        })?;
        deadline.met().map_err(reading)?;
        Ok(header)
    }
}

gojson::from_json! {
    /// The terminals of the home's sessions that run on this machine, and whether each other one still does.
    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    pub struct Report {
        pub live: BTreeMap<String, Live>,
        pub probes: BTreeMap<String, Probe>,
        /// The module programs that this machine holds for the home, by the home's name for each start.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        pub programs: Vec<String>,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    pub struct Live {
        pub info: Info,
        pub have_info: bool,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    pub struct Probe {
        pub alive: bool,
        pub error: String,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    pub struct Info {
        #[serde(rename = "SessionID")]
        pub session_id: String,
        pub agent: String,
        #[serde(rename = "CWD")]
        pub cwd: String,
        pub running: bool,
        pub state: String,
        pub title: String,
        pub last_signal: Signal,
        pub has_last_signal: bool,
        pub cols: u16,
        pub rows: u16,
        #[serde(rename = "PID")]
        pub pid: i32,
        pub last_seq: u32,
        pub exit_code: Option<i32>,
        pub exit_signal: Option<String>,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    pub struct Signal {
        pub source: String,
        pub claim: String,
        pub detail: String,
        pub at: String,
    }
}
gojson::to_json!(Report, Live, Probe, Info, Signal);

impl Report {
    /// The terminals that run there, and those that may.
    pub fn running(&self) -> Vec<String> {
        let maybe = self.probes.iter().filter(|(_, probe)| probe.maybe());
        let running: BTreeSet<&String> = (self.live.keys())
            .chain(maybe.map(|(terminal, _)| terminal))
            .collect();
        running.into_iter().cloned().collect()
    }
}

impl Probe {
    /// Whether the terminal runs, or nobody could tell.
    pub fn maybe(&self) -> bool {
        self.alive || !self.error.is_empty()
    }
}

/// Whether one of the terminals runs, or why nobody could tell of one.
pub fn running_among<'a>(probes: impl Iterator<Item = &'a Probe>) -> Result<bool, String> {
    let mut alive = false;
    let mut unknown = None;
    for probe in probes {
        alive |= probe.alive;
        if !probe.error.is_empty() {
            unknown = Some(probe.error.clone());
        }
    }
    unknown.map_or(Ok(alive), Err)
}

impl From<SessionInfo> for Info {
    fn from(info: SessionInfo) -> Info {
        let has_last_signal = info.last_signal.is_some();
        let last_signal = match info.last_signal {
            Some(seen) => Signal {
                source: seen.source,
                claim: seen.claim,
                detail: seen.detail,
                at: rfc3339_nano(seen.at),
            },
            None => Signal {
                at: NO_TIME.into(),
                ..Signal::default()
            },
        };
        Info {
            session_id: info.session_id,
            agent: info.agent,
            cwd: info.cwd,
            running: info.running,
            state: info.state,
            title: info.title,
            last_signal,
            has_last_signal,
            cols: info.cols,
            rows: info.rows,
            pid: info.pid,
            last_seq: info.last_seq,
            exit_code: info.exit_code,
            exit_signal: info.exit_signal,
        }
    }
}

#[cfg(test)]
mod tests {
    //! What machines say to each other, against recorded values.

    use attn_protocol::CopyRow;
    use serde::de::DeserializeOwned;
    use serde_json::Value;

    use super::*;

    fn reread<T: DeserializeOwned + Serialize>(text: &str) -> Value {
        let read: T = gojson::parse(text.as_bytes()).unwrap();
        serde_json::to_value(read).unwrap()
    }

    #[test]
    fn a_machine_of_the_go_build_and_this_one_read_each_others_messages() {
        const PRINTED: &str = include_str!("../testdata/machine_messages.json");
        let printed: BTreeMap<String, [Value; 2]> = serde_json::from_str(PRINTED).unwrap();
        for (name, values) in printed {
            let again = match name.as_str() {
                "app relay" => reread::<Credentials>,
                "forward" => reread::<ForwardRequest>,
                "recover" => reread::<Report>,
                "reverse" => reread::<Header>,
                "copy" => reread::<Vec<CopyRow>>,
                _ => panic!("nothing here reads {name}"),
            };
            for (i, go) in values.iter().enumerate() {
                let rust = again(&go.to_string());
                match i {
                    0 => assert_eq!(rust, again(&rust.to_string()), "{name}, empty"),
                    _ => assert_eq!(&rust, go, "{name}"),
                }
            }
        }
    }
}
