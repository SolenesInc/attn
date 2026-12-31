use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use attn_foundation::faultpoint;
use rusqlite::Connection;
use rusqlite::hooks::Action;
use tokio::sync::watch;

/// Tables that a home which is moving still writes.
pub const WRITES_A_FENCE_ALLOWS: [&str; 4] =
    ["bus_events", "bus_consumers", "outpost_outbox", "machines"];

/// Go's tableWrites: what the hooks of the writer's connections tell the rest of the store. They run before the commit,
/// so a reader of the counter takes the store's lock before it believes a new count.
#[derive(Default)]
pub struct Writes {
    sessions: AtomicU64,
    session_rows: AtomicU64,
    fenced: AtomicBool,
    outbox: watch::Sender<()>,
}

impl Writes {
    pub fn sessions(&self) -> u64 {
        self.sessions.load(Ordering::Acquire)
    }

    pub fn count_sessions(&self) {
        self.session_rows.fetch_add(1, Ordering::AcqRel);
        self.count_runtime();
    }

    fn count_runtime(&self) {
        self.sessions.fetch_add(1, Ordering::AcqRel);
    }

    /// Leaves out the writes to what runs of the sessions, which are most of them.
    pub fn session_rows(&self) -> u64 {
        self.session_rows.load(Ordering::Acquire)
    }

    fn count(&self, table: &str) {
        match table {
            "sessions" => self.count_sessions(),
            "session_runtime" => self.count_runtime(),
            _ => {}
        }
    }

    pub fn fence(&self, fenced: bool) {
        self.fenced.store(fenced, Ordering::Release);
    }

    pub fn fenced(&self) -> bool {
        self.fenced.load(Ordering::Acquire)
    }

    /// Resolves at the first copy that is queued after this call.
    pub fn outbox_changed(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut changes = self.outbox.subscribe();
        async move {
            if changes.changed().await.is_err() {
                std::future::pending().await
            }
        }
    }

    pub fn watch_home(self: &Arc<Self>, conn: &mut Connection) -> rusqlite::Result<()> {
        #[derive(Default)]
        struct Transaction {
            dirty: AtomicBool,
            home_state: AtomicBool,
        }
        impl Transaction {
            fn ended(&self) {
                self.dirty.store(false, Ordering::Relaxed);
                self.home_state.store(false, Ordering::Relaxed);
            }
        }
        let open = Arc::new(Transaction::default());
        let (writes, tx) = (self.clone(), open.clone());
        conn.commit_hook(Some(move || {
            let failing =
                tx.dirty.load(Ordering::Relaxed) && faultpoint::on(faultpoint::DATABASE_COMMITS);
            let refused = failing || tx.home_state.load(Ordering::Relaxed) && writes.fenced();
            if !refused {
                tx.ended();
            }
            refused
        }))?;
        let tx = open.clone();
        conn.rollback_hook(Some(move || tx.ended()))?;
        let writes = self.clone();
        conn.update_hook(Some(move |action, database: &str, table: &str, _| {
            if database != "main" {
                return;
            }
            open.dirty.store(true, Ordering::Relaxed);
            if !WRITES_A_FENCE_ALLOWS.contains(&table) {
                open.home_state.store(true, Ordering::Relaxed);
            }
            writes.count(table);
            if table == "outpost_outbox" && action == Action::SQLITE_INSERT {
                writes.outbox.send_replace(());
            }
        }))
    }

    pub fn watch_mirror(self: &Arc<Self>, conn: &mut Connection) -> rusqlite::Result<()> {
        let writes = self.clone();
        conn.update_hook(Some(move |_, database: &str, table: &str, _| {
            if database == "main" {
                writes.count(table);
            }
        }))
    }
}
