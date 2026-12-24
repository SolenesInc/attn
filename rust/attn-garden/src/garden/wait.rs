use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_foundation::protocol::parse_duration;
use attn_foundation::who::{Actor, Party};
use attn_protocol::go_values::{REFUSAL_INVALID_INPUT, REFUSAL_LIMIT};
use attn_protocol::{SeedWaitConditionKind, SeedWaitEndCause};
use attn_rt::gojson::{from_json, is_default, to_json};
use attn_rt::golang::{self, quote};
use serde::de::Error;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{Refusable, refuse, validate_id};

/// A time as Go's time.Time is stored in JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Moment(pub SystemTime);

impl Default for Moment {
    fn default() -> Moment {
        Moment(golang::zero_time())
    }
}

impl Serialize for Moment {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&golang::rfc3339_nano(self.0))
    }
}

impl<'de> Deserialize<'de> for Moment {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Moment, D::Error> {
        let text = String::deserialize(from)?;
        let at = golang::parse_rfc3339(&text);
        at.map(Moment)
            .ok_or_else(|| Error::custom(format!("{} is not an RFC3339 time", quote(&text))))
    }
}

from_json! {
    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct Wait {
        pub note: String,
        pub deadline: Moment,
        pub conditions: Vec<WaitCondition>,
        pub set_at: Moment,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub set_by: Option<Actor> as "golang::none_if_empty",
    }

    #[derive(Clone, PartialEq, Eq, serde::Serialize)]
    pub struct WaitCondition {
        pub kind: SeedWaitConditionKind,
        pub target: String,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct WaitEnd {
        pub at: Moment,
        pub cause: SeedWaitEndCause,
        #[serde(skip_serializing_if = "is_default")]
        pub detail: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub woke: Option<Party> as "golang::none_if_empty",
    }
}
to_json!(Wait, WaitCondition, WaitEnd);

pub const WAIT_SEED_CLOSES: &str = "seed_closes";
pub const WAIT_PULL_REQUEST: &str = "pull_request";

pub const WAIT_WAKE_KEY: &str = "wait-deadline";

pub const WAIT_END_DEADLINE: &str = "deadline";
pub const WAIT_END_CONDITION: &str = "condition";
pub const WAIT_END_MESSAGE: &str = "message";
pub const WAIT_END_ANSWER: &str = "answer";
pub const WAIT_END_NEWS: &str = "news";
pub const WAIT_END_CANCELED: &str = "canceled";
pub const WAIT_END_SEED_CLOSED: &str = "seed_closed";
pub const WAIT_END_NEW_TENDER: &str = "new_tender";
pub const WAIT_END_WAKE_NOW: &str = "wake_now";

pub const MAX_WAIT_NOTE_BYTES: usize = 8 << 10;

#[derive(Debug, Clone, Default)]
pub struct WaitRequest {
    pub note: String,
    /// The deadline as a time, or empty.
    pub at: String,
    /// The deadline as a duration from now, or empty.
    pub within: String,
    pub seed_closes: Vec<String>,
    pub pull_requests: Vec<String>,
}

pub fn parse_wait(
    seed_id: &str,
    request: &WaitRequest,
    set_by: Option<Actor>,
    now: SystemTime,
) -> Refusable<Wait> {
    let note = request.note.trim();
    if note.is_empty() {
        return refuse(
            REFUSAL_INVALID_INPUT,
            format!(
                "a wait needs a note saying what to do when it ends: {{attn seed wait {seed_id} -m \"<what to do next>\" --in 2h}}"
            ),
        );
    }
    if note.len() > MAX_WAIT_NOTE_BYTES {
        return refuse(
            REFUSAL_LIMIT,
            format!(
                "that wait note is {} bytes and the limit is {MAX_WAIT_NOTE_BYTES}; put the detail on the seed with {{attn seed note}} and point the note at it",
                note.len()
            ),
        );
    }
    let deadline = deadline(seed_id, request.at.trim(), request.within.trim(), now)?;
    let mut conditions = Vec::new();
    for target in &request.seed_closes {
        let target = target.trim();
        validate_id(target)?;
        if target == seed_id {
            return refuse(
                REFUSAL_INVALID_INPUT,
                format!(
                    "{seed_id} cannot wait for itself to close; a seed's own harvest ends its wait"
                ),
            );
        }
        conditions.push(WaitCondition {
            kind: WAIT_SEED_CLOSES.into(),
            target: target.into(),
        });
    }
    let pull_requests = request.pull_requests.iter().map(|id| WaitCondition {
        kind: WAIT_PULL_REQUEST.into(),
        target: id.clone(),
    });
    conditions.extend(pull_requests);
    Ok(Wait {
        note: note.into(),
        deadline,
        conditions,
        set_at: Moment(now),
        set_by,
    })
}

/// A person may write the hour with one digit, which `time.Parse` takes.
fn parse_time(at: &str) -> Option<SystemTime> {
    match at.as_bytes() {
        [_, _, _, _, _, _, _, _, _, _, b'T', b'0'..=b'9', b':', ..] => {
            golang::parse_rfc3339(&format!("{}0{}", &at[..11], &at[11..]))
        }
        _ => golang::parse_rfc3339(at),
    }
}

fn deadline(seed_id: &str, at: &str, within: &str, now: SystemTime) -> Refusable<Moment> {
    let when = match (at, within) {
        ("", "") => {
            return refuse(
                REFUSAL_INVALID_INPUT,
                format!(
                    "a wait needs a deadline, the time it ends if nothing ends it first: {{attn seed wait {seed_id} --in 2h -m \"…\"}}, or pass {{at}} with an RFC3339 time"
                ),
            );
        }
        ("", within) => {
            let nanos = parse_duration(within).ok().filter(|nanos| *nanos > 0);
            let Some(nanos) = nanos else {
                return refuse(
                    REFUSAL_INVALID_INPUT,
                    format!(
                        "{{in}} takes a positive duration such as 20m, 2h30m or 7d, got {}",
                        quote(within)
                    ),
                );
            };
            now + Duration::from_nanos(nanos.unsigned_abs())
        }
        (at, "") => {
            let Some(when) = parse_time(at) else {
                return refuse(
                    REFUSAL_INVALID_INPUT,
                    format!(
                        "{{at}} takes an RFC3339 time such as 2026-11-04T14:20:00Z, got {}",
                        quote(at)
                    ),
                );
            };
            if when <= now {
                return refuse(
                    REFUSAL_INVALID_INPUT,
                    format!("{{at}} {at} has already passed"),
                );
            }
            when
        }
        _ => {
            return refuse(REFUSAL_INVALID_INPUT, "pass {in} or {at}, not both");
        }
    };
    let seconds = when
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    Ok(Moment(UNIX_EPOCH + Duration::from_secs(seconds)))
}

impl Wait {
    pub fn seeds_awaited(&self) -> Vec<&str> {
        self.targets(WAIT_SEED_CLOSES)
    }

    pub fn pull_requests_awaited(&self) -> Vec<&str> {
        self.targets(WAIT_PULL_REQUEST)
    }

    fn targets(&self, kind: &str) -> Vec<&str> {
        let conditions = self.conditions.iter();
        let of_kind = conditions.filter(|condition| condition.kind == kind);
        of_kind.map(|condition| &condition.target[..]).collect()
    }
}
