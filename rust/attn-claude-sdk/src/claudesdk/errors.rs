use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::opt::{Raw, Record, is_false, present_raw, to_raw, zero};

/// An error as the SDK's caller sees it, without its message text.
#[derive(Debug, Clone)]
pub struct ErrorKind {
    pub name: &'static str,
    pub instance_of: &'static str,
    pub fields: Record<Raw>,
}

impl ErrorKind {
    fn new(name: &'static str) -> ErrorKind {
        ErrorKind {
            name,
            instance_of: "",
            fields: Record::new(),
        }
    }

    fn with(mut self, key: &str, value: serde_json::Value) -> ErrorKind {
        self.fields.push(key, to_raw(&value));
        self
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ClaimError {
    #[serde(deserialize_with = "zero")]
    pub reason: String,
    #[serde(deserialize_with = "zero", skip_serializing_if = "String::is_empty")]
    pub message: String,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub refused: bool,
    /// The Claimed of a session that the CLI did bind, when what failed is an option sent beside it.
    #[serde(
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub claim: Option<Raw>,
}

impl PartialEq for ClaimError {
    fn eq(&self, other: &ClaimError) -> bool {
        let claim = |e: &ClaimError| e.claim.as_ref().map(|c| c.get().to_string());
        (&self.reason, &self.message, self.refused)
            == (&other.reason, &other.message, other.refused)
            && claim(self) == claim(other)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExitError {
    pub code: Option<i64>,
    pub signal: String,
    pub stderr: String,
    pub from_result: bool,
    pub startup_failure_reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    ExecutableNotFound {
        path: String,
    },
    LaunchFailed {
        cwd: String,
    },
    Option {
        option: String,
        reason: String,
    },
    SkillName {
        option: String,
        reason: String,
    },
    Control {
        message: String,
        code: String,
    },
    Closed,
    Aborted,
    InitializeTimeout {
        hooks_open: usize,
        mark: String,
        mark_age_ms: Option<i64>,
    },
    Exit(Box<ExitError>),
    Type,
    StreamItem,
    McpServersNotApplied,
    SettingsNotApplied,
    HooksNotApplied,
    TooOld {
        found: String,
        floor: String,
    },
    UnknownHookCallback {
        callback_id: String,
    },
    Claim(ClaimError),
    ClaimHookSettings {
        key: String,
    },
    State {
        schema: i64,
        reason: String,
    },
    NotBegun,
    NotPorted,
    Other(String),
}

impl Error {
    /// Says it rejects a call the CLI ended without answering, and is no refusal.
    pub fn unanswered(&self) -> bool {
        matches!(self, Error::Closed | Error::Exit(_) | Error::Aborted)
    }

    pub fn kind(&self) -> Option<ErrorKind> {
        let kind = match self {
            Error::ExecutableNotFound { .. } => ErrorKind::new("ReferenceError")
                .with("errorClass", json!("executable_not_found"))
                .with("code", json!("ENOENT")),
            Error::LaunchFailed { .. } => ErrorKind::new("ReferenceError")
                .with("errorClass", json!("executable_launch_failed"))
                .with("code", json!("ENOENT")),
            Error::SkillName { .. } | Error::ClaimHookSettings { .. } => {
                ErrorKind::new("TelemetrySafeError")
            }
            Error::McpServersNotApplied => ErrorKind::new("TelemetrySafeError"),
            Error::SettingsNotApplied | Error::HooksNotApplied => ErrorKind::new("Error"),
            Error::Control { .. } => {
                ErrorKind::new("Error").with("errorClass", json!("control_request_failed"))
            }
            Error::Closed => ErrorKind::new("Error").with("transportError", json!("query_closed")),
            Error::Aborted => {
                let mut kind = ErrorKind::new("Error").with("errorClass", json!("aborted"));
                kind.instance_of = "AbortError";
                kind
            }
            Error::InitializeTimeout {
                hooks_open,
                mark,
                mark_age_ms,
            } => {
                let mark = if mark.is_empty() { "none" } else { mark };
                let kind = ErrorKind::new("Error")
                    .with("errorClass", json!("initialize_timeout"))
                    .with("startupHooksOpen", json!(hooks_open))
                    .with("startupMark", json!(mark));
                match mark_age_ms {
                    Some(age) => kind.with("startupMarkAgeMs", json!(age)),
                    None => kind,
                }
            }
            Error::Exit(exit) if exit.from_result => {
                let kind = ErrorKind::new("Error").with("errorClass", json!("error_result"));
                if exit.startup_failure_reason.is_empty() {
                    kind
                } else {
                    kind.with("startupFailureReason", json!(exit.startup_failure_reason))
                }
            }
            Error::Exit(exit) => {
                let kind =
                    ErrorKind::new("Error").with("errorClass", json!("process_exited_nonzero"));
                match exit.code {
                    Some(code) => kind.with("exitCode", json!(code)),
                    None => kind,
                }
            }
            Error::Type | Error::StreamItem => ErrorKind::new("TypeError"),
            Error::Claim(claim) => {
                let name = match claim.claim {
                    Some(_) => "TelemetrySafeError",
                    None => "Error",
                };
                let mut kind = ErrorKind::new(name).with("reason", json!(claim.reason));
                if claim.refused {
                    kind = kind.with("errorClass", json!("control_request_failed"));
                }
                if let Some(claimed) = &claim.claim {
                    kind.fields.push("claim", claimed.clone());
                }
                kind
            }
            Error::Option { .. }
            | Error::TooOld { .. }
            | Error::UnknownHookCallback { .. }
            | Error::State { .. }
            | Error::NotBegun
            | Error::NotPorted
            | Error::Other(_) => return None,
        };
        Some(kind)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::ExecutableNotFound { path } => {
                write!(f, "claudesdk: Claude Code executable not found at {path}")
            }
            Error::LaunchFailed { cwd } => write!(
                f,
                "claudesdk: cannot start Claude Code in {cwd}, which does not exist"
            ),
            Error::Option { option, reason } | Error::SkillName { option, reason } => {
                write!(f, "claudesdk: {option}: {reason}")
            }
            Error::Control { message, .. } => {
                write!(f, "claudesdk: the CLI refused the request: {message}")
            }
            Error::Closed => f.write_str("claudesdk: query closed before its answer arrived"),
            Error::Aborted => f.write_str("claudesdk: the query was aborted"),
            Error::InitializeTimeout { .. } => f.write_str(
                "claudesdk: Claude Code did not answer initialize within the startup budget",
            ),
            Error::Exit(exit) => match exit.code {
                Some(code) => write!(f, "claudesdk: Claude Code exited with code {code}"),
                None => write!(f, "claudesdk: Claude Code was ended by {}", exit.signal),
            },
            Error::Type => {
                f.write_str("claudesdk: Claude Code wrote a JSON line that is not an object")
            }
            Error::StreamItem => f.write_str(
                "claudesdk: a control_request cannot be sent as a prompt stream item",
            ),
            Error::McpServersNotApplied => f.write_str(
                "claudesdk: Claude Code did not confirm it applied the mcpServers sent in initialize",
            ),
            Error::SettingsNotApplied => f.write_str(
                "claudesdk: Claude Code did not confirm it applied the settings sent in initialize",
            ),
            Error::HooksNotApplied => f.write_str(
                "claudesdk: Claude Code did not confirm it applies the onFailure: 'block' hooks sent in initialize",
            ),
            Error::TooOld { found, floor } => write!(
                f,
                "Claude Code {found} is older than {floor}, the oldest that attn drives. Run claude update."
            ),
            Error::UnknownHookCallback { callback_id } => {
                write!(f, "No hook callback found for ID: {callback_id}")
            }
            Error::Claim(claim) if claim.message.is_empty() => f.write_str(&claim.reason),
            Error::Claim(claim) => f.write_str(&claim.message),
            Error::ClaimHookSettings { key } => write!(
                f,
                "claudesdk: a claim's settings cannot carry {key}; give it to prewarm() in Options.settings"
            ),
            Error::State { schema, reason } => {
                write!(f, "claudesdk: state schema {schema}: {reason}")
            }
            Error::NotBegun => f.write_str("claudesdk: the state was not made by Begin"),
            Error::NotPorted => f.write_str("claudesdk: not ported yet"),
            Error::Other(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {}
