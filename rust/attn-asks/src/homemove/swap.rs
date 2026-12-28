use std::path::Path;

use attn_foundation::crashpoint;
use attn_foundation::setting::DISABLED_PLUGINS;
use attn_harness::chatlog;
use attn_network::enrollment;
use attn_rt::db;
use attn_rt::files::Fs;
use attn_rt::golang::filepath::{self, join};
use rusqlite::OptionalExtension;

use super::record::{Record, Side, Step, latest, read, write};
use super::{
    HOME_DB_NAME, MACHINE_DB_NAME, MIRROR_DB_NAME, REWRITTEN_FILES, chats_snapshot, pre_move,
    pre_move_database, pre_move_mirror, rolled_back, snapshot, staged_chat_log, staged_chats,
    staged_database, staged_files, staged_mirror,
};
use crate::disk::{self, exists};

/// The databases that this machine had before the move, where the move has put them.
#[derive(Clone, Copy, Debug, Default)]
pub struct OwnDatabases<'a> {
    pub home: Option<&'a str>,
    pub mirror: Option<&'a str>,
}

type PrepareDatabase<'a> = dyn Fn(&Record, OwnDatabases) -> Result<(), String> + 'a;
type BeforeApplied<'a> = dyn Fn(&Record) -> Result<(), String> + 'a;

/// What the daemon does within the swap. Each runs again when the swap does.
pub struct ApplyHooks<'a> {
    /// Before the staged database of a home takes its place.
    pub prepare_database: &'a PrepareDatabase<'a>,
    /// Before the record says that the move is applied.
    pub before_applied: &'a BeforeApplied<'a>,
}

#[derive(Debug)]
pub enum Outcome {
    /// Nothing to apply: the latest move, when there is one, is at another step.
    Waits(Option<Record>),
    Applied(Record),
}

/// The move that could not be applied, without an id when none could be read, and why.
#[derive(Debug, PartialEq, Eq)]
pub struct Failed {
    pub id: String,
    pub why: String,
}

/// Puts a committed move's databases and files in the place of this machine's own, which it keeps for `rollback`. A run
/// that ended early goes on where it ended. For the start of the daemon, before anything has a database open.
pub fn apply(
    fs: &Fs,
    data_root: &str,
    db_path: &str,
    hooks: &ApplyHooks,
) -> Result<Outcome, Failed> {
    let latest = latest(fs, data_root).map_err(|why| Failed {
        id: String::new(),
        why,
    })?;
    let mut record = match latest {
        Some(record) if record.step == Step::Committed => record,
        other => return Ok(Outcome::Waits(other)),
    };
    let id = record.id.clone();
    let applied = Swap::new(fs, data_root, db_path, &id).apply(&mut record, hooks);
    match applied {
        Ok(()) => Ok(Outcome::Applied(record)),
        Err(why) => Err(Failed { id, why }),
    }
}

/// Gives this machine back what it had before the move, and keeps what the move brought in `rolled-back`.
pub fn rollback(fs: &Fs, data_root: &str, db_path: &str, id: &str) -> Result<Record, String> {
    let mut record = read(fs, data_root, id)?;
    match &record.step {
        Step::RolledBack => return Ok(record),
        Step::Committed | Step::Applied | Step::RollingBack => {}
        step => {
            return Err(format!(
                "move {id} is {step}; only a committed move rolls back"
            ));
        }
    }
    Swap::new(fs, data_root, db_path, id).roll_back(&mut record)?;
    Ok(record)
}

struct Swap<'a> {
    fs: &'a Fs,
    data_root: &'a str,
    id: &'a str,
    home: &'a str,
    mirror: String,
    machine: String,
    chat_log: String,
    chats: String,
    /// What this machine had before the move.
    pre: String,
}

