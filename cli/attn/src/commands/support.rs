use super::{Run, Stop};
use crate::client::{Client, SendError};
use attn::go::flag::{Flag, FlagDefault, FlagError, FlagSet};
use attn_protocol::CallerSessionMessage;
use std::fmt::Write as _;
use std::fs::File;
use std::io::Read as _;

const DAEMON_ERROR_PREFIX: &str = "daemon error: ";

#[allow(clippy::cast_precision_loss)]
pub fn format_bytes(bytes: i64) -> String {
    if bytes < 1000 {
        format!("{bytes} B")
    } else if bytes < 1_000_000 {
        format!("{:.1} KB", bytes as f64 / 1000.0)
    } else if bytes < 1_000_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else {
        format!("{:.1} GB", bytes as f64 / 1_000_000_000.0)
    }
}

pub const fn bool_flag(name: &'static str) -> Flag<'static> {
    Flag {
        name,
        default: FlagDefault::Bool(false),
        usage: "",
    }
}

pub const fn string_flag(name: &'static str) -> Flag<'static> {
    Flag {
        name,
        default: FlagDefault::String(""),
        usage: "",
    }
}

pub fn has_help_flag(args: &[String]) -> bool {
    args.iter().any(|arg| arg == "-h" || arg == "--help")
}

pub fn parse_flags(
    run: &mut Run<'_>,
    flags: &mut FlagSet<'_>,
    args: &[String],
) -> Result<(), FlagError> {
    let parsed = flags.parse(args);
    if let Err(FlagError::Invalid(message)) = &parsed {
        run.record_flag_error(message);
    }
    parsed
}

pub fn parse_interspersed(
    run: &mut Run<'_>,
    flags: &mut FlagSet<'_>,
    args: &[String],
) -> Result<Vec<String>, FlagError> {
    let mut positionals = Vec::new();
    let mut rest = args.to_vec();
    loop {
        parse_flags(run, flags, &rest)?;
        rest = flags.args().to_vec();
        if rest.is_empty() {
            return Ok(positionals);
        }
        positionals.push(rest.remove(0));
    }
}

pub fn client<'a>(run: &Run<'a>) -> Client<'a> {
    Client::new(run.paths, "", &run.terminal)
}

pub enum SessionLookup {
    Found(String),
    NotShowing(String),
}

pub fn current_session(run: &Run<'_>) -> Result<SessionLookup, SendError> {
    if run.terminal.is_empty() {
        crate::hooks::server_caller_from_env().map_err(SendError::plain)?;
        return Ok(SessionLookup::Found(String::new()));
    }
    let mut message = CallerSessionMessage::new();
    message.caller_id = Some(run.terminal.clone());
    let session = client(run)
        .call(&message)?
        .optional_string("caller_session_id");
    if session.is_empty() {
        return Ok(SessionLookup::NotShowing(format!(
            "terminal {} is not showing a session",
            run.terminal
        )));
    }
    Ok(SessionLookup::Found(session))
}

pub fn daemon_message(error: &SendError) -> String {
    let message = error.to_string();
    match message.strip_prefix(DAEMON_ERROR_PREFIX) {
        Some(stripped) => stripped.to_string(),
        None => message,
    }
}

pub fn parse_or_exit(
    run: &mut Run<'_>,
    flags: &mut FlagSet<'_>,
    args: &[String],
) -> Result<(), Stop> {
    match parse_flags(run, flags, args) {
        Ok(()) => Ok(()),
        Err(error) => {
            eprint!("{}", flags.output());
            Err(Stop(u8::from(error != FlagError::Help) * 2))
        }
    }
}

pub fn or_dash(value: &str) -> String {
    if value.trim().is_empty() {
        "-".to_string()
    } else {
        value.to_string()
    }
}

pub fn new_uuid() -> String {
    let mut bytes = [0_u8; 16];
    File::open("/dev/urandom")
        .and_then(|mut random| random.read_exact(&mut bytes))
        .expect("the kernel provides /dev/urandom");
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let mut text = String::with_capacity(36);
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        let _ = write!(text, "{byte:02x}");
    }
    text
}
