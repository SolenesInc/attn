use std::fmt::{self, Display, Formatter};

/// An error with the text Go's has: it reaches the user, and `migration-failure.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    text: String,
    storage_full: bool,
    behind: Vec<i64>,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn new(text: impl Into<String>) -> Error {
        Error {
            text: text.into(),
            storage_full: false,
            behind: Vec::new(),
        }
    }

    pub(crate) fn behind(text: String, missing: Vec<i64>) -> Error {
        Error {
            behind: missing,
            ..Error::new(text)
        }
    }

    /// Go's `fmt.Errorf("prefix: %w", err)`.
    pub fn context(self, prefix: impl Display) -> Error {
        Error {
            text: format!("{prefix}: {}", self.text),
            ..self
        }
    }

    /// Go's IsStorageFull.
    pub fn is_storage_full(&self) -> bool {
        self.storage_full
    }

    /// The migrations a database lacks, when that is why it was not opened (Go's SchemaBehindError).
    pub fn missing_migrations(&self) -> &[i64] {
        &self.behind
    }
}

impl Display for Error {
    fn fmt(&self, to: &mut Formatter<'_>) -> fmt::Result {
        to.write_str(&self.text)
    }
}

impl std::error::Error for Error {}

/// SQLite's own words, as mattn/go-sqlite3 gives them: rusqlite adds the statement and an offset.
fn sqlite_text(err: &rusqlite::Error) -> String {
    match err {
        rusqlite::Error::SqliteFailure(_, Some(message)) => message.clone(),
        rusqlite::Error::SqliteFailure(code, None) => {
            rusqlite::ffi::code_to_str(code.extended_code.get()).to_string()
        }
        rusqlite::Error::SqlInputError { msg, .. } => msg.clone(),
        rusqlite::Error::UserFunctionError(cause) => cause.to_string(),
        rusqlite::Error::QueryReturnedNoRows => "sql: no rows in result set".to_string(),
        other => other.to_string(),
    }
}

impl From<rusqlite::Error> for Error {
    fn from(err: rusqlite::Error) -> Error {
        Error {
            storage_full: err.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull),
            ..Error::new(sqlite_text(&err))
        }
    }
}

/// Go's `*os.PathError`, as in `stat /a/b: permission denied`.
pub(crate) fn path_error(op: &str, path: &std::path::Path, err: &std::io::Error) -> Error {
    Error::new(format!(
        "{op} {}: {}",
        path.display(),
        attn_rt::golang::text::os_error(err)
    ))
}

/// Go's `*os.LinkError` of a rename.
pub(crate) fn rename_error(
    from: &std::path::Path,
    to: &std::path::Path,
    err: &std::io::Error,
) -> Error {
    Error::new(format!(
        "rename {} {}: {}",
        from.display(),
        to.display(),
        attn_rt::golang::text::os_error(err)
    ))
}

pub trait Context<T> {
    fn context(self, prefix: impl FnOnce() -> String) -> Result<T>;
}

impl<T, E: Into<Error>> Context<T> for std::result::Result<T, E> {
    fn context(self, prefix: impl FnOnce() -> String) -> Result<T> {
        self.map_err(|err| err.into().context(prefix()))
    }
}
