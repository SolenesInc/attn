//! The file half of Go's internal/store/mirror_db.go: mirror.db, an outpost's copy of what its home holds. Reading and
//! writing the copy belongs to the store.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use attn_rt::files::Fs;
use rusqlite::Connection;

use crate::Log;
use crate::error::{Context, Error, Result, rename_error};
use crate::machine_db::{self, AuxMigration, connect_aux, copy_table_rows, run_migrations};
use crate::migrations::{Body, backfill_standing_verdicts};
use crate::sqlite::{self, begin, in_memory};
use crate::{scan, schema_image, storage_split};

pub const FILE_NAME: &str = "mirror.db";

/// Where mirror.db belongs for the home.db at `home`.
pub fn path_beside(home: &Path) -> PathBuf {
    machine_db::sibling(home, FILE_NAME)
}

pub struct TableSpec {
    pub name: &'static str,
    pub primary_key: &'static str,
    /// The rows of a home.db from before the split that belong here.
    legacy_filter: &'static str,
}

pub const TABLES: &[TableSpec] = &[
    TableSpec {
        name: "terminal_bindings",
        primary_key: "terminal_id",
        legacy_filter: "session_id IN (SELECT id FROM sessions WHERE copied_from != '')",
    },
    TableSpec {
        name: "session_runtime",
        primary_key: "session_id",
        legacy_filter: "home_id != '' OR session_id IN (SELECT id FROM sessions WHERE copied_from != '')",
    },
    TableSpec {
        name: "sessions",
        primary_key: "id",
        legacy_filter: "copied_from != ''",
    },
    TableSpec {
        name: "approval_rules",
        primary_key: "id",
        legacy_filter: "copied_from != ''",
    },
    TableSpec {
        name: "settings",
        primary_key: "key",
        legacy_filter: "copied_from != ''",
    },
];

/// The table that a home sends rows of. It sends none of session_runtime.
pub fn table_for_copy(copy_table: &str) -> Option<&'static TableSpec> {
    TABLES
        .iter()
        .find(|table| table.name == copy_table && table.name != "session_runtime")
}

const META_TABLE: &str = "CREATE TABLE IF NOT EXISTS mirror_meta (
	singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
	home_id TEXT NOT NULL DEFAULT ''
)";

const VIEW: &str = "sessions_with_runtime";

#[derive(PartialEq, Eq)]
struct Column {
    name: String,
    kind: String,
    not_null: i64,
    default: Option<scan::Text>,
    primary_key: i64,
}

struct Schema {
    tables: Vec<String>,
    columns: Vec<Vec<Column>>,
    indexes: Vec<String>,
    view: String,
}

fn columns_of(conn: &Connection, table: &str) -> Result<Vec<Column>> {
    let mut statement = conn.prepare(
        "SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info(?) ORDER BY cid",
    )?;
    let mut rows = statement.query([table])?;
    let mut columns = Vec::new();
    while let Some(row) = rows.next()? {
        columns.push(Column {
            name: scan::text(row, 0)?.into_string(),
            kind: scan::text(row, 1)?.into_string(),
            not_null: scan::int(row, 2)?,
            default: scan::optional_text(row, 3)?,
            primary_key: scan::int(row, 4)?,
        });
    }
    Ok(columns)
}

fn indexes_of(conn: &Connection) -> Result<Vec<String>> {
    let mut statement = conn.prepare(
        "SELECT tbl_name, sql FROM sqlite_master WHERE type = 'index' AND sql IS NOT NULL ORDER BY name",
    )?;
    let mut rows = statement.query([])?;
    let mut indexes = Vec::new();
    while let Some(row) = rows.next()? {
        let table = scan::text(row, 0)?;
        let sql = scan::text(row, 1)?.into_string();
        if TABLES.iter().any(|spec| table == spec.name) {
            indexes.push(sql.trim().to_string());
        }
    }
    Ok(indexes)
}

fn sql_of(conn: &Connection, kind: &str, name: &str) -> Result<String> {
    let sql = "SELECT sql FROM sqlite_master WHERE type = ? AND name = ?";
    scan::one_row(conn, sql, [kind, name], |row| {
        Ok(scan::text(row, 0)?.into_string())
    })
}

static SCHEMA: OnceLock<Schema> = OnceLock::new();

