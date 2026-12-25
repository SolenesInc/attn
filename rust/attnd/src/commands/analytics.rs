//! What this invocation was and how it ended, told to the daemon as the process exits.

use std::collections::BTreeMap;
use std::sync::Mutex;

use attn::go::flag::{FlagError, FlagSet};
use serde_json::Value;

use super::errprint;
use crate::client::{Client, last_refusal};
use crate::isolation;

pub const UNKNOWN_COMMAND: &str = "unknown_command";
pub const UNKNOWN_FLAG: &str = "unknown_flag";
const MISSING_VALUE: &str = "missing_value";
pub const INVALID_VALUE: &str = "invalid_value";
const USAGE: &str = "usage";
const REFUSED: &str = "refused";
const FAILED: &str = "failed";

struct Invocation {
    path: String,
    usage_error: Option<&'static str>,
    unrecorded: bool,
}

static INVOCATION: Mutex<Invocation> = Mutex::new(Invocation {
    path: String::new(),
    usage_error: None,
    unrecorded: false,
});

pub fn set_command_path(path: &str) {
    INVOCATION.lock().unwrap().path = path.into();
}

/// Names the subcommand, unless it is a word of the user's that no command has.
pub fn set_command_path_in(group: &str, word: &str, known: &[&str]) {
    if known.contains(&word) {
        set_command_path(&format!("{group} {word}"));
    }
}

pub fn command_path() -> String {
    let path = INVOCATION.lock().unwrap().path.clone();
    if path.is_empty() { "attn".into() } else { path }
}

pub fn leave_invocation_unrecorded() {
    INVOCATION.lock().unwrap().unrecorded = true;
}

pub fn record_usage_error(path: &str, kind: &'static str) {
    let mut invocation = INVOCATION.lock().unwrap();
    invocation.path = path.into();
    invocation.usage_error = Some(kind);
}

/// Records the invocation and ends the process. Where Go calls os.Exit itself, call std::process::exit.
pub fn exit(code: i32) -> ! {
    record_invocation(code);
    std::process::exit(code)
}

fn record_invocation(code: i32) {
    let (unrecorded, usage_error) = {
        let invocation = INVOCATION.lock().unwrap();
        (invocation.unrecorded, invocation.usage_error)
    };
    if unrecorded || isolation::check_command().is_err() {
        return;
    }
    let mut props = BTreeMap::from([
        ("ok".to_string(), Value::from(code == 0)),
        ("exit_code".to_string(), Value::from(code)),
    ]);
    let kind = match (usage_error, last_refusal()) {
        (Some(kind), _) => Some(kind),
        (None, _) if code == 0 => None,
        (None, Some(refusal)) => {
            props.insert("refusal".into(), refusal.into());
            Some(REFUSED)
        }
        (None, None) if code == 2 => Some(USAGE),
        (None, None) => Some(FAILED),
    };
    if let Some(kind) = kind {
        props.insert("error_kind".into(), kind.into());
    }
    let _ = Client::new().record_analytics("cli", &command_path(), props);
}

/// What a flag that does not parse does, beside recording it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OnFlagError {
    /// Go's ContinueOnError with its output discarded: the caller says what is wrong.
    Return,
    /// Go's ExitOnError: the usage goes to stderr and the process ends.
    Exit,
}

pub fn parse_flags(
    flags: &mut FlagSet<'_>,
    args: &[String],
    on_error: OnFlagError,
) -> Result<(), FlagError> {
    let Err(err) = flags.parse(args) else {
        return Ok(());
    };
    if let FlagError::Invalid(message) = &err {
        record_usage_error(&command_path(), flag_error_kind(message));
    }
    if on_error == OnFlagError::Exit {
        errprint!("{}", flags.output());
        exit(if err == FlagError::Help { 0 } else { 2 });
    }
    Err(err)
}

fn flag_error_kind(message: &str) -> &'static str {
    if message.starts_with("flag provided but not defined") {
        UNKNOWN_FLAG
    } else if message.starts_with("flag needs an argument") {
        MISSING_VALUE
    } else {
        INVALID_VALUE
    }
}
