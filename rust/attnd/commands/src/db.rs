use std::fs::{File, Metadata, OpenOptions, Permissions, TryLockError};
use std::io;
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use attn_foundation::config;
use attn_harness::chatlog;
use attn_machine::daemonctl::NON_DAEMON_HOLDER;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::{clock, files, golang};
use attn_schema::{OpenStore, backup, migrations, mirror_db, open_upgraded_store};
use attn_store::{KeptConversation, Opened, Options, Store};

use crate::analytics::{UNKNOWN_COMMAND, UNKNOWN_FLAG, exit, record_usage_error, set_command_path};
use crate::is_help_arg;
use attnd_base::commands::db::Restored;
use attnd_base::commands::{block_on, disk};
use attnd_base::{errprint, errprintln, outprint, outprintln};
use attnd_macros::methods;

const HELP: &str = r#"usage: attn db <command>

commands:
  restore [path|latest]
        restore home.db from a rotating backup (default: latest). The daemon
        must be stopped first. The current home.db is preserved (renamed, never
        deleted) as home.db.pre-restore-<UTC timestamp> before the backup is
        copied into place.

        Conversation archives stay on disk. Archives known to the restored
        database are pinned again, including copies it records as deleted or
        released. Use attn conversation unkeep or attn conversation forget
        to release them again. Unreferenced archives absent from the snapshot
        stay on disk without being added to the conversation list.

        path defaults to "latest": the newest rotating attn-<timestamp>.db
        snapshot in the instance's backups directory. Pass an explicit path to
        restore from any snapshot, including a pre-migration one
        (attn-premigration-<version>-<timestamp>.db).

        The chats, in the chat-sessions folder beside home.db, are restored
        with it when the snapshot has a chat-sessions-<timestamp> twin in its
        directory; the daemon takes one with each rotating backup once there
        is a chat. The current folder is preserved the same way, as
        chat-sessions.pre-restore-<UTC timestamp>. An older snapshot has a
        chatlog-<timestamp>.db twin instead, whose chats the next daemon moves
        to sessions. A snapshot with no twin leaves the chats untouched.
"#;

pub fn run(args: &[String]) {
    match args {
        [word, rest @ ..] if word == "restore" => {
            set_command_path("db restore");
            if rest.iter().any(|arg| is_help_arg(arg)) {
                return outprint!("{HELP}");
            }
            restore(restore_source(rest));
        }
        [word, ..] if !is_help_arg(word) => {
            record_usage_error("db", UNKNOWN_COMMAND);
            errprintln!("db: unknown command {}", golang::quote(word));
            errprint!("{HELP}");
            exit(2);
        }
        _ => outprint!("{HELP}"),
    }
}

fn restore_source(args: &[String]) -> &str {
    let (source, extra) = match args {
        [source, extra @ ..] if !source.starts_with('-') => (source.as_str(), extra),
        extra => ("latest", extra),
    };
    let Some(argument) = extra.first() else {
        return source;
    };
    if argument.starts_with('-') {
        record_usage_error("db restore", UNKNOWN_FLAG);
        errprintln!("db restore: unknown flag {}", golang::quote(argument));
    } else {
        errprintln!(
            "db restore: unexpected argument {}",
            golang::quote(argument)
        );
    }
    exit(2);
}

/// What `--check-schema` runs.
pub fn check_schema(args: &[String]) {
    let [database] = args else {
        errprintln!("usage: attn --check-schema <database>");
        exit(2);
    };
    if let Err(err) = disk(|fs| migrations::check_schema(fs, Path::new(database))) {
        errprintln!("{err}");
        exit(1);
    }
}

fn restore(source: &str) {
    let restored = disk(|fs| {
        config::validate_session_home(fs)?;
        let within = |name| filepath::join(&[&config::data_dir(), name]);
        restore_database(
            fs,
            &config::db_path(),
            &within("backups"),
            source,
            &within("attn.pid"),
        )
    });
    let restored = restored.unwrap_or_else(|err| {
        errprintln!("attn db restore: {err}");
        exit(1);
    });
    for file in &restored {
        file.report();
    }
    if let [database] = &restored[..] {
        outprintln!(
            "chats left untouched: no backup of them was taken with {}",
            database.from.as_deref().unwrap_or_default()
        );
    }
    outprintln!(
        "conversation archives preserved; known archives are pinned until you unkeep or forget them"
    );
    outprintln!("start the daemon when ready (e.g. `attn daemon ensure`, or reopen the app)");
}

