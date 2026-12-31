use std::fmt;

use attn_garden::profiles;
use attn_protocol::ProfileErrorCode;
use attn_rt::db::DbError;
use attn_rt::docstore::DocError;

/// What a caller asks of an error, as Go's errors.Is asks for one of the store's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Other,
    /// A query for one row found none.
    NoRows,
    /// The store takes no more calls.
    Closed,
    /// A document is not at the revision that its write expected.
    Conflict,
    NoApprovalRule,
    PairedSenderNameTaken,
    /// The home is moving and takes no writes.
    Fenced,
    DelegationRequestConflict,
    SeedDelegationReserved,
    DelegationPreferencesConflict,
    StaleAnalyticsGeneration,
    QuickCaptureNotFound,
    ProfileRequired,
    AskGone,
    AskerGone,
    AskSeedClosed,
    InboxItemExists,
    PeerMessageNotFound,
    PeerMessageNotNotified,
    DraftOwnerGone,
    NoQuestion,
    NoPlanMark,
    VentNotFound,
    VentSent,
    BotNameTaken,
    BotNotFound,
    BotNothingToRevert,
    BotVersionSuperseded,
    ArtifactNotFound,
    AttachmentNotSaved,
    SessionClosed,
    /// Go's profiles.Error, which the app gets by its code.
    Profile(ProfileErrorCode),
    /// Another open session is in the conversation.
    ConversationClaimed,
    /// Go's ErrAskNotOpen.
    AskNotOpen,
    UnknownLedgerCursor,
    LedgerLimitTooLarge,
    /// An automation whose command still runs starts no second one.
    AutomationCommandRuns,
    DiskFull,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError {
    kind: Kind,
    text: String,
    detail: Option<String>,
}

pub type Result<T> = std::result::Result<T, StoreError>;

impl StoreError {
    pub fn new(text: impl Into<String>) -> StoreError {
        StoreError::of(Kind::Other, text)
    }

    pub fn of(kind: Kind, text: impl Into<String>) -> StoreError {
        StoreError {
            kind,
            text: text.into(),
            detail: None,
        }
    }

    pub fn with_detail(
        kind: Kind,
        text: impl Into<String>,
        detail: impl Into<String>,
    ) -> StoreError {
        StoreError {
            kind,
            text: text.into(),
            detail: Some(detail.into()),
        }
    }

    pub fn kind(&self) -> &Kind {
        &self.kind
    }

    pub fn is(&self, kind: Kind) -> bool {
        self.kind == kind
    }

    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }

    /// Go's fmt.Errorf("doing: %w", err): the kind stays.
    #[must_use]
    pub fn context(self, doing: impl fmt::Display) -> StoreError {
        StoreError {
            kind: self.kind,
            text: format!("{doing}: {}", self.text),
            detail: self.detail,
        }
    }
}

/// `result.doing(|| format!("set setting {key}"))` for Go's wrap of an error in what was being done.
pub trait Doing<T> {
    fn doing<D: fmt::Display>(self, doing: impl FnOnce() -> D) -> Result<T>;
}

impl<T, E: Into<StoreError>> Doing<T> for std::result::Result<T, E> {
    fn doing<D: fmt::Display>(self, doing: impl FnOnce() -> D) -> Result<T> {
        self.map_err(|err| err.into().context(doing()))
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for StoreError {}

impl From<DbError> for StoreError {
    fn from(err: DbError) -> StoreError {
        match err {
            DbError::Sqlite(err) => err.into(),
            DbError::Closed => StoreError::of(Kind::Closed, err.to_string()),
        }
    }
}

/// For a write of documents beside the store's own rows.
impl From<DocError> for StoreError {
    fn from(err: DocError) -> StoreError {
        let kind = match &err {
            DocError::Conflict(_) => Kind::Conflict,
            _ => Kind::Other,
        };
        StoreError::of(kind, err.to_string())
    }
}

/// For the store's own rows beside a write of documents.
impl From<StoreError> for DocError {
    fn from(err: StoreError) -> DocError {
        DocError::Other(err.text)
    }
}

impl From<profiles::Error> for StoreError {
    fn from(err: profiles::Error) -> StoreError {
        StoreError::of(Kind::Profile(err.code), err.message)
    }
}

impl From<attn_schema::Error> for StoreError {
    fn from(err: attn_schema::Error) -> StoreError {
        let kind = if err.is_storage_full() {
            Kind::DiskFull
        } else {
            Kind::Other
        };
        StoreError::of(kind, err.to_string())
    }
}

impl From<String> for StoreError {
    fn from(text: String) -> StoreError {
        StoreError::new(text)
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(err: rusqlite::Error) -> StoreError {
        match err {
            rusqlite::Error::QueryReturnedNoRows => {
                StoreError::of(Kind::NoRows, "sql: no rows in result set")
            }
            ref err if err.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull) => {
                StoreError::of(Kind::DiskFull, err.to_string())
            }
            err => StoreError::new(err.to_string()),
        }
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(err: serde_json::Error) -> StoreError {
        StoreError::new(err.to_string())
    }
}

impl From<std::io::Error> for StoreError {
    fn from(err: std::io::Error) -> StoreError {
        let kind = if err.kind() == std::io::ErrorKind::StorageFull
            || err.raw_os_error() == Some(libc::ENOSPC)
        {
            Kind::DiskFull
        } else {
            Kind::Other
        };
        StoreError::of(kind, attn_rt::golang::text::os_error(&err))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_full_and_bot_name_detail_are_typed() {
        let enospc = StoreError::from(std::io::Error::from_raw_os_error(libc::ENOSPC));
        assert!(enospc.is(Kind::DiskFull));

        let sqlite_full = StoreError::from(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL),
            Some("completely rewritten text".into()),
        ));
        assert!(sqlite_full.is(Kind::DiskFull));

        let taken = StoreError::with_detail(
            Kind::BotNameTaken,
            "rewritten prefix: Scout holds it",
            "Scout holds it",
        )
        .context("create bot");
        assert!(taken.is(Kind::BotNameTaken));
        assert_eq!(taken.detail(), Some("Scout holds it"));
    }
}
