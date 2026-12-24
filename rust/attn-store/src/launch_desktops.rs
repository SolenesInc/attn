use attn_protocol::{ChatSignInPlace, SessionID};
use rusqlite::{Connection, Row};

use crate::error::{Doing, Result};
use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;

/// A terminal and what holds it: a session, an ask, the check of a home move, or a chat that signs in.
#[derive(Debug, Clone)]
pub struct TerminalBinding {
    pub terminal_id: String,
    pub session_id: SessionID,
    pub copied: bool,
    pub ask_id: String,
    pub move_check: String,
    pub chat_sign_in: ChatSignInPlace,
}

/// It runs under the store's lock on the writer's thread, which is no thread of the runtime. It may only touch memory: a
/// channel or a `Notify` hands the work to a task.
pub(crate) type BindingsHook = Box<dyn Fn(Vec<TerminalBinding>) + Send + Sync>;

const HOME_BINDINGS: &str = "SELECT b.terminal_id, b.session_id, COALESCE(b.ask_id, ''), COALESCE(b.move_check, ''), COALESCE(b.chat_sign_in_agent, '') FROM terminal_bindings b
 LEFT JOIN desktop_panes p ON p.runtime_id = b.terminal_id
 ORDER BY COALESCE(p.created_at, ''), COALESCE(p.pane_id, ''), b.terminal_id";
const COPIED_BINDINGS: &str = "SELECT terminal_id, session_id, COALESCE(ask_id, ''), COALESCE(move_check, ''), COALESCE(chat_sign_in_agent, '') FROM terminal_bindings ORDER BY terminal_id";

fn bindings(
    conn: &Connection,
    query: &str,
    copied: bool,
) -> rusqlite::Result<Vec<TerminalBinding>> {
    let binding = |row: &Row| {
        Ok(TerminalBinding {
            terminal_id: row.get(0)?,
            session_id: row.get(1)?,
            copied,
            ask_id: row.get(2)?,
            move_check: row.get(3)?,
            chat_sign_in: ChatSignInPlace { agent: row.get(4)? },
        })
    };
    conn.all(query, [], binding)
}

impl Files<'_> {
    fn terminal_bindings(&self) -> Result<Vec<TerminalBinding>> {
        let mut all =
            bindings(self.home(), HOME_BINDINGS, false).doing(|| "listing terminal bindings")?;
        if let Some(mirror) = self.mirror() {
            all.extend(
                bindings(mirror, COPIED_BINDINGS, true)
                    .doing(|| "listing mirror terminal bindings")?,
            );
        }
        Ok(all)
    }

    /// Go's announceTerminalBindingsLocked, called after the commit and before the lock goes.
    pub(crate) fn announce_terminal_bindings(&self) {
        if let Some(hook) = &*self.store.terminal_bindings.lock() {
            match self.terminal_bindings() {
                Ok(bindings) => hook(bindings),
                Err(err) => self.store.log(err),
            }
        }
    }
}

impl Store {
    /// The hook gets every binding now and after each change, in the order of the commits.
    pub async fn on_terminal_bindings(
        &self,
        hook: impl Fn(Vec<TerminalBinding>) + Send + Sync + 'static,
    ) -> Result<()> {
        let listen = move |files: &mut Files| {
            *files.store.terminal_bindings.lock() = Some(Box::new(hook));
            files.announce_terminal_bindings();
            Ok(())
        };
        self.0.locked(listen).await
    }
}