#[methods]
impl Restored {
    fn new(live: String, from: Option<String>) -> Restored {
        Restored {
            live,
            from,
            staged: None,
            preserved_as: None,
        }
    }

    fn report(&self) {
        let name = filepath::base(&self.live);
        if let Some(from) = &self.from {
            outprintln!("restored {name} from: {from}");
        }
        match &self.preserved_as {
            Some(preserved) => outprintln!("previous {name} preserved as: {preserved}"),
            None if self.from.is_some() => {
                outprintln!("no previous {name} existed to preserve")
            }
            None => {}
        }
    }
}

fn stat(fs: &Fs, path: &str) -> Result<std::fs::Metadata, PathError> {
    fs.metadata(path)
        .map_err(|err| PathError::new("stat", path, err))
}

fn is_missing(err: &PathError) -> bool {
    err.err.kind() == ErrorKind::NotFound
}

/// Go's os.Rename, with its error.
fn rename(fs: &Fs, from: &str, to: &str) -> Result<(), PathError> {
    fs.rename(from, to).map_err(|err| {
        let said = format!("rename {from} {to}: {}", os_error(&err));
        PathError::from(io::Error::new(err.kind(), said))
    })
}

fn restore_database(
    fs: &Fs,
    database: &str,
    backups: &str,
    source: &str,
    pid_path: &str,
) -> Result<Vec<Restored>, String> {
    let _held_until_restored = acquire_daemon_lock(fs, pid_path)?;
    let source = match source.trim() {
        "" | "latest" => latest_rotating_backup(fs, backups)?,
        named => named.to_string(),
    };
    let taken = stat(fs, &source).map_err(|err| format!("backup file {source}: {err}"))?;
    if !taken.is_file() {
        return Err(format!("backup source {source} is not a regular file"));
    }
    if let Ok(live) = fs.metadata(database)
        && (live.dev(), live.ino()) == (taken.dev(), taken.ino())
    {
        return Err(format!(
            "backup source {source} is the live database at {database}; choose a snapshot from the backups directory instead"
        ));
    }

    let live = |name| filepath::join(&[&filepath::dir(database), name]);
    let taken_with = |twin: Option<PathBuf>, is_there: fn(&Metadata) -> bool| {
        let twin = twin.filter(|twin| fs.metadata(twin).is_ok_and(|info| is_there(&info)))?;
        Some(twin.to_string_lossy().into_owned())
    };
    let sessions = backup::chat_sessions_backup(Path::new(&source));
    let sessions = taken_with(sessions, Metadata::is_dir);
    let log = match &sessions {
        Some(_) => None,
        None => taken_with(
            backup::chat_log_backup(Path::new(&source)),
            Metadata::is_file,
        ),
    };
    let mut files = vec![Restored::new(database.into(), Some(source))];
    if sessions.is_some() || log.is_some() {
        files.push(Restored::new(live(chatlog::SESSIONS_NAME), sessions));
        files.push(Restored::new(live(chatlog::FILE_NAME), log));
    }

    let mut placed = 0;
    if let Err(err) = put_in_place(fs, &mut files, &mut placed) {
        let mut rollback_errors = Vec::new();
        for file in &files[..placed] {
            if let Some(staged) = &file.staged
                && let Err(undo_err) = fs.rename(&file.live, staged)
            {
                rollback_errors.push(format!("rollback {} to {staged}: {undo_err}", file.live));
            }
        }
        for file in &files {
            rollback_errors.extend(file.undo(fs));
        }
        if rollback_errors.is_empty() {
            return Err(err);
        }
        return Err(format!(
            "{err}; rollback failed: {}",
            rollback_errors.join("; ")
        ));
    }
    Ok(files)
}

fn put_in_place(fs: &Fs, files: &mut [Restored], placed: &mut usize) -> Result<(), String> {
    for file in files.iter_mut() {
        if let Some(from) = &file.from {
            let staged = stage(fs, from, &file.live);
            file.staged = Some(staged.map_err(|err| format!("stage backup {from}: {err}"))?);
        }
    }
    if let Some(database) = &files[0].staged {
        pin_conversation_archives(fs, database)
            .map_err(|err| format!("preserve conversation archives: {err}"))?;
    }
    for file in files.iter_mut() {
        match stat(fs, &file.live) {
            Ok(_) => file.preserved_as = Some(preserve(fs, &file.live)?),
            Err(err) if is_missing(&err) => {
                for suffix in ["-wal", "-shm"] {
                    let _ = fs.remove_file(format!("{}{suffix}", file.live));
                }
            }
            Err(err) => return Err(format!("stat existing db {}: {err}", file.live)),
        }
    }
    for file in files.iter() {
        if let Some(staged) = &file.staged {
            rename(fs, staged, &file.live)
                .map_err(|err| format!("move staged backup into place: {err}"))?;
        }
        *placed += 1;
    }
    Ok(())
}

