use attn_rt::db::{self, Connections};
use attn_rt::files;
use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::error::Result;
use crate::mirror_db::MIRROR_DB_FILE_NAME;
use crate::sql::{KEPT_STATEMENTS, Row, Sql};
use crate::store::{Shared, home_setting};

/// What a closure on a database thread works with: every file, and the store's memory. Which lock the closure holds is
/// said by the call that runs it (`Shared::locked`, `read`, `unlocked_read`, `unlocked_write`).
pub struct Files<'a> {
    open: &'a mut Connections,
    pub(crate) store: &'a Shared,
}

/// Go's db.Begin, whose DSN asks for the write lock at once.
pub(crate) fn begin(conn: &Connection) -> rusqlite::Result<Transaction<'_>> {
    Transaction::new_unchecked(conn, TransactionBehavior::Immediate)
}

impl<'a> Files<'a> {
    pub(crate) fn new(open: &'a mut Connections, store: &'a Shared) -> Files<'a> {
        Files { open, store }
    }

    /// Opens on this thread the mirror that the writer made after the thread had started.
    pub(crate) fn see_mirror(&mut self) -> Result<()> {
        if self.open.mirror.is_none() && self.store.mirror.read().exists {
            let path = self.store.beside_home(MIRROR_DB_FILE_NAME);
            #[expect(
                clippy::disallowed_methods,
                reason = "mirror operations run on the dedicated database thread"
            )]
            let conn = files::here(|fs| db::connect_reader(fs, &path, home_setting))?;
            conn.set_prepared_statement_cache_capacity(KEPT_STATEMENTS);
            self.open.mirror = Some(conn);
        }
        Ok(())
    }

    /// For the writer's thread.
    pub(crate) fn ensure_mirror(&mut self) -> Result<&Connection> {
        if self.open.mirror.is_none() {
            let path = self.store.beside_home(MIRROR_DB_FILE_NAME);
            #[expect(
                clippy::disallowed_methods,
                reason = "mirror operations run on the dedicated database thread"
            )]
            let mut conn = files::here(|fs| (self.store.open_mirror)(fs, &path))?;
            self.store.writes.watch_mirror(&mut conn)?;
            conn.set_prepared_statement_cache_capacity(KEPT_STATEMENTS);
            self.store.mirror.write().exists = true;
            self.open.mirror = Some(conn);
        }
        Ok(self
            .open
            .mirror
            .as_ref()
            .expect("the mirror was opened above"))
    }

    pub fn home(&self) -> &Connection {
        &self.open.home
    }

    pub fn machine(&self) -> &Connection {
        self.open
            .machine
            .as_ref()
            .expect("every store has a machine.db")
    }

    /// For a closure that holds the store's lock and does what a method of the machine store does. Go takes them in this
    /// order too.
    pub(crate) fn under_machine_lock<T>(&self, work: impl FnOnce() -> T) -> T {
        let _writing = self.store.machine_lock.write();
        work()
    }

    /// mirror.db when this machine has one, also when nothing is copied into it.
    pub(crate) fn mirror_file(&self) -> Option<&Connection> {
        self.open.mirror.as_ref()
    }

    /// Go's activeDBLocked: mirror.db when it holds copies.
    pub fn mirror(&self) -> Option<&Connection> {
        self.open
            .mirror
            .as_ref()
            .filter(|_| self.store.mirror.read().has_data)
    }

    /// The home's rows first, and then the copies.
    pub fn all(&self) -> impl Iterator<Item = &Connection> {
        std::iter::once(self.home()).chain(self.mirror())
    }

    /// Go's sessionReadDBLocked: the file that holds the session, and whether it is a copy.
    pub fn of_session(&self, id: &str) -> (&Connection, bool) {
        match &self.open.mirror {
            Some(mirror) if self.store.mirror.read().has_session(id) => (mirror, true),
            _ => (self.home(), false),
        }
    }

    /// The same for what runs of the session, which can be copied without it.
    pub fn of_runtime(&self, id: &str) -> (&Connection, bool) {
        match &self.open.mirror {
            Some(mirror) if self.store.mirror.read().has_runtime(id) => (mirror, true),
            _ => (self.home(), false),
        }
    }

    /// A failure is only logged.
    pub(crate) fn exec_log(&self, conn: &Connection, query: &str, params: impl rusqlite::Params) {
        if let Err(err) = conn.exec(query, params) {
            let start: String = query.chars().take(50).collect();
            self.store
                .log(format!("exec error: {err} (query: {start}...)"));
        }
    }

    /// The rows that can be read. Those that cannot are only logged.
    pub(crate) fn readable_or_log<T>(
        &self,
        conn: &Connection,
        doing: &str,
        query: &str,
        mut read: impl FnMut(&Row) -> rusqlite::Result<T>,
    ) -> Vec<T> {
        let log = |err: &rusqlite::Error| self.store.log(format!("{doing}: {err}"));
        let rows = conn.readable(query, [], |row| read(row).inspect_err(&log));
        rows.inspect_err(&log).unwrap_or_default()
    }

    /// A transaction on home.db. Dropping it rolls it back.
    pub fn begin(&self) -> rusqlite::Result<Transaction<'_>> {
        begin(self.home())
    }
}
