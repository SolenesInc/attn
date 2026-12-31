use std::time::SystemTime;

use attn_protocol::{SessionID, TerminalExit};
use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{Result, StoreError};
use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;

/// What a session's terminal showed last, and how its program ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionExitScreen {
    pub session_id: SessionID,
    pub text: String,
    pub cols: i64,
    pub rows: i64,
    pub exit_code: i64,
    pub exit_signal: String,
    pub exited_at: String,
}

impl SessionExitScreen {
    pub fn terminal_exit(&self) -> TerminalExit {
        TerminalExit {
            code: self.exit_code,
            at: self.exited_at.clone(),
            signal: Some(self.exit_signal.clone()).filter(|signal| !signal.is_empty()),
        }
    }
}

/// Saves the screen of a program that ended `at`.
pub(crate) fn upsert_session_exit_screen(
    tx: &Connection,
    screen: &SessionExitScreen,
    at: SystemTime,
) -> rusqlite::Result<()> {
    tx.exec(
        "INSERT INTO session_exit_screens
		(session_id, text, cols, rows, exit_code, exit_signal, exited_at)
	VALUES (?, ?, ?, ?, ?, ?, ?)
	ON CONFLICT(session_id) DO UPDATE SET
		text = excluded.text, cols = excluded.cols, rows = excluded.rows,
		exit_code = excluded.exit_code, exit_signal = excluded.exit_signal,
		exited_at = excluded.exited_at",
        params![
            screen.session_id.as_str(),
            screen.text,
            screen.cols,
            screen.rows,
            screen.exit_code,
            screen.exit_signal,
            golang::rfc3339_nano_local(at)
        ],
    )
    .map(drop)
}

impl Store {
    pub(crate) async fn session_exit_screen(&self, id: &str) -> Option<SessionExitScreen> {
        let failed = format!("GetSessionExitScreen {id}");
        let id = id.to_string();
        let read = move |files: &Files| {
            let screen = files.home().one(
                "SELECT text, cols, rows, exit_code, exit_signal, exited_at
		FROM session_exit_screens WHERE session_id = ?",
                [&id],
                |row| {
                    Ok(SessionExitScreen {
                        session_id: attn_protocol::SessionID::new(&id),
                        text: row.get(0)?,
                        cols: row.get(1)?,
                        rows: row.get(2)?,
                        exit_code: row.get(3)?,
                        exit_signal: row.get(4)?,
                        exited_at: row.get(5)?,
                    })
                },
            );
            Ok(screen.optional()?)
        };
        self.0.or_log(failed, self.0.read(read).await)
    }

    /// Keeps the screen of a program that ended at that moment or later.
    pub async fn delete_session_exit_screen_before(
        &self,
        id: &str,
        before: SystemTime,
    ) -> Result<()> {
        let id = id.to_string();
        let delete = move |files: &mut Files| {
            let query = "SELECT exited_at FROM session_exit_screens WHERE session_id = ?";
            let stamp: Option<String> = files.home().value(query, [&id]).optional()?;
            let Some(stamp) = stamp else {
                return Ok(());
            };
            let exited_at = golang::parse_rfc3339(&stamp).ok_or_else(|| {
                let stamp = golang::quote(&stamp);
                let layout = "2006-01-02T15:04:05.999999999Z07:00";
                StoreError::new(format!("parsing time {stamp} as \"{layout}\""))
            })?;
            if exited_at < before {
                let query = "DELETE FROM session_exit_screens WHERE session_id = ?";
                files.home().exec(query, [&id])?;
            }
            Ok(())
        };
        self.0.locked(delete).await
    }

    pub(crate) async fn session_exit(&self, id: &str) -> Option<TerminalExit> {
        let failed = format!("GetSessionExit {id}");
        let id = id.to_string();
        let read = move |files: &Files| {
            let screen = files.home().one(
                "SELECT exit_code, exit_signal, exited_at FROM session_exit_screens WHERE session_id = ?",
                [&id],
                |row| {
                    Ok(SessionExitScreen {
                        exit_code: row.get(0)?,
                        exit_signal: row.get(1)?,
                        exited_at: row.get(2)?,
                        ..SessionExitScreen::default()
                    })
                },
            );
            Ok(screen.optional()?.map(|screen| screen.terminal_exit()))
        };
        self.0.or_log(failed, self.0.read(read).await)
    }
}