/// Pins every archive that the restored database knows and that is still on disk, so nothing deletes it.
fn pin_conversation_archives(fs: &Fs, database: &str) -> Result<(), String> {
    let archives = config::conversations_dir();
    match stat(fs, &archives) {
        Err(err) if is_missing(&err) => return Ok(()),
        found => found.map_err(|err| err.to_string())?,
    };
    block_on(async {
        let opened = open_upgraded_store(fs, Path::new(database), &stamp_to_stderr)
            .map_err(|err| err.error.to_string())?;
        let store = store_over(database, opened)?;
        let pinned = pin_kept_conversations(fs, &store, &archives).await;
        let closed = store.close().await.map_err(|err| err.to_string());
        match (pinned, closed) {
            (Err(err), Err(unclosed)) => Err(format!("{err}\n{unclosed}")),
            (pinned, closed) => pinned.and(closed),
        }
    })
}

async fn pin_kept_conversations(fs: &Fs, store: &Store, archives: &str) -> Result<(), String> {
    let kept = store.kept_conversations().await;
    let kept = kept.map_err(|err| err.to_string())?;
    let pins = store.conversation_pins().await;
    let pins = pins.map_err(|err| err.to_string())?;
    for kept in kept {
        let archive = format!("{}.tar.zst", kept.resume_id);
        let archive = filepath::join(&[archives, &kept.agent, &archive]);
        if stat(fs, &archive).is_err_and(|err| is_missing(&err)) {
            continue;
        }
        let (agent, resume_id) = (kept.agent.clone(), kept.resume_id.clone());
        let retained = KeptConversation {
            released_at: None,
            deleted_at: None,
            deleted_by: String::new(),
            ..kept
        };
        let put = store.put_kept_conversation(retained).await;
        put.map_err(|err| err.to_string())?;
        if !pins
            .iter()
            .any(|pin| pin.agent == agent && pin.resume_id == resume_id)
        {
            let now = clock::process().wall();
            let pinned = store
                .pin_conversation(&agent, &resume_id, "", now, Vec::new())
                .await;
            pinned.map_err(|err| err.to_string())?;
        }
    }
    Ok(())
}

pub(super) fn stamp_to_stderr(line: String) {
    errprintln!("{} {line}", golang::log_stamp(clock::process().wall()));
}

/// The store over databases that are open. It wants a runtime.
pub(super) fn store_over(database: &str, opened: OpenStore) -> Result<Store, String> {
    let databases = Opened {
        path: database.into(),
        home: opened.home,
        machine: opened.machine,
        mirror: opened.mirror,
    };
    let options = Options {
        clock: clock::process(),
        logf: Arc::new(stamp_to_stderr),
        open_mirror: Box::new(|fs, path| {
            mirror_db::open(fs, path, &stamp_to_stderr).map_err(|err| err.to_string())
        }),
    };
    Store::over(databases, options).map_err(|err| err.to_string())
}

/// Moves a database aside with what SQLite keeps beside it, all of it or nothing.
fn preserve(fs: &Fs, database: &str) -> Result<String, String> {
    let base = format!(
        "{database}.pre-restore-{}",
        golang::stamp(clock::process().wall())
    );
    let mut preserved = base.clone();
    let mut number = 2;
    while !is_free(fs, &preserved)
        .map_err(|err| format!("check preserve target {preserved}: {err}"))?
    {
        preserved = format!("{base}-{number}");
        number += 1;
    }

    rename(fs, database, &preserved)
        .map_err(|err| format!("preserve existing db {database}: {err}"))?;
    let mut moved = vec![(database.to_string(), preserved.clone())];
    for suffix in ["-wal", "-shm"] {
        let (from, to) = (
            format!("{database}{suffix}"),
            format!("{preserved}{suffix}"),
        );
        match rename(fs, &from, &to) {
            Ok(()) => moved.push((from, to)),
            Err(err) if is_missing(&err) => {}
            Err(err) => {
                let refused = format!("preserve existing db sidecar {from}: {err}");
                let mut stuck = Vec::new();
                for (from, to) in moved.iter().rev() {
                    if let Err(err) = rename(fs, to, from) {
                        stuck.push(format!("restore {from}: {err}"));
                    }
                }
                return Err(match stuck.is_empty() {
                    true => refused,
                    false => format!("{refused} (rollback also failed: {})", stuck.join("\n")),
                });
            }
        }
    }
    Ok(preserved)
}

