use std::borrow::Cow;
use std::error::Error;
use std::fmt;
use std::sync::{Arc, LazyLock};

use regex::Regex;

/// An error with a reason that a command's caller can act on. Its text may mention attn commands as {attn ...}.
#[derive(Debug, Clone)]
pub struct RefusedError {
    reason: &'static str,
    mentioned: String,
    cause: Option<Arc<dyn Error + Send + Sync>>,
}

impl RefusedError {
    /// The reason is one of attn_protocol's REFUSAL constants.
    pub fn new(reason: &'static str, mentioned: impl Into<String>) -> RefusedError {
        RefusedError {
            reason,
            mentioned: mentioned.into(),
            cause: None,
        }
    }

    /// For an error that a caller still looks for behind the refusal.
    pub fn because(self, cause: impl Error + Send + Sync + 'static) -> RefusedError {
        RefusedError {
            cause: Some(Arc::new(cause)),
            ..self
        }
    }

    pub fn refusal(&self) -> &'static str {
        self.reason
    }

    pub fn mentioned(&self) -> &str {
        &self.mentioned
    }
}

impl fmt::Display for RefusedError {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(&cli_text(&self.mentioned))
    }
}

impl Error for RefusedError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.cause.as_ref().map(|cause| &**cause as _)
    }
}

fn refused<'a>(err: &'a (dyn Error + 'static)) -> Option<&'a RefusedError> {
    let mut chain =
        std::iter::successors(Some(err), |err: &&(dyn Error + 'static)| (*err).source());
    chain.find_map(|err| err.downcast_ref())
}

pub fn refusal_of(err: &(dyn Error + 'static)) -> Option<&'static str> {
    refused(err).map(RefusedError::refusal)
}

/// The error's text with its commands still marked, for a screen that makes them buttons.
pub fn mentioned_text(err: &(dyn Error + 'static)) -> String {
    let text = err.to_string();
    match refused(err) {
        Some(refused) => text.replacen(&refused.to_string(), refused.mentioned(), 1),
        None => text,
    }
}

pub static COMMAND_MENTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(`?)\{(attn [^{}]*)\}(`?)").expect("the pattern is valid"));

/// The text with each command as a terminal shows it, without its braces.
pub fn cli_text(text: &str) -> Cow<'_, str> {
    COMMAND_MENTION.replace_all(text, "$1$2$3")
}
