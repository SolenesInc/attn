//! Moves the chats of the chat log, which had all of them in one SQL database, to a session each. The log stays among the
//! sessions as the attn that wrote it left it, so that attn can still open it. Only a chat that could not leave it is read from
//! it again.

mod migrate;

pub use migrate::migrations;

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;
use std::rc::Rc;

use attn_foundation::crashpoint;
use attn_rt::bus::Logf;
use attn_rt::files::Fs;
use attn_rt::golang::{filepath, stamp};
use attn_rt::{clock, db};
use rusqlite::{Connection, Transaction, TransactionBehavior};

use super::kernel::{new_session, one_thread, remove_session, session_folder, session_path};
use super::session::Old;
use super::{Result, no_home_setting};
use crate::Error;

/// The chat log, beside attn.db, until its chats are in sessions.
pub const FILE_NAME: &str = "chatlog.db";

/// Ends the name of the file that says which log, of those among the sessions, still has the chat.
pub(super) const UNCONVERTED: &str = ".unconverted";

const CONVERTING: &str = "chat-converting";
const CONVERTED: &str = "chat-converted";

/// Why each chat that is still in a log could not leave it.
pub(super) type Unconverted = BTreeMap<String, String>;

pub(super) fn unconverted_path(dir: &str, chat: &str) -> String {
    filepath::join(&[&session_folder(dir), &format!("{chat}{UNCONVERTED}")])
}

/// Puts every chat that is still in a log into a session. What was cut off before is done again, and a chat that has its
/// session keeps it. One that cannot be read stays in its log until the next start, and the others go on.
pub(super) fn convert(fs: &Fs, dir: &str, logf: &Logf) -> Result<Unconverted> {
    let (log, folder) = (filepath::join(&[dir, FILE_NAME]), session_folder(dir));
    let mut left = still_in_logs(fs, &folder)?;
    let runtime = one_thread()?;
    let mut unconverted = Unconverted::new();
    let moves = |tx: &Transaction, chat: &str| -> Result<()> {
        let (session, marker) = (session_path(dir, chat), unconverted_path(dir, chat));
        if fs.metadata(&session).is_err() {
            let moved = runtime.block_on(convert_chat(fs, tx, chat, &session))?;
            logf(format!("chat {chat}: moved to a session: {moved}"));
            crashpoint::at_blocking(CONVERTED);
        }
        match fs.remove_file(marker) {
            Err(err) if err.kind() != ErrorKind::NotFound => Err(err.into()),
            _ => Ok(()),
        }
    };
    let mut stays = |chat: String, why: &Error| {
        logf(format!("chat {chat}: not moved to a session: {why}"));
        unconverted.insert(chat, why.to_string());
    };
    if fs.metadata(&log).is_ok() {
        let name = unused_name(fs, &folder);
        read_log(fs, &log, |tx| {
            for chat in chats(tx)? {
                left.remove(&chat);
                if let Err(err) = moves(tx, &chat) {
                    fs.write(unconverted_path(dir, &chat), &name, 0o600)?;
                    stays(chat, &err);
                }
            }
            Ok(())
        })?;
        fs.rename(&log, filepath::join(&[&folder, &name]))?;
    }
    for (chat, name) in left {
        let log = filepath::join(&[&folder, &name]);
        if let Err(err) = read_log(fs, &log, |tx| moves(tx, &chat)) {
            stays(chat, &err);
        }
    }
    Ok(unconverted)
}

/// Reads a log at the newest schema, and leaves it at the schema that it has.
fn read_log(fs: &Fs, log: &str, read: impl FnOnce(&Transaction) -> Result<()>) -> Result<()> {
    if let Err(err) = fs.metadata(log) {
        return Err(format!("the chat log at {log} cannot be read: {err}").into());
    }
    let mut db = db::connect(fs, Path::new(log), no_home_setting)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    migrate::migrate(&tx, log)?;
    read(&tx)?;
    tx.rollback()?;
    Ok(into_one_file(&db)?)
}

fn unused_name(fs: &Fs, folder: &str) -> String {
    let first = format!("{FILE_NAME}.converted-{}", stamp(clock::process().wall()));
    let mut name = first.clone();
    let mut nth = 1;
    while fs.metadata(filepath::join(&[folder, &name])).is_ok() {
        nth += 1;
        name = format!("{first}-{nth}");
    }
    name
}

fn chats(tx: &Transaction) -> Result<Vec<String>> {
    let mut chats = tx.prepare("SELECT id FROM chat ORDER BY id")?;
    let chats = chats.query_map([], |row| row.get(0))?;
    Ok(chats.collect::<rusqlite::Result<_>>()?)
}

/// The chats that could not leave their log, each with the name of that log in the folder of the sessions.
pub(super) fn still_in_logs(fs: &Fs, folder: &str) -> Result<BTreeMap<String, String>> {
    let mut left = BTreeMap::new();
    for file in fs.list(folder)? {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let Some(chat) = name.strip_suffix(UNCONVERTED) else {
            continue;
        };
        match fs.read_to_string(&file) {
            Ok(log) => left.insert(chat.into(), log),
            Err(err) if err.kind() == ErrorKind::NotFound => None,
            Err(err) => return Err(err.into()),
        };
    }
    Ok(left)
}

/// Makes the session under another name, so that one with its own name is whole.
async fn convert_chat(fs: &Fs, tx: &Transaction<'_>, chat: &str, path: &Path) -> Result<String> {
    let old = Old::read(tx, chat)?;
    let moved = old.to_string();
    let unfinished = path.with_extension("unfinished");
    remove_session(fs, &unfinished)?;
    let (session, file) = new_session(fs, &unfinished).await?;
    old.store(&session).await?;
    session.close().await?;
    drop(session);
    into_one_file(&file)?;
    let file = Rc::into_inner(file).ok_or("chatlog: a closed session still has its file")?;
    file.close().map_err(|(_, err)| err)?;
    crashpoint::at_blocking(CONVERTING);
    fs.rename(&unfinished, path)?;
    Ok(moved)
}

/// Writes all that SQLite keeps beside the database into it, and fails when that cannot be, where a mere close says nothing.
fn into_one_file(db: &Connection) -> rusqlite::Result<()> {
    db.query_row("PRAGMA journal_mode = DELETE", [], |_| Ok(()))
}