fn is_free(fs: &Fs, database: &str) -> Result<bool, String> {
    for suffix in ["", "-wal", "-shm"] {
        let path = format!("{database}{suffix}");
        match stat(fs, &path) {
            Ok(_) => return Ok(false),
            Err(err) if is_missing(&err) => {}
            Err(err) => return Err(format!("stat {path}: {err}")),
        }
    }
    Ok(true)
}

fn latest_rotating_backup(fs: &Fs, dir: &str) -> Result<String, String> {
    let names =
        backup::rotating(fs, Path::new(dir)).map_err(|err| format!("read backups: {err}"))?;
    match names.last() {
        Some(newest) => Ok(filepath::join(&[dir, newest])),
        None => Err(format!("no rotating backups found in {dir}")),
    }
}

/// Copies a backup, which can be a folder of files, beside `live`, so that a rename can put it in place.
fn stage(fs: &Fs, from: &str, live: &str) -> Result<String, PathError> {
    if !stat(fs, from)?.is_dir() {
        return stage_copy(fs, from, live);
    }
    let staged = format!(
        "{live}.restore-tmp-{}",
        golang::stamp(clock::process().wall())
    );
    let copied = copy_folder(fs, from, &staged);
    if copied.is_err() {
        let _ = fs.remove_dir_all(&staged);
    }
    copied.map(|()| staged)
}

fn copy_folder(fs: &Fs, from: &str, to: &str) -> Result<(), PathError> {
    let failed = |op, path| move |err| PathError::new(op, path, err);
    fs.create_dir(to, 0o700).map_err(failed("mkdir", to))?;
    for file in fs.list(from).map_err(failed("open", from))? {
        let file = file.to_string_lossy();
        let live = filepath::join(&[to, filepath::base(&file)]);
        let staged = stage_copy(fs, &file, &live)?;
        rename(fs, &staged, &live)?;
    }
    Ok(())
}

/// Copies a backup to a new file beside `live`, so a rename can put it in place.
fn stage_copy(fs: &Fs, from: &str, live: &str) -> Result<String, PathError> {
    let mut source = fs
        .open(OpenOptions::new().read(true), from)
        .map_err(|err| PathError::new("open", from, err))?;
    let mode = source
        .metadata()
        .map_err(|err| PathError::new("stat", from, err))?
        .mode();
    let (dir, prefix) = (
        filepath::dir(live),
        format!("{}.restore-tmp-", filepath::base(live)),
    );
    let (mut copy, staged) = fs
        .create_temp(&dir, &prefix)
        .map_err(|err| PathError::new("open", &filepath::join(&[&dir, &prefix]), err))?;
    let staged = staged.to_string_lossy().into_owned();
    let mut fill = || {
        copy.set_permissions(Permissions::from_mode(mode & 0o777))?;
        io::copy(&mut source, &mut copy)?;
        copy.sync_all()
    };
    let filled = fill().and_then(|()| files::close(copy));
    if let Err(err) = filled {
        let _ = fs.remove_file(&staged);
        return Err(PathError::new("write", &staged, err));
    }
    Ok(staged)
}

/// The lock that a running daemon holds. The file says that its holder is no daemon, and closing it ends the lock.
fn acquire_daemon_lock(fs: &Fs, pid_path: &str) -> Result<File, String> {
    let mut how = OpenOptions::new();
    how.read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o644);
    let mut file = fs.open(&how, pid_path).map_err(|err| {
        let err = PathError::new("open", pid_path, err);
        format!("open pid file {pid_path}: {err}")
    })?;
    file.try_lock().map_err(|err| match err {
        TryLockError::WouldBlock => {
            "the attn daemon is running; stop it first (quit the app, or `attn daemon stop`) before restoring the database".to_string()
        }
        TryLockError::Error(err) => format!("cannot determine daemon state: {}", os_error(&err)),
    })?;
    let mut stamp = || {
        let failed = |op| move |err| PathError::new(op, pid_path, err);
        file.set_len(0).map_err(failed("truncate"))?;
        file.write_all(NON_DAEMON_HOLDER.as_bytes())
            .map_err(failed("write"))?;
        file.sync_all().map_err(failed("sync"))
    };
    stamp().map_err(|err| format!("stamp non-daemon holder sentinel: {err}"))?;
    Ok(file)
}
