const DIAGNOSTIC_LIMIT: usize = 16 << 10;

const TRUNCATED: &str = "\n…(diagnostic truncated)…\n";

/// Why a job failed, with what the failed program said when there is that.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    cause: String,
    diagnostic: String,
    not_now: bool,
}

impl Failure {
    /// The job could not run yet, such as while the home is away. It is tried again soon, and the try does not count.
    pub fn not_now(cause: impl Into<String>) -> Failure {
        Failure {
            not_now: true,
            ..Failure::from(cause.into())
        }
    }

    pub fn is_not_now(&self) -> bool {
        self.not_now
    }

    #[must_use]
    pub fn with_diagnostic(mut self, diagnostic: &str) -> Failure {
        let diagnostic = bound(diagnostic);
        if !diagnostic.is_empty() {
            self.diagnostic = diagnostic;
        }
        self
    }

    pub fn diagnostic(&self) -> &str {
        &self.diagnostic
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str(&self.cause)
    }
}

impl std::error::Error for Failure {}

impl From<String> for Failure {
    fn from(cause: String) -> Failure {
        Failure {
            cause,
            diagnostic: String::new(),
            not_now: false,
        }
    }
}

impl From<&str> for Failure {
    fn from(cause: &str) -> Failure {
        cause.to_string().into()
    }
}

/// Keeps the start and the end of a long one.
fn bound(diagnostic: &str) -> String {
    let diagnostic = diagnostic.trim();
    if diagnostic.len() <= DIAGNOSTIC_LIMIT {
        return diagnostic.into();
    }
    let keep = DIAGNOSTIC_LIMIT - TRUNCATED.len();
    let head = diagnostic.floor_char_boundary(keep / 2);
    let tail = diagnostic.ceil_char_boundary(diagnostic.len() - (keep - head));
    [&diagnostic[..head], TRUNCATED, &diagnostic[tail..]].concat()
}
