use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use attn_asks::homemove;
use attn_asks::homemove::{
    ApplyHooks, NOTEBOOK_SYNC_STATE, Outcome, OwnDatabases, Record, Side, Step,
};
use attn_foundation::config;
use attn_rt::bus::Logf;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::os_error;
use attn_rt::{CancelCtx, gojson, golang};
use attn_schema::migrations::latest_schema_version;
use attn_store::{
    MovedHome, MovedHomeFiles, build_moved_home, forget_secrets_in_keychain, keep_moved_secrets,
};
use tokio::runtime::Handle;

use crate::home::home_move::target::moved_home_path;
use crate::home::home_move_unit::{at, is_there, write_private};
use attnd_state::documents::notebook_sync::state::NotebookState;

/// Ends or undoes a move of the home that the daemon stopped in the middle of. For a thread that may block inside the
/// runtime, before anything opens the store.
pub fn settle_home_move_at_start(
    fs: &Fs,
    data_root: &Path,
    daemon_id: &str,
    logf: &Logf,
) -> Result<(), String> {
    let (root, db) = (data_root.to_string_lossy(), config::db_path());
    let hooks = ApplyHooks {
        prepare_database: &|record, own| {
            rebuild_moved_home(fs, &root, daemon_id, record, own, logf)
        },
        before_applied: &|record| {
            if record.side != Side::From {
                return Ok(());
            }
            let kept = keep_notebook_as_copy(fs, &root);
            kept.map_err(|err| {
                format!("keep the Notebook in place after move {}: {err}", record.id)
            })
        },
    };
    let applied = homemove::apply(fs, &root, &db, &hooks)
        .map_err(|failed| format!("apply move {}: {}", failed.id, failed.why))?;
    let mut record = match applied {
        Outcome::Waits(None) => return Ok(()),
        Outcome::Waits(Some(record)) => record,
        Outcome::Applied(record) => {
            let side = if record.side == Side::From {
                "from"
            } else {
                "to"
            };
            logf(format!(
                "home move {}: applied on this machine ({side})",
                record.id
            ));
            record
        }
    };
    if record.step == Step::RollingBack {
        let id = record.id.clone();
        record = homemove::rollback(fs, &root, &db, &id)
            .map_err(|err| format!("roll back move {id}: {err}"))?;
        logf(format!("home move {id}: rolled back on this machine"));
        if record.side == Side::To {
            #[expect(
                clippy::disallowed_methods,
                reason = "home move settles synchronously at daemon startup before the store opens"
            )]
            let forgotten = Handle::current().block_on(forget_secrets_in_keychain(daemon_id));
            if let Err(err) = forgotten {
                logf(format!(
                    "home move {id}: the rolled-back target keeps the home's secrets in its keychain: {err}"
                ));
            }
        }
    }
    if matches!(record.step, Step::Applied | Step::RolledBack) {
        let _ = fs.remove_file(homemove::snapshot(&root, &record.id));
        let _ = fs.remove_dir_all(homemove::chats_snapshot(&root, &record.id));
    }
    Ok(())
}

/// Builds the new home's database again, now that nothing writes this machine's own any more, and puts the home's secrets
/// into the keychain.
fn rebuild_moved_home(
    fs: &Fs,
    root: &str,
    daemon_id: &str,
    record: &Record,
    own: OwnDatabases<'_>,
    logf: &Logf,
) -> Result<(), String> {
    if record.side != Side::To {
        return Ok(());
    }
    let id = &record.id;
    let (snapshot, staged) = (
        homemove::snapshot(root, id),
        homemove::staged_database(root, id),
    );
    if !is_there(fs, &snapshot) || !is_there(fs, &staged) {
        return Ok(());
    }
    let from = moved_home_path(root, id);
    let moved = fs.read(&from).map_err(at("open", &from))?;
    let moved: MovedHome = gojson::parse(&moved).map_err(|err| err.to_string())?;
    let rebuilt = format!("{staged}.rebuilt");
    let files = MovedHomeFiles {
        snapshot: snapshot.into(),
        target_home: own.home.map(PathBuf::from),
        target_mirror: own.mirror.map(PathBuf::from),
        out: rebuilt.clone().into(),
    };
    let ctx = CancelCtx::background();
    let (keeps, daemon_id, logf) = (ctx.clone(), daemon_id.to_string(), logf.clone());
    let schema = latest_schema_version();
    let build = build_moved_home(&ctx, moved, files, schema, move |tx| {
        keep_moved_secrets(&keeps, tx, &daemon_id, |line| logf(line))
    });
    #[expect(
        clippy::disallowed_methods,
        reason = "home move settles synchronously at daemon startup before the store opens"
    )]
    Handle::current()
        .block_on(build)
        .map_err(|err| format!("build the new home's database for move {id}: {err}"))?;
    fs.rename(&rebuilt, &staged)
        .map_err(|err| format!("rename {rebuilt} {staged}: {}", os_error(&err)))
}

/// The Notebook of the home that left stays where it is, as this outpost's copy.
fn keep_notebook_as_copy(fs: &Fs, root: &str) -> Result<(), String> {
    let path = filepath::join(&[root, NOTEBOOK_SYNC_STATE]);
    let written = match fs.read(&path) {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        read => read.map_err(at("open", &path))?,
    };
    let mut state: NotebookState = gojson::parse(&written).map_err(|err| err.to_string())?;
    for folder in state.folders.iter_mut().flat_map(BTreeMap::values_mut) {
        let marks = filepath::join(&[&folder.root, ".attn"]);
        fs.create_dir_all(&marks, 0o700)
            .map_err(at("mkdir", &marks))?;
        write_private(fs, &filepath::join(&[&marks, "notebook-sync"]), b"")?;
        folder.initialized = true;
        folder.go_home.clear();
    }
    let written = golang::json(&state).map_err(|err| err.to_string())?;
    let unfinished = format!("{path}.tmp");
    write_private(fs, &unfinished, written.as_bytes())?;
    fs.rename(&unfinished, &path)
        .map_err(|err| format!("rename {unfinished} {path}: {}", os_error(&err)))
}
