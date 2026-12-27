use attn_foundation::protocol::RefusedError;
use attn_rt::docstore::DocError;

use attnd_base::garden::error::Error;
use attnd_macros::methods;

#[methods]
impl Error {
    pub fn is_conflict(&self) -> bool {
        matches!(self, Error::Documents(DocError::Conflict(_)))
    }
}

/// Says in front of an error which command it stopped, and keeps the kind of the error.
pub fn failure(verb: &str) -> impl Fn(Error) -> Error {
    after(format!("seed {verb}"))
}

/// Puts a text in front of an error, and keeps the kind of the error.
pub fn after(prefix: String) -> impl Fn(Error) -> Error {
    reworded(move |text| format!("{prefix}: {text}"))
}

/// Says an error in other words, and keeps the kind of the error.
pub fn reworded(say: impl Fn(&str) -> String) -> impl Fn(Error) -> Error {
    let refused = |say: &dyn Fn(&str) -> String, refused: RefusedError| {
        RefusedError::new(refused.refusal(), say(refused.mentioned()))
    };
    move |err| match err {
        Error::Refused(err) => Error::Refused(refused(&say, err)),
        Error::RevisionMoved(err) => Error::RevisionMoved(refused(&say, err)),
        Error::Elsewhere { seed, refused: err } => Error::Elsewhere {
            seed,
            refused: refused(&say, err),
        },
        Error::BodyMoved(err) => Error::BodyMoved(say(&err)),
        Error::Command { refusal, text } => Error::Command {
            refusal,
            text: say(&text),
        },
        err => Error::Other(say(&err.to_string())),
    }
}