impl<'a> Swap<'a> {
    fn new(fs: &'a Fs, data_root: &'a str, home: &'a str, id: &'a str) -> Swap<'a> {
        let folder = filepath::dir(home);
        let beside = |name| join(&[&folder, name]);
        Swap {
            fs,
            data_root,
            id,
            home,
            mirror: beside(MIRROR_DB_NAME),
            machine: beside(MACHINE_DB_NAME),
            chat_log: beside(chatlog::FILE_NAME),
            chats: beside(chatlog::SESSIONS_NAME),
            pre: pre_move(data_root, id),
        }
    }

    fn exists(&self, path: &str) -> bool {
        exists(self.fs, path)
    }

    fn live(&self, name: &str) -> String {
        join(&[self.data_root, name])
    }

    fn apply(&self, record: &mut Record, hooks: &ApplyHooks) -> Result<(), String> {
        self.make_dir(&join(&[&self.pre, "files"]))?;
        self.apply_database(record, hooks)?;
        self.apply_chats()?;
        self.keep_rewritten_files()?;
        enrollment::write_record(self.fs, self.data_root, &record.enrollment)
            .map_err(|err| err.to_string())?;
        crashpoint::at_blocking("home-move-apply-enrollment");
        let moves_plugins =
            record.roots.iter().any(|root| root == "plugins") && self.exists(&self.machine);
        self.note_what_is_displaced(record, moves_plugins)?;
        crashpoint::at_blocking("home-move-apply-files");
        for root in &record.roots {
            self.apply_root(record, root)?;
        }
        if moves_plugins {
            let disabled = match record.side {
                Side::To => &record.disabled_plugins,
                _ => "",
            };
            self.write_disabled_plugins(disabled)?;
        }
        crashpoint::at_blocking("home-move-apply-roots");
        self.remove_snapshots()?;
        (hooks.before_applied)(record)?;
        record.step = Step::Applied;
        write(self.fs, self.data_root, record)
    }

    /// The old home becomes an outpost, which has a mirror and no home. Its target becomes the home.
    fn apply_database(&self, record: &Record, hooks: &ApplyHooks) -> Result<(), String> {
        let becomes_outpost = record.side == Side::From;
        let (staged, live, name) = if becomes_outpost {
            let staged = staged_mirror(self.data_root, self.id);
            (staged, self.mirror.as_str(), "mirror")
        } else {
            let staged = staged_database(self.data_root, self.id);
            (staged, self.home, "database")
        };
        let own_home = pre_move_database(self.data_root, self.id);
        let own_mirror = pre_move_mirror(self.data_root, self.id);
        if !self.exists(&staged) {
            if self.exists(&own_home) && self.exists(live) {
                return Ok(());
            }
            return Err(format!(
                "move {} has neither a staged {name} nor a completed {name} swap",
                self.id
            ));
        }
        self.set_aside(self.home, &own_home)?;
        self.set_aside(&self.mirror, &own_mirror)?;
        if !becomes_outpost {
            let own = OwnDatabases {
                home: self.exists(&own_home).then_some(&own_home),
                mirror: self.exists(&own_mirror).then_some(&own_mirror),
            };
            (hooks.prepare_database)(record, own)?;
        }
        crashpoint::at_blocking("home-move-apply-database");
        self.rename(&staged, live)
    }

    /// This machine's own chats move aside in whichever way it keeps them. Where it has none in sessions, an empty folder is
    /// kept for `rollback`, which takes the ones that the move brought away with it.
    fn apply_chats(&self) -> Result<(), String> {
        let own_log = join(&[&self.pre, chatlog::FILE_NAME]);
        let own_chats = join(&[&self.pre, chatlog::SESSIONS_NAME]);
        let (log, chats) = (
            staged_chat_log(self.data_root, self.id),
            staged_chats(self.data_root, self.id),
        );
        if self.exists(&chats) {
            if self.exists(&self.chat_log) {
                self.set_aside(&self.chat_log, &own_log)?;
            }
            if self.exists(&self.chats) {
                self.move_into(&self.chats, &own_chats)?;
            }
            self.make_dir(&own_chats)?;
            crashpoint::at_blocking("home-move-apply-chats");
            self.rename(&chats, &self.chats)
        } else if self.exists(&log) {
            if self.exists(&self.chats) {
                self.move_into(&self.chats, &own_chats)?;
            }
            self.swap_database(&self.chat_log, &log, &own_log)
        } else {
            Ok(())
        }
    }

    fn keep_rewritten_files(&self) -> Result<(), String> {
        for name in REWRITTEN_FILES {
            let (live, kept) = (self.live(name), join(&[&self.pre, name]));
            if !self.exists(&kept) && self.exists(&live) {
                self.make_dir(&filepath::dir(&kept))?;
                let content = disk::read(self.fs, &live).map_err(|err| err.to_string())?;
                let whole = format!("{kept}.tmp");
                disk::write(self.fs, &whole, content).map_err(|err| err.to_string())?;
                self.rename(&whole, &kept)?;
            }
        }
        Ok(())
    }

    /// Written before the first root moves: after that, what is there may be what the move brought.
    fn note_what_is_displaced(
        &self,
        record: &mut Record,
        moves_plugins: bool,
    ) -> Result<(), String> {
        let mut noted = false;
        if record.displaced.is_none() {
            let there = record
                .roots
                .iter()
                .filter(|root| self.exists(&self.live(root)));
            record.displaced = Some(there.cloned().collect());
            noted = true;
        }
        if moves_plugins && record.displaced_disabled_plugins.is_none() {
            record.displaced_disabled_plugins = Some(self.read_disabled_plugins()?);
            noted = true;
        }
        if noted {
            write(self.fs, self.data_root, record)?;
        }
        Ok(())
    }

    fn apply_root(&self, record: &Record, root: &str) -> Result<(), String> {
        let (live, kept) = (self.live(root), join(&[&self.pre, "files", root]));
        let incoming = join(&[&staged_files(self.data_root, self.id), root]);
        if is_displaced(record, root) && self.exists(&live) && !self.exists(&kept) {
            self.move_into(&live, &kept)?;
        }
        if record.side == Side::To && self.exists(&incoming) {
            self.move_into(&incoming, &live)?;
        }
        Ok(())
    }

    fn roll_back(&self, record: &mut Record) -> Result<(), String> {
        let back = rolled_back(self.data_root, self.id);
        self.make_dir(&join(&[&back, "files"]))?;
        let kept = pre_move_database(self.data_root, self.id);
        if self.exists(&kept) {
            self.swap_database(self.home, &kept, &join(&[&back, HOME_DB_NAME]))?;
        }
        let kept = pre_move_mirror(self.data_root, self.id);
        let set_aside = join(&[&back, MIRROR_DB_NAME]);
        let is_moves_mirror = || {
            record.side == Side::From
                && !self.exists(&staged_mirror(self.data_root, self.id))
                && !self.exists(&set_aside)
        };
        if self.exists(&kept) {
            self.swap_database(&self.mirror, &kept, &set_aside)?;
        } else if self.exists(&self.mirror) && is_moves_mirror() {
            self.set_aside(&self.mirror, &set_aside)?;
        }
        crashpoint::at_blocking("home-move-rollback-mirror");
        self.roll_back_chats(&back)?;
        for name in REWRITTEN_FILES {
            let kept = join(&[&self.pre, name]);
            if self.exists(&kept) {
                self.rename(&kept, &self.live(name))?;
            }
        }
        for root in &record.roots {
            self.roll_back_root(record, root, &join(&[&back, "files", root]))?;
        }
        if let Some(disabled) = &record.displaced_disabled_plugins
            && self.exists(&self.machine)
        {
            self.write_disabled_plugins(disabled)?;
        }
        self.remove_snapshots()?;
        record.step = Step::RolledBack;
        write(self.fs, self.data_root, record)
    }

    /// The own sessions return before the own log, so that a second rollback still knows a log that the move brought.
    fn roll_back_chats(&self, back: &str) -> Result<(), String> {
        let own_log = join(&[&self.pre, chatlog::FILE_NAME]);
        let own_chats = join(&[&self.pre, chatlog::SESSIONS_NAME]);
        let moves_log = join(&[back, chatlog::FILE_NAME]);
        if self.exists(&own_chats) {
            let is_moves_log =
                !self.exists(&own_log) && !self.exists(&staged_chat_log(self.data_root, self.id));
            if is_moves_log && self.exists(&self.chat_log) {
                self.set_aside(&self.chat_log, &moves_log)?;
            }
            if self.exists(&self.chats) {
                self.rename(&self.chats, &join(&[back, chatlog::SESSIONS_NAME]))?;
            }
            self.rename(&own_chats, &self.chats)?;
        }
        if self.exists(&own_log) {
            self.swap_database(&self.chat_log, &own_log, &moves_log)?;
        }
        Ok(())
    }

    fn roll_back_root(&self, record: &Record, root: &str, back: &str) -> Result<(), String> {
        let (live, kept) = (self.live(root), join(&[&self.pre, "files", root]));
        if is_displaced(record, root) {
            if self.exists(&kept) {
                if self.exists(&live) {
                    self.move_into(&live, back)?;
                }
                self.move_into(&kept, &live)?;
            }
        } else if record.side == Side::To && self.exists(&live) {
            self.move_into(&live, back)?;
        }
        Ok(())
    }

    fn swap_database(&self, live: &str, incoming: &str, keep: &str) -> Result<(), String> {
        self.set_aside(live, keep)?;
        self.rename(incoming, live)
    }

    /// Moves a database whole, with what its log holds, and leaves no log for the next one in its place.
    fn set_aside(&self, live: &str, keep: &str) -> Result<(), String> {
        if self.exists(live) {
            self.checkpoint(live)?;
            self.move_into(live, keep)?;
        }
        for suffix in ["-wal", "-shm"] {
            let beside = format!("{live}{suffix}");
            disk::remove_if_exists(self.fs, &beside).map_err(|err| err.to_string())?;
        }
        Ok(())
    }

    fn checkpoint(&self, path: &str) -> Result<(), String> {
        let refused = |why: String| format!("checkpoint {path}: {why}");
        let busy = db::connect_as_it_is(self.fs, Path::new(path)).and_then(|db| {
            db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", (), |row| {
                row.get::<_, i64>(0)
            })
        });
        match busy.map_err(|err| refused(err.to_string()))? {
            0 => Ok(()),
            _ => Err(refused("the database is in use".into())),
        }
    }

    fn read_disabled_plugins(&self) -> Result<String, String> {
        let (path, key) = (&self.machine, &DISABLED_PLUGINS.key);
        let read = db::connect_as_it_is(self.fs, Path::new(path)).and_then(|db| {
            let sql = "SELECT value FROM machine_settings WHERE key = ?";
            db.query_row(sql, [key], |row| row.get::<_, Option<String>>(0))
                .optional()
        });
        let value = read.map_err(|err| format!("read {key} from {path}: {err}"))?;
        Ok(value.flatten().unwrap_or_default())
    }

    fn write_disabled_plugins(&self, value: &str) -> Result<(), String> {
        let (path, key) = (&self.machine, &*DISABLED_PLUGINS.key);
        let written = db::connect_as_it_is(self.fs, Path::new(path)).and_then(|db| {
            if value.is_empty() {
                return db.execute("DELETE FROM machine_settings WHERE key = ?", [key]);
            }
            let sql = "INSERT OR REPLACE INTO machine_settings (key, value) VALUES (?, ?)";
            db.execute(sql, [key, value])
        });
        written
            .map(|_| ())
            .map_err(|err| format!("write {key} to {path}: {err}"))
    }

    /// Both hold the home's secrets in plain text.
    fn remove_snapshots(&self) -> Result<(), String> {
        let database = disk::remove_if_exists(self.fs, &snapshot(self.data_root, self.id));
        let chats = disk::remove_dir_all(self.fs, &chats_snapshot(self.data_root, self.id));
        let failed = [database, chats].into_iter().filter_map(Result::err);
        let failed: Vec<String> = failed.map(|err| err.to_string()).collect();
        if failed.is_empty() {
            Ok(())
        } else {
            Err(failed.join("\n"))
        }
    }

    fn make_dir(&self, path: &str) -> Result<(), String> {
        disk::create_dir_all(self.fs, path).map_err(|err| err.to_string())
    }

    fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        disk::rename(self.fs, from, to).map_err(|err| err.to_string())
    }

    fn move_into(&self, from: &str, to: &str) -> Result<(), String> {
        self.make_dir(&filepath::dir(to))?;
        self.rename(from, to)
    }
}

fn is_displaced(record: &Record, root: &str) -> bool {
    let mut displaced = record.displaced.iter().flatten();
    displaced.any(|displaced| displaced == root)
}
