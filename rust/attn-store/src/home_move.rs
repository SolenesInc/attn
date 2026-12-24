use std::io::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use attn_foundation::setting;
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::PathError;
use attn_rt::golang::{self, zero_if_null};
use attn_rt::{CancelCtx, clock, db};
use rusqlite::{Connection, ToSql, params};
use serde::{Deserialize, Serialize};

use crate::error::{Doing, Result, StoreError};
use crate::files::begin;
use crate::home_paths::rewrite_home_bound_paths;
use crate::machines::{TRANSPORT_REVERSE, outpost_write_result};
use crate::mirror_store::ended;
use crate::sql::Sql;
use crate::storage_split::remove_sqlite_files;
use crate::store::home_setting;
use crate::writes::Writes;

/// A Notebook folder of the old home, and where its copy is on the new one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PathRemap {
    pub from: String,
    pub to: String,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "zero_if_null"
    )]
    pub profiles: Vec<String>,
}

/// What the machine `target` has to know to be the home in place of `home`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct MovedHome {
    pub home: String,
    pub target: String,
    pub home_transport: String,
    pub home_dial: String,
    pub home_host_key: String,
    #[serde(rename = "HomeDaemonID")]
    pub home_daemon_id: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub remaps: Vec<PathRemap>,
    pub target_stream: String,
    pub home_dir: String,
}

/// The databases that a moved home is built from, all on the machine it moves to.
#[derive(Debug, Clone)]
pub struct MovedHomeFiles {
    /// A copy of the old home's home.db.
    pub snapshot: PathBuf,
    pub target_home: Option<PathBuf>,
    pub target_mirror: Option<PathBuf>,
    pub out: PathBuf,
}

/// Writes the home.db of the home that moved, from a copy of the old home's. `schema` is the newest one of this build.
/// `keep_secrets` puts the home's secrets into this machine's keychain, in the transaction that writes the rest; Go does
/// that itself, in secrets.go.
pub async fn build_moved_home(
    ctx: &CancelCtx,
    moved: MovedHome,
    files: MovedHomeFiles,
    schema: i64,
    keep_secrets: impl FnOnce(&Connection) -> Result<()> + Send + 'static,
) -> Result<()> {
    let ctx = ctx.clone();
    files::run(move |fs| {
        if moved.home_transport != "ssh" && moved.home_transport != TRANSPORT_REVERSE {
            return Err(StoreError::new(format!(
                "the old home cannot be reached as {}",
                golang::quote(&moved.home_transport)
            )));
        }
        schema_of_this_build(fs, &files.snapshot, schema)?;
        copy_snapshot(fs, &files.snapshot, &files.out)?;
        let there = |path: Option<PathBuf>| path.filter(|path| fs.metadata(path).is_ok());
        let own_home = there(files.target_home);
        let mirror = there(files.target_mirror);
        let (has_own_home, has_mirror) = (own_home.is_some(), mirror.is_some());
        let own_home = own_home.map(|path| ("target_home", path));
        let mirror = mirror.map(|path| ("target_mirror", path));
        let attached: Vec<_> = own_home.into_iter().chain(mirror).collect();
        rewrite_with(fs, &ctx, &files.out, &attached, |tx| {
            exchange_machines(tx, &moved)?;
            if has_mirror {
                take_runtimes(tx, &moved.target)?;
            }
            tx.exec("DELETE FROM main.outpost_outbox", [])
                .doing(|| "clear outpost_outbox")?;
            if !moved.target_stream.is_empty() && has_own_home {
                forward_analytics(tx, &moved.target_stream)
                    .doing(|| "forward this machine's unsent analytics")?;
            }
            move_notebook(tx, &moved.remaps)?;
            rewrite_home_bound_paths(tx, &moved.remaps, &moved.home_dir)
                .doing(|| "move home-bound paths into the Notebook copies")?;
            keep_secrets(tx).doing(|| "keep the home's secrets on this machine")
        })
    })
    .await
}

