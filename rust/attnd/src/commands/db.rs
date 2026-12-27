use std::fs::{File, OpenOptions, Permissions, TryLockError};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;

use attn_foundation::config;
use attn_harness::chatlog;
use attn_machine::daemonctl::NON_DAEMON_HOLDER;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::{clock, golang};
use attn_schema::{OpenStore, backup, migrations, mirror_db, open_upgraded_store};
use attn_store::{KeptConversation, Opened, Options, Store};

use super::analytics::{UNKNOWN_COMMAND, exit, record_usage_error, set_command_path};
use super::output::{errprint, errprintln, outprint, outprintln};
use super::{block_on, disk, is_help_arg};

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

        chatlog.db, the chat log beside home.db, is restored with it when the
        snapshot has a chatlog-<timestamp>.db twin in its directory; the daemon
        takes one with each rotating backup once a chat has opened the chat
        log. The current chatlog.db is preserved the same way, as
        chatlog.db.pre-restore-<UTC timestamp>. A snapshot with no twin leaves
        chatlog.db untouched.
"#;

pub fn run(args: &[String]) {
    match args {
        [word, rest @ ..] if word == "restore" => {
            set_command_path("db restore");
            if rest.iter().any(|arg| is_help_arg(arg)) {
                return outprint!("{HELP}");
            }
            restore(rest.first().map_or("latest", String::as_str));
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
    let (database, chat_log) = restored.unwrap_or_else(|err| {
        errprintln!("attn db restore: {err}");
        exit(1);
    });
    database.report("home.db");
    match chat_log {
        Some(chat_log) => chat_log.report(chatlog::FILE_NAME),
        None => outprintln!(
            "chatlog.db left untouched: no chat log backup was taken with {}",
            database.from
        ),
    }
    outprintln!(
        "conversation archives preserved; known archives are pinned until you unkeep or forget them"
    );
    outprintln!("start the daemon when ready (e.g. `attn daemon ensure`, or reopen the app)");
}

struct Restored {
    live: String,
    from: String,
    /// The copy beside the live file, once it is made.
    staged: Option<String>,
    preserved_as: Option<String>,
}

impl Restored {
    fn new(live: String, from: String) -> Restored {
        Restored {
            live,
            from,
            staged: None,
            preserved_as: None,
        }
    }

    fn report(&self, name: &str) {
        outprintln!("restored {name} from: {}", self.from);
        match &self.preserved_as {
            Some(preserved) => outprintln!("previous {name} preserved as: {preserved}"),
            None => outprintln!("no previous {name} existed to preserve"),
        }
    }

    fn undo(&self, fs: &Fs) {
        if let Some(preserved) = &self.preserved_as {
            for suffix in ["", "-wal", "-shm"] {
                let _ = fs.rename(
                    format!("{preserved}{suffix}"),
                    format!("{}{suffix}", self.live),
                );
            }
        }
        if let Some(staged) = &self.staged {
            let _ = fs.remove_file(staged);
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
) -> Result<(Restored, Option<Restored>), String> {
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

    let twin = backup::chat_log_backup(Path::new(&source));
    let twin = twin.filter(|twin| fs.metadata(twin).is_ok_and(|info| info.is_file()));
    let mut files = vec![Restored::new(database.into(), source)];
    files.extend(twin.map(|twin| {
        let live = filepath::join(&[&filepath::dir(database), chatlog::FILE_NAME]);
        Restored::new(live, twin.to_string_lossy().into_owned())
    }));

    let mut placed = 0;
    if let Err(err) = put_in_place(fs, &mut files, &mut placed) {
        for file in &files[..placed] {
            if let Some(staged) = &file.staged {
                let _ = fs.rename(&file.live, staged);
            }
        }
        for file in &files {
            file.undo(fs);
        }
        return Err(err);
    }
    let mut files = files.into_iter();
    let restored = files.next().expect("home.db is always restored");
    Ok((restored, files.next()))
}

fn put_in_place(fs: &Fs, files: &mut [Restored], placed: &mut usize) -> Result<(), String> {
    for file in files.iter_mut() {
        let staged = stage_copy(fs, &file.from, &file.live)
            .map_err(|err| format!("stage backup {}: {err}", file.from))?;
        file.staged = Some(staged);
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
            *placed += 1;
        }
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
        let opened =
            open_upgraded_store(fs, Path::new(database)).map_err(|err| err.error.to_string())?;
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
        logf: Arc::new(|line| {
            errprintln!("{} {line}", golang::log_stamp(clock::process().wall()));
        }),
        open_mirror: Box::new(|fs, path| mirror_db::open(fs, path).map_err(|err| err.to_string())),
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
