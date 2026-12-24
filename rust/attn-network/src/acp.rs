//! The Agent Client Protocol: JSON-RPC lines between attn and an agent.

mod types;

use std::fmt::{Display, Formatter};

use attn_rt::golang::tolerant_text;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::value::RawValue;

use crate::json::{self, Raw, record};

pub use types::*;

/// A number or a string, kept as it was sent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Id(String);

impl Id {
    pub fn number(n: i64) -> Id {
        Id(n.to_string())
    }

    pub fn as_number(&self) -> Option<i64> {
        self.0.parse().ok()
    }
}

impl Display for Id {
    fn fmt(&self, to: &mut Formatter<'_>) -> std::fmt::Result {
        to.write_str(&self.0)
    }
}

impl Serialize for Id {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        if self.0.is_empty() {
            return Err(serde::ser::Error::custom("acp: empty id"));
        }
        RawValue::from_string(self.0.clone())
            .map_err(serde::ser::Error::custom)?
            .serialize(to)
    }
}

impl<'de> Deserialize<'de> for Id {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Id, D::Error> {
        let raw = Box::<RawValue>::deserialize(from)?;
        let id = raw.get();
        if id.starts_with(|c: char| c == '"' || c == '-' || c.is_ascii_digit()) {
            return Ok(Id(id.into()));
        }
        Err(serde::de::Error::custom(format!(
            "acp: id {id} is neither a number nor a string"
        )))
    }
}

record! {
    Message {
        jsonrpc: String = "jsonrpc",
        id: Option<Id> = "id" skip_serializing_if,
        method: String = "method" skip_serializing_if,
        params: Raw = "params" skip_serializing_if,
        result: Raw = "result" skip_serializing_if,
        error: Option<Error> = "error" skip_serializing_if,
    }

    Error {
        code: i64 = "code",
        message: String = "message",
        data: Raw = "data" skip_serializing_if,
    }
}

impl Display for Error {
    fn fmt(&self, to: &mut Formatter<'_>) -> std::fmt::Result {
        write!(to, "acp: error {}: {}", self.code, self.message)
    }
}

impl std::error::Error for Error {}

/// Why a reply has no result.
#[derive(Clone, Debug, PartialEq)]
pub enum NoResult {
    Refused(Error),
    Unreadable(String),
}

impl Display for NoResult {
    fn fmt(&self, to: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            NoResult::Refused(error) => error.fmt(to),
            NoResult::Unreadable(why) => to.write_str(why),
        }
    }
}

impl std::error::Error for NoResult {}

impl Message {
    pub fn is_request(&self) -> bool {
        !self.method.is_empty() && self.id.is_some()
    }

    pub fn is_notification(&self) -> bool {
        !self.method.is_empty() && self.id.is_none()
    }

    pub fn is_response(&self) -> bool {
        self.method.is_empty() && self.id.is_some()
    }

    pub fn parse(line: &[u8]) -> Result<Message, String> {
        let message: Message = json::read_object(line).map_err(|err| format!("acp: {err}"))?;
        if message.method.is_empty() && message.id.is_none() {
            let start: String = tolerant_text(line).chars().take(200).collect();
            return Err(format!(
                "acp: line is no request, notification or response: {start}"
            ));
        }
        Ok(message)
    }

    pub fn decode_params<T: DeserializeOwned + Default>(&self) -> Result<T, String> {
        if self.params.is_missing() {
            return Ok(T::default());
        }
        self.params.read()
    }

    pub fn decode_result<T: DeserializeOwned + Default>(&self) -> Result<T, NoResult> {
        match &self.error {
            Some(error) => Err(NoResult::Refused(error.clone())),
            None => self.result.read().map_err(NoResult::Unreadable),
        }
    }
}

const VERSION: &str = "2.0";

#[derive(Serialize)]
struct Asked<'a, T> {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<i64>,
    jsonrpc: &'a str,
    method: &'a str,
    params: T,
}

#[derive(Serialize)]
struct Answered<'a, T> {
    id: &'a Id,
    jsonrpc: &'a str,
    result: T,
}

#[derive(Serialize)]
struct Refused<'a> {
    error: Error,
    id: &'a Id,
    jsonrpc: &'a str,
}

pub fn request(id: i64, method: &str, params: &impl Serialize) -> Result<String, String> {
    json::write(&Asked {
        id: Some(id),
        jsonrpc: VERSION,
        method,
        params,
    })
}

pub fn notification(method: &str, params: &impl Serialize) -> Result<String, String> {
    json::write(&Asked {
        id: None,
        jsonrpc: VERSION,
        method,
        params,
    })
}

pub fn result(id: &Id, value: &impl Serialize) -> Result<String, String> {
    json::write(&Answered {
        id,
        jsonrpc: VERSION,
        result: value,
    })
}

pub fn error_reply(id: &Id, code: i64, message: &str) -> Result<String, String> {
    let error = Error {
        code,
        message: message.into(),
        data: Raw::default(),
    };
    json::write(&Refused {
        error,
        id,
        jsonrpc: VERSION,
    })
}
