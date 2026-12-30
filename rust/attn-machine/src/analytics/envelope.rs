use std::io::Write;
use std::time::SystemTime;

use attn_rt::golang;
use flate2::Compression;
use flate2::write::GzEncoder;
use serde::de::Error as _;
use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::value::RawValue;

use super::Build;

/// Where a record comes from. An outpost's record that the home ships names its machine too.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Stream(pub String);

impl Stream {
    pub const BUS: &str = "bus";
    pub const APP: &str = "app";
    pub const CLI: &str = "cli";
    pub const SAMPLE: &str = "sample";
    pub const VENT: &str = "vent";
    pub const RUN: &str = "run";

    pub fn on_machine(&self, machine: &str) -> Stream {
        let machine = machine.strip_prefix("h:").unwrap_or(machine);
        Stream(format!("{}_m{machine}", self.0))
    }
}

/// What follows a stream's name in SQL's LIKE to find its records from other machines.
pub const MACHINE_STREAM_LIKE: &str = r"\_m%";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub stream: Stream,
    pub seq: i64,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subject: String,
    #[serde(with = "rfc3339")]
    pub at: SystemTime,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub bytes: i64,
    /// JSON.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "raw_json")]
    pub props: Option<String>,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes a reference to the field"
)]
fn is_zero(bytes: &i64) -> bool {
    *bytes == 0
}

mod rfc3339 {
    use super::*;

    pub fn serialize<S: Serializer>(at: &SystemTime, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&golang::rfc3339_nano(*at))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<SystemTime, D::Error> {
        let at = String::deserialize(from)?;
        let unreadable = || D::Error::custom(format!("{at:?} is not an RFC 3339 time"));
        golang::parse_rfc3339(&at).ok_or_else(unreadable)
    }
}

mod raw_json {
    use super::*;

    pub fn serialize<S: Serializer>(props: &Option<String>, to: S) -> Result<S::Ok, S::Error> {
        let props = golang::compact_json(props.as_deref().unwrap_or("null"));
        let props = RawValue::from_string(props).map_err(S::Error::custom)?;
        props.serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Option<String>, D::Error> {
        let props = Box::<RawValue>::deserialize(from)?;
        Ok(Some(props.get().into()))
    }
}

pub struct Batch {
    pub build: Build,
    pub records: Vec<Record>,
}

/// Gzip of one JSON line for the build and one for each record.
pub fn write_batch(batch: &Batch) -> std::io::Result<Vec<u8>> {
    #[derive(Serialize)]
    struct Header<'a> {
        build: &'a Build,
    }
    let mut lines = GzEncoder::new(Vec::new(), Compression::default());
    let build = &batch.build;
    writeln!(lines, "{}", golang::json(&Header { build })?)?;
    for record in &batch.records {
        writeln!(lines, "{}", golang::json(record)?)?;
    }
    lines.finish()
}
