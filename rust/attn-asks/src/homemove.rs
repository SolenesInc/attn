//! A home that moves to another machine: the record of the move on each side, and the swap of databases and files at the
//! next start, which goes on from wherever a crash left it.

mod record;
mod swap;

pub use record::{
    File, Machine, Record, Remap, Side, Step, StoppedRun, abort, latest, read, write,
};
pub use swap::{ApplyHooks, Failed, Outcome, OwnDatabases, apply, rollback};

use attn_harness::attention::DECISION_LOG_FILE;
use attn_harness::chatlog;
use attn_network::enrollment;
use attn_rt::golang::filepath::{clean, is_abs, join};
use attn_rt::golang::quote;

pub const DIR_NAME: &str = "home-move";

const HOME_DB_NAME: &str = "home.db";
const MACHINE_DB_NAME: &str = "machine.db";
const MIRROR_DB_NAME: &str = "mirror.db";

pub fn dir(data_root: &str, id: &str) -> String {
    join(&[data_root, DIR_NAME, id])
}

pub fn staged_database(data_root: &str, id: &str) -> String {
    join(&[&dir(data_root, id), HOME_DB_NAME])
}

pub fn staged_mirror(data_root: &str, id: &str) -> String {
    join(&[&dir(data_root, id), MIRROR_DB_NAME])
}

pub fn snapshot(data_root: &str, id: &str) -> String {
    join(&[&dir(data_root, id), "snapshot.db"])
}

/// The chats of a home that keeps them in the chat log.
pub fn staged_chat_log(data_root: &str, id: &str) -> String {
    join(&[&dir(data_root, id), chatlog::FILE_NAME])
}

pub fn staged_chats(data_root: &str, id: &str) -> String {
    join(&[&dir(data_root, id), chatlog::SESSIONS_NAME])
}

pub fn chats_snapshot(data_root: &str, id: &str) -> String {
    join(&[&dir(data_root, id), "chats-snapshot"])
}

pub fn staged_files(data_root: &str, id: &str) -> String {
    join(&[&dir(data_root, id), "files"])
}

fn pre_move(data_root: &str, id: &str) -> String {
    join(&[&dir(data_root, id), "pre-move"])
}

pub fn pre_move_database(data_root: &str, id: &str) -> String {
    join(&[&pre_move(data_root, id), HOME_DB_NAME])
}

pub fn pre_move_mirror(data_root: &str, id: &str) -> String {
    join(&[&pre_move(data_root, id), MIRROR_DB_NAME])
}

fn rolled_back(data_root: &str, id: &str) -> String {
    join(&[&dir(data_root, id), "rolled-back"])
}

/// What a move carries of the data folder.
pub const MOVING_ROOTS: [&str; 15] = [
    "crew",
    "attachments",
    "conversations",
    "said",
    "quick-captures",
    "plugins",
    "automation/occurrences",
    "automation/runs",
    "asks",
    "cloud_sign_key",
    "cloud_noise_key",
    "cloud_home_id",
    "analytics-secret",
    "analytics-token",
    DECISION_LOG_FILE,
];

pub const NOTEBOOK_SYNC_STATE: &str = "notebook-sync/state.json";

/// What the machine keeps through a move and the move writes anew.
pub const REWRITTEN_FILES: [&str; 2] = [enrollment::RECORD_FILE_NAME, NOTEBOOK_SYNC_STATE];

pub const NEVER_MOVES: [&str; 5] = [
    enrollment::DAEMON_ID_FILE_NAME,
    "agent-key",
    "bridge_host_key",
    "client-token",
    enrollment::RECORD_FILE_NAME,
];

/// Refuses a move that names anything but what a move carries.
pub fn check_roots(roots: &[impl AsRef<str>]) -> Result<(), String> {
    for root in roots.iter().map(AsRef::as_ref) {
        let carried = MOVING_ROOTS.contains(&root);
        if !carried || clean(root) != root || is_abs(root) || root.starts_with("..") {
            return Err(format!("a move does not carry {}", quote(root)));
        }
        let folder = format!("{root}/");
        let holds = |never: &&&str| **never == root || never.starts_with(&folder);
        if let Some(never) = NEVER_MOVES.iter().find(holds) {
            return Err(format!("a move never carries {never}"));
        }
    }
    Ok(())
}
