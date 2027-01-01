use attn_rt::golang;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DaemonRun {
    #[serde(rename = "run", deserialize_with = "golang::zero_if_null")]
    pub id: String,
    #[serde(deserialize_with = "golang::zero_if_null")]
    pub pid: i64,
    #[serde(deserialize_with = "written_time")]
    pub started_at: String,
    /// The `oom_score_adj` that what the user starts through this daemon has, on Linux.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_order: Option<i32>,
}

fn written_time<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    let written = Option::<String>::deserialize(from)?;
    match written {
        None => Ok(String::new()),
        Some(time) if golang::parse_rfc3339(&time).is_some() => Ok(time),
        Some(time) => Err(serde::de::Error::custom(format!(
            "parsing time {} as RFC 3339",
            golang::quote(&time)
        ))),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PreviousEnd {
    #[serde(rename = "previous_end")]
    pub end: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub stop_reason: String,
    #[serde(rename = "previous_run", skip_serializing_if = "String::is_empty")]
    pub run: String,
}

/// The run of this daemon, and how the one before it ended. Set once the daemon starts.
#[derive(Clone, Debug, Default)]
pub struct Run {
    pub this: DaemonRun,
    pub previous: PreviousEnd,
}
