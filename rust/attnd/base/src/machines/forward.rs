use std::error::Error;
use std::fmt;

use attn_foundation::command::{CODE_HOME_UNREACHABLE, Refusal, as_refusal};
use attn_rt::socket::Conn;

/// Why a command did not come back from the home.
#[derive(Debug)]
pub enum HomeForwardError {
    /// Nothing ran.
    Unreachable { home: String, message: String },
    /// It may have run.
    Lost { home: String, message: String },
}

impl fmt::Display for HomeForwardError {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (HomeForwardError::Unreachable { message, .. }
        | HomeForwardError::Lost { message, .. }) = self;
        to.write_str(message)
    }
}

impl Error for HomeForwardError {}

pub const CODE_HOME_LOST: &str = "home_lost";

/// What a caller of the catalog is told about a command that did not come back from the home.
pub fn home_forward_refusal(err: &(dyn Error + 'static)) -> Refusal {
    let (code, fix) = match err.downcast_ref() {
        Some(HomeForwardError::Unreachable { home, .. }) => (
            CODE_HOME_UNREACHABLE,
            format!("Nothing ran. Make the same call again once {home} is reachable."),
        ),
        Some(HomeForwardError::Lost { home, .. }) => (
            CODE_HOME_LOST,
            format!("It may have run. Check its effect at {home} before making the call again."),
        ),
        None => return as_refusal(err),
    };
    Refusal {
        code: code.into(),
        message: err.to_string(),
        fix,
        arguments: false,
    }
}

/// Where the answers of a command go: to its caller, line by line, or together to who asked for them.
pub enum Out<'a> {
    Caller(&'a mut Conn, Option<&'a mut Vec<u8>>),
    Kept(&'a mut Vec<Vec<u8>>),
}
