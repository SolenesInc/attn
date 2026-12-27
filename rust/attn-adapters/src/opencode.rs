mod api;
mod caller;
mod conversation;
mod events;
mod harness;
mod oneshot;
mod server;
#[cfg(test)]
mod tests;
mod transcript;
mod view;

pub(crate) use caller::attn_server;
pub use harness::{facts, new};

use attn_harness::{Error, cause};

/// The failures that a caller tells apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Known {
    NotFound,
    Off,
    NoProfile,
    Stopping,
    Stale,
    NestingTooDeep,
}

impl std::fmt::Display for Known {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str(match self {
            Known::NotFound => "not found",
            Known::Off => {
                "OpenCode terminals are off; turn on opencode_terminal_enabled to run them"
            }
            Known::NoProfile => "an OpenCode conversation belongs to a profile, and none was named",
            Known::Stopping => "attn is stopping",
            Known::Stale => {
                "this report comes from an OpenCode interface attn has since relaunched"
            }
            Known::NestingTooDeep => "conversation nests deeper than allowed",
        })
    }
}

impl std::error::Error for Known {}

fn is(err: &Error, known: Known) -> bool {
    cause::<Known>(&**err) == Some(&known)
}

/// An error with what attn was doing, which keeps what it is.
#[derive(Debug)]
struct Doing {
    what: String,
    err: Error,
}

impl std::fmt::Display for Doing {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(to, "{}: {}", self.what, self.err)
    }
}

impl std::error::Error for Doing {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&*self.err)
    }
}

fn doing(what: impl Into<String>) -> impl FnOnce(Error) -> Error {
    let what = what.into();
    move |err| Doing { what, err }.into()
}
