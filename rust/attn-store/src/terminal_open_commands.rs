use std::time::SystemTime;

use attn_garden::inbox::Item;
use attn_protocol::{SessionID, TerminalID};
use attn_rt::golang;

use crate::error::{Result, StoreError};
use crate::files::Files;
use crate::inbox::put_inbox;
use crate::sql::Sql;
use crate::store::Store;

const CLOSED_BEFORE_TYPING: &str = "the terminal closed before attn typed the command";
const FORGET: &str = "DELETE FROM terminal_open_commands WHERE terminal_id = ?";

/// A command that attn types into a terminal once its program is ready.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerminalOpenCommand {
    pub terminal: TerminalID,
    pub opener: SessionID,
    pub command: String,
    pub submitting: bool,
}

impl Store {
    pub async fn record_terminal_open_command(
        &self,
        command: TerminalOpenCommand,
        at: SystemTime,
    ) -> Result<()> {
        let record = move |files: &mut Files| {
            files.home().exec(
                "INSERT INTO terminal_open_commands (terminal_id, opener_session_id, command, created_at) VALUES (?, ?, ?, ?)",
                [
                    command.terminal.as_str(),
                    command.opener.as_str(),
                    command.command.as_str(),
                    &golang::sortable(at),
                ],
            )?;
            Ok(())
        };
        self.0.locked(record).await
    }

    /// The oldest first.
    pub async fn terminal_open_commands(&self) -> Result<Vec<TerminalOpenCommand>> {
        let query = "SELECT terminal_id, opener_session_id, command, submitting_at IS NOT NULL FROM terminal_open_commands ORDER BY created_at, terminal_id";
        let list = move |files: &Files| {
            let commands = files.home().all(query, [], |row| {
                Ok(TerminalOpenCommand {
                    terminal: row.scalar(0)?,
                    opener: row.scalar(1)?,
                    command: row.get(2)?,
                    submitting: row.get(3)?,
                })
            });
            Ok(commands?)
        };
        self.0.read(list).await
    }

    /// Refused when the terminal has no command any more, or its session is closed.
    pub async fn mark_terminal_open_command_submitting(
        &self,
        terminal: &str,
        session: &str,
        at: SystemTime,
    ) -> Result<()> {
        let (terminal, session) = (terminal.to_string(), session.to_string());
        let mark = move |files: &mut Files| {
            let claimed = files.home().exec(
                "UPDATE terminal_open_commands SET submitting_at = ? WHERE terminal_id = ?
		AND EXISTS (SELECT 1 FROM sessions WHERE id = ? AND closed_at = '')",
                [&golang::sortable(at), &terminal, &session],
            )?;
            match claimed {
                0 => Err(StoreError::new(CLOSED_BEFORE_TYPING)),
                _ => Ok(()),
            }
        };
        self.0.locked(mark).await
    }

    pub async fn forget_terminal_open_command(&self, terminal: &str) -> Result<()> {
        let terminal = terminal.to_string();
        let forget =
            move |files: &mut Files| Ok(files.home().exec(FORGET, [&terminal]).map(drop)?);
        self.0.locked(forget).await
    }

    /// Tells the opener that the command was not typed, and forgets it.
    pub async fn notice_terminal_open_command_not_typed(
        &self,
        terminal: &str,
        notice: Item,
        at: SystemTime,
    ) -> Result<()> {
        let terminal = terminal.to_string();
        let tell = move |files: &mut Files| {
            let tx = files.begin()?;
            put_inbox(&tx, &notice, at)?;
            tx.exec(FORGET, [&terminal])?;
            Ok(tx.commit()?)
        };
        self.0.locked(tell).await
    }
}