fn exchange_machines(tx: &Connection, moved: &MovedHome) -> Result<()> {
    let query = "SELECT id FROM main.machines WHERE transport = 'self'";
    let own: String = tx
        .value(query, [])
        .doing(|| "the snapshot names no home machine")?;
    if own != moved.home {
        return Err(StoreError::new(format!(
            "the snapshot is of machine {own}, not the home {}",
            moved.home
        )));
    }
    let paired = (!moved.home_host_key.is_empty()).then(|| {
        let at = golang::rfc3339_nano(clock::process().wall());
        (&moved.home_host_key, &moved.home_daemon_id, at)
    });
    tx.exec(
        "UPDATE main.machines SET transport = ?, destination = ?, host_key = ?, daemon_id = ?, paired_at = ? WHERE id = ?",
        params![
            moved.home_transport,
            moved.home_dial,
            paired.as_ref().map(|(key, _, _)| key),
            paired.as_ref().map(|(_, daemon, _)| daemon),
            paired.as_ref().map(|(_, _, at)| at),
            moved.home
        ],
    )?;
    let own = tx.exec(
        "UPDATE main.machines SET transport = 'self', destination = '', host_key = NULL, daemon_id = NULL, paired_at = NULL WHERE id = ?",
        [&moved.target],
    );
    outpost_write_result(&moved.target, own).doing(|| "the home has no row for the target")
}

/// What runs of the target's sessions is newer in its own mirror than in the home.
fn take_runtimes(tx: &Connection, target: &str) -> Result<()> {
    for statement in [
        "DELETE FROM main.session_runtime WHERE session_id IN (SELECT session_id FROM target_mirror.session_runtime WHERE session_id IN (SELECT id FROM main.sessions WHERE host = ?1))",
        "INSERT INTO main.session_runtime SELECT * FROM target_mirror.session_runtime WHERE session_id IN (SELECT id FROM main.sessions WHERE host = ?1)",
    ] {
        tx.exec(statement, [target]).doing(|| statement)?;
    }
    Ok(())
}

