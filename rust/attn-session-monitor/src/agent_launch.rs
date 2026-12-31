//! What an agent's machine needs of its home to start the agent.

use std::time::SystemTime;

use attn_git::foldertrust::Worked;
use attn_harness::Error;
use attn_harness::harness::{self, Kind, Lifetime};
use attn_protocol::ChatPermissionMode;
use attn_terminals::ptybackend::SpawnOptions;
use attn_transcript::prompts::Launch;
use serde::{Deserialize, Serialize};

use crate as monitor;
use crate::moment;

/// What an agent's machine needs of its home to start the agent.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AgentLaunch {
    pub context: Launch,
    #[serde(deserialize_with = "attn_rt::golang::zero_if_null")]
    pub awareness_dirs: Vec<String>,
    pub attn_remembers: bool,
    pub initial_prompt: String,
    #[serde(with = "harness::named_lifetime")]
    pub lifetime: Option<Lifetime>,
    #[serde(with = "harness::named_lifetime")]
    pub previous_lifetime: Option<Lifetime>,
    pub profile: String,
    pub owner: String,
    #[serde(with = "named_kind")]
    pub kind: Kind,
    /// What the home knows of the session, for a machine that has not run it before.
    pub monitor: monitor::Launch,
    pub install_workflow_skill: bool,
    pub require_workflow_skill: bool,
    pub install_attn_stack: bool,
    pub added_terminal: bool,
    pub fresh_cost: bool,
    #[serde(with = "moment")]
    pub started_at: Option<SystemTime>,
    pub worked_folders: Worked,
    pub keeps_failed_start: bool,
    #[serde(skip_serializing_if = "ChatPermissionMode::is_empty")]
    pub permission_mode: ChatPermissionMode,
}

mod named_kind {
    use attn_harness::harness::Kind;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(kind: &Kind, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(kind.as_str())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Kind, D::Error> {
        Ok(Kind::read(&String::deserialize(from)?).unwrap_or_default())
    }
}

impl AgentLaunch {
    pub fn prompted(&self) -> bool {
        !self.initial_prompt.trim().is_empty()
    }

    /// The run that the launch ends with, empty when the harness's server runs the session.
    pub fn run_of(launch: Option<&AgentLaunch>, options: &SpawnOptions) -> String {
        match launch {
            Some(launch) if launch.lifetime != Some(Lifetime::InServer) => {
                options.lifecycle_id.clone()
            }
            _ => String::new(),
        }
    }
}

pub fn decode_agent_launch(raw: Option<&str>) -> Result<Option<AgentLaunch>, Error> {
    let launch = raw.map(serde_json::from_str).transpose();
    launch.map_err(|err| format!("decode agent launch: {err}").into())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde_json::Value;

    use super::*;

    fn assert_kept(sent: &Value, read: &Value, at: &str) {
        match (sent, read) {
            (Value::Object(sent), Value::Object(read)) => {
                for (name, sent) in sent {
                    let read = read.get(name).unwrap_or(&Value::Null);
                    assert_kept(sent, read, &format!("{at}/{name}"));
                }
            }
            (Value::Array(sent), Value::Array(read)) if sent.len() == read.len() => {
                for (index, (sent, read)) in sent.iter().zip(read).enumerate() {
                    assert_kept(sent, read, &format!("{at}/{index}"));
                }
            }
            _ => assert_eq!(read, sent, "{at}"),
        }
    }

    #[test]
    fn a_machine_reads_everything_that_its_home_says_in_a_launch() {
        let launches: HashMap<String, Value> =
            serde_json::from_str(include_str!("../testdata/agent_launch.json")).unwrap();
        let read = |name: &str| {
            let launch = decode_agent_launch(Some(&launches[name].to_string()));
            launch.unwrap().unwrap()
        };
        let full = serde_json::to_value(read("full")).unwrap();
        assert_kept(&launches["full"], &full, "");
        let empty = read("empty");
        assert_eq!(
            serde_json::to_value(&empty).unwrap(),
            serde_json::to_value(AgentLaunch::default()).unwrap()
        );
        assert!(empty.awareness_dirs.is_empty() && !empty.monitor.known);
    }
}