/// The tables that mirror.db shares with home.db, as the schema image has them.
fn canonical(fs: &Fs, log: Log<'_>) -> Result<&'static Schema> {
    if let Some(schema) = SCHEMA.get() {
        return Ok(schema);
    }
    let image = schema_image::migrated_image(fs, log)
        .context(|| "load canonical home schema for mirror.db".to_string())?;
    let conn = schema_image::open_image(fs, &image)?;
    let mut tables = Vec::new();
    let mut columns = Vec::new();
    for spec in TABLES {
        tables.push(
            sql_of(&conn, "table", spec.name)
                .context(|| format!("read canonical DDL for {}", spec.name))?,
        );
        columns.push(
            columns_of(&conn, spec.name)
                .context(|| format!("read canonical columns for {}", spec.name))?,
        );
    }
    let indexes = indexes_of(&conn).context(|| "read canonical mirror indexes".to_string())?;
    let view = sql_of(&conn, "view", VIEW).context(|| format!("read canonical view {VIEW}"))?;
    Ok(SCHEMA.get_or_init(|| Schema {
        tables,
        columns,
        indexes,
        view,
    }))
}

fn apply_canonical(conn: &Connection, schema: &Schema) -> Result<()> {
    let drop_view = format!("DROP VIEW IF EXISTS {VIEW}");
    let statements = std::iter::once(META_TABLE)
        .chain(schema.tables.iter().rev().map(String::as_str))
        .chain(schema.indexes.iter().map(String::as_str))
        .chain([drop_view.as_str(), schema.view.as_str()]);
    for statement in statements {
        conn.execute_batch(statement)
            .context(|| "init mirror.db schema".to_string())?;
    }
    Ok(())
}

enum Failure {
    /// The file does not have this build's schema, so it is built again.
    Mismatch(Error),
    Other(Error),
}

impl From<Error> for Failure {
    fn from(err: Error) -> Failure {
        Failure::Other(err)
    }
}

const MISMATCH: &str = "mirror.db schema mismatch";

fn mismatch(why: impl std::fmt::Display) -> Failure {
    Failure::Mismatch(Error::new(format!("{MISMATCH}: {why}")))
}

fn verify(conn: &Connection, schema: &Schema) -> std::result::Result<(), Failure> {
    let column = |name: &str, kind: &str, not_null, default: Option<&str>, primary_key| Column {
        name: name.to_string(),
        kind: kind.to_string(),
        not_null,
        default: default.map(scan::Text::from),
        primary_key,
    };
    let meta = [
        column("singleton", "INTEGER", 0, None, 1),
        column("home_id", "TEXT", 1, Some("''"), 0),
    ];
    if columns_of(conn, "mirror_meta").context(|| "inspect mirror_meta columns".to_string())?
        != meta
    {
        return Err(mismatch("table mirror_meta differs from canonical schema"));
    }
    for (spec, expected) in TABLES.iter().zip(&schema.columns) {
        let found = columns_of(conn, spec.name)
            .context(|| format!("inspect mirror.db {} columns", spec.name))?;
        if found != *expected {
            return Err(mismatch(format_args!(
                "table {} differs from canonical home schema",
                spec.name
            )));
        }
    }
    if indexes_of(conn).context(|| "inspect mirror.db indexes".to_string())? != schema.indexes {
        return Err(mismatch("indexes differ from canonical home schema"));
    }
    let view = sql_of(conn, "view", VIEW)
        .map_err(|err| mismatch(format_args!("missing view {VIEW}: {err}")))?;
    if view.trim() != schema.view.trim() {
        return Err(mismatch(format_args!(
            "view {VIEW} differs from canonical home schema"
        )));
    }
    Ok(())
}

/// The body of mirror.db's migration, which runs after `canonical` has read the schema.
fn create(conn: &Connection) -> Result<()> {
    let schema = SCHEMA
        .get()
        .ok_or_else(|| Error::new("the canonical mirror schema was not read"))?;
    apply_canonical(conn, schema)
}

const MIGRATIONS: &[AuxMigration] = &[AuxMigration {
    version: 1,
    desc: "initial mirror schema",
    body: Body::Code(create),
}];

fn migrate(
    fs: &Fs,
    conn: &Connection,
    path: &Path,
    log: Log<'_>,
) -> std::result::Result<(), Failure> {
    let inspect = || "inspect mirror.db schema".to_string();
    if !sqlite::table_exists(conn, "schema_migrations").context(inspect)? {
        let objects: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%'",
                [],
                |row| row.get(0),
            )
            .context(|| "inspect mirror.db objects".to_string())?;
        if objects > 0 {
            return Err(mismatch(format_args!(
                "mirror.db at {} has unversioned schema",
                path.display()
            )));
        }
    }
    let schema = canonical(fs, log)?;
    run_migrations(conn, path, FILE_NAME, MIGRATIONS, log).map_err(mismatch)?;
    verify(conn, schema)
}

/// Go's openMirrorDB: a mirror.db of another schema is rebuilt, with what of its rows fits.
pub fn open(fs: &Fs, path: &Path, log: Log<'_>) -> Result<Connection> {
    let conn = connect_aux(fs, path).context(|| "inspect mirror.db schema".to_string())?;
    let mismatched = match migrate(fs, &conn, path, log) {
        Ok(()) => return Ok(conn),
        Err(Failure::Mismatch(err)) if !in_memory(path) => err,
        Err(Failure::Mismatch(err) | Failure::Other(err)) => return Err(err),
    };
    log(format!(
        "[store] rebuilding mirror.db at {} with this build's schema: {mismatched}",
        path.display()
    ));
    rebuild(fs, conn, path, log).context(|| format!("rebuild mirror.db at {}", path.display()))?;
    let conn = connect_aux(fs, path)?;
    match migrate(fs, &conn, path, log) {
        Ok(()) => Ok(conn),
        Err(Failure::Mismatch(err) | Failure::Other(err)) => Err(err),
    }
}