fn forward_analytics(tx: &Connection, stream: &str) -> rusqlite::Result<()> {
    tx.exec("INSERT INTO main.analytics_builds (build) SELECT build FROM target_home.analytics_builds WHERE id IN (SELECT build_id FROM target_home.analytics_outbox WHERE sent_at IS NULL) ON CONFLICT(build) DO NOTHING", [])?;
    tx.exec("INSERT INTO main.analytics_outbox (stream, seq, at, record, build_id)
					SELECT o.stream || ?1, o.seq, o.at, json_set(o.record, '$.stream', o.stream || ?1), (SELECT id FROM main.analytics_builds WHERE build = b.build)
					FROM target_home.analytics_outbox o LEFT JOIN target_home.analytics_builds b ON b.id = o.build_id
					WHERE o.sent_at IS NULL ORDER BY o.id
					ON CONFLICT(stream, seq) DO NOTHING", [stream])?;
    Ok(())
}

fn move_notebook(tx: &Connection, remaps: &[PathRemap]) -> Result<()> {
    for remap in remaps {
        let query = "UPDATE main.notebook_folders SET root_path = ? WHERE root_path = ?";
        tx.exec(query, [&remap.to, &remap.from])?;
        for profile in &remap.profiles {
            tx.exec(
                "INSERT INTO main.profile_settings (profile_id, key, value) VALUES (?, ?, ?) ON CONFLICT(profile_id, key) DO UPDATE SET value = excluded.value",
                [&**profile, &*setting::NOTEBOOK_ROOT.key, &*remap.to],
            )?;
        }
    }
    Ok(())
}

/// Writes the mirror.db of the machine that was the home, which is an outpost now. `open_mirror` makes an empty one.
pub async fn build_moved_outpost(
    ctx: &CancelCtx,
    snapshot: &Path,
    out: &Path,
    home: &str,
    machine: &str,
    open_mirror: impl FnOnce(&Fs, &Path) -> std::result::Result<Connection, String> + Send + 'static,
) -> Result<()> {
    let (ctx, snapshot, out) = (ctx.clone(), snapshot.to_path_buf(), out.to_path_buf());
    let (home, machine) = (home.to_string(), machine.to_string());
    files::run(move |fs| {
        remove_sqlite_files(fs, &out);
        drop(open_mirror(fs, &out)?);
        rewrite_with(fs, &ctx, &out, &[("home", snapshot)], |tx| {
            let both: [&dyn ToSql; 2] = [&machine, &home];
            for (statement, of) in [
                ("INSERT OR REPLACE INTO main.mirror_meta (singleton, home_id) VALUES (1, ?2)", &both[..]),
                ("INSERT INTO main.sessions SELECT * FROM home.sessions WHERE host = ?1 AND closed_at = ''", &both[..1]),
                ("INSERT INTO main.terminal_bindings SELECT * FROM home.terminal_bindings WHERE session_id IN (SELECT id FROM main.sessions)", &[]),
                ("INSERT INTO main.session_runtime SELECT * FROM home.session_runtime WHERE session_id IN (SELECT id FROM main.sessions)", &[]),
                ("INSERT INTO main.settings SELECT key, value FROM home.settings WHERE attn_home_setting(key)", &[]),
                ("INSERT INTO main.approval_rules SELECT * FROM home.approval_rules", &[]),
            ] {
                tx.exec(statement, of).doing(|| statement)?;
            }
            Ok(())
        })
    })
    .await
}

fn copy_snapshot(fs: &Fs, from: &Path, to: &Path) -> Result<()> {
    use std::fs::OpenOptions;
    use std::os::unix::fs::OpenOptionsExt;

    let opening = |path: &Path, err: Error| {
        StoreError::new(PathError::new("open", &path.to_string_lossy(), err).to_string())
    };
    let mut read = OpenOptions::new();
    let mut source = fs
        .open(read.read(true), from)
        .map_err(|err| opening(from, err))?;
    let mut write = OpenOptions::new();
    let write = write.create(true).write(true).truncate(true).mode(0o600);
    let mut copy = fs.open(write, to).map_err(|err| opening(to, err))?;
    let written = std::io::copy(&mut source, &mut copy).and_then(|_| files::close(copy));
    if let Err(err) = written {
        let _ = fs.remove_file(to);
        return Err(err.into());
    }
    Ok(())
}

/// One transaction on the database at `path` that reads the `attached` ones too. Nothing of it stays when it fails or
/// when `ctx` ends before the commit.
fn rewrite_with(
    fs: &Fs,
    ctx: &CancelCtx,
    path: &Path,
    attached: &[(&str, PathBuf)],
    rewrite: impl FnOnce(&Connection) -> Result<()>,
) -> Result<()> {
    ended(ctx)?;
    let mut conn = db::connect(fs, path, home_setting)?;
    Arc::new(Writes::default()).watch_home(&mut conn)?;
    for (alias, path) in attached {
        let from = format!("file:{}?mode=ro", path.display());
        conn.exec(&format!("ATTACH DATABASE ? AS {alias}"), [from])
            .doing(|| format!("attach {}", path.display()))?;
    }
    conn.pragma_update(Some("main"), "secure_delete", "ON")?;
    ended(ctx)?;
    let tx = begin(&conn)?;
    rewrite(&tx)?;
    ended(ctx)?;
    Ok(tx.commit()?)
}

fn schema_of_this_build(fs: &Fs, snapshot: &Path, latest: i64) -> Result<()> {
    let conn = db::connect_read_only(fs, snapshot)?;
    let query = "SELECT COALESCE(MAX(version), 0) FROM schema_migrations";
    let version: i64 = conn.value(query, [])?;
    if version != latest {
        return Err(StoreError::new(format!(
            "the home's database is at schema {version} and this machine's build at {latest}; both machines must run one build"
        )));
    }
    Ok(())
}