fn rebuild(fs: &Fs, previous: Connection, path: &Path, log: Log<'_>) -> Result<()> {
    let staging = storage_split::suffixed(path, ".migrating");
    storage_split::remove_database(fs, &staging);
    let done = build_and_move(fs, previous, path, &staging, log);
    storage_split::remove_database(fs, &staging);
    done
}

fn build_and_move(
    fs: &Fs,
    previous: Connection,
    path: &Path,
    staging: &Path,
    log: Log<'_>,
) -> Result<()> {
    let rebuilt = connect_aux(fs, staging)?;
    let migrated = match migrate(fs, &rebuilt, staging, log) {
        Ok(()) => {
            if let Err(err) = carry_rows(&previous, &rebuilt) {
                log(format!(
                    "[store] the rebuilt mirror.db at {} starts empty: {err}",
                    path.display()
                ));
            }
            Ok(())
        }
        Err(Failure::Mismatch(err) | Failure::Other(err)) => Err(err),
    };
    let closed = sqlite::close(fs, rebuilt, staging);
    let closed_previous = sqlite::close(fs, previous, path);
    migrated.and(closed).and(closed_previous)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let _ = fs.remove_file(storage_split::suffixed(path, suffix));
    }
    fs.rename(staging, path)
        .map_err(|err| rename_error(staging, path, &err))
}

fn carry_rows(previous: &Connection, rebuilt: &Connection) -> Result<()> {
    let had_standing_verdict =
        sqlite::column_exists(previous, "session_runtime", "standing_verdict")?;
    let tx = begin(rebuilt)?;
    copy_table_rows(previous, &tx, "mirror_meta", "mirror_meta", "")
        .context(|| "carry mirror_meta".to_string())?;
    for spec in TABLES.iter().rev() {
        copy_table_rows(previous, &tx, spec.name, spec.name, "")
            .context(|| format!("carry {}", spec.name))?;
    }
    if !had_standing_verdict {
        backfill_standing_verdicts(&tx)
            .context(|| "backfill mirror standing_verdict".to_string())?;
    }
    Ok(tx.commit()?)
}

/// Go's hasLegacyMirrorRows.
pub(crate) fn has_legacy_rows(home: &Connection) -> Result<bool> {
    if !sqlite::column_exists(home, "sessions", "copied_from")? {
        return Ok(false);
    }
    for query in [
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE copied_from != '')",
        "SELECT EXISTS(SELECT 1 FROM settings WHERE copied_from != '')",
        "SELECT EXISTS(SELECT 1 FROM approval_rules WHERE copied_from != '')",
        "SELECT EXISTS(SELECT 1 FROM session_runtime WHERE home_id != '')",
    ] {
        if home.query_row(query, [], |row| row.get::<_, i64>(0))? != 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Go's exportMirrorDataFromLegacy.
pub(crate) fn export_from_legacy(home: &Connection, mirror: &Connection) -> Result<()> {
    let mut home_id = scan::Text::default();
    for query in [
        "SELECT copied_from FROM sessions WHERE copied_from != '' LIMIT 1",
        "SELECT copied_from FROM settings WHERE copied_from != '' LIMIT 1",
        "SELECT copied_from FROM approval_rules WHERE copied_from != '' LIMIT 1",
        "SELECT home_id FROM session_runtime WHERE home_id != '' LIMIT 1",
    ] {
        let mut statement = home.prepare(query)?;
        let mut rows = statement.query([])?;
        if let Some(row) = rows.next()? {
            home_id = scan::text(row, 0)?;
            if !home_id.is_empty() {
                break;
            }
        }
    }
    let tx = begin(mirror)?;
    if !home_id.is_empty() {
        tx.execute(
            "INSERT OR REPLACE INTO mirror_meta (singleton, home_id) VALUES (1, ?)",
            [&home_id],
        )
        .context(|| "export mirror meta".to_string())?;
    }
    let had_standing_verdict = sqlite::column_exists(home, "session_runtime", "standing_verdict")?;
    for spec in TABLES.iter().rev() {
        copy_table_rows(home, &tx, spec.name, spec.name, spec.legacy_filter)
            .context(|| format!("export mirror {}", spec.name))?;
    }
    if !had_standing_verdict {
        backfill_standing_verdicts(&tx)
            .context(|| "backfill exported mirror standing_verdict".to_string())?;
    }
    Ok(tx.commit()?)
}
