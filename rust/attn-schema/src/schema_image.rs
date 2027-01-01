//! Go's internal/store/schema_image.go. A new database is a copy of internal/store/schema.sqlite.gz, which
//! `scripts/generate-schema` writes, so it needs no migration run.

use std::collections::BTreeSet;
use std::io::Read;
use std::sync::OnceLock;

use attn_garden::layouttree::encode_layout;
use attn_garden::profiles::home_tree;
use attn_rt::files::Fs;
use attn_rt::{clock, golang};
use rusqlite::types::ToSql;
use rusqlite::{Connection, MAIN_DB};

use crate::error::{Context, Error, Result};
use crate::migrations::{self, all_migrations, apply_pending, new_profile_entity_id, read_history};
use crate::sqlite::{self, MEMORY, begin};
use crate::{Log, backup, scan};

const COMMITTED: &[u8] = include_bytes!("../../../internal/store/schema.sqlite.gz");

struct Image {
    bytes: Vec<u8>,
    versions: BTreeSet<i64>,
}

fn committed(fs: &Fs) -> Result<&'static Image> {
    static IMAGE: OnceLock<Image> = OnceLock::new();
    if let Some(image) = IMAGE.get() {
        return Ok(image);
    }
    let read = || {
        let mut bytes = Vec::new();
        flate2::read::GzDecoder::new(COMMITTED)
            .read_to_end(&mut bytes)
            .map_err(|err| Error::new(err.to_string()))?;
        let versions = read_history(&open_image(fs, &bytes)?)?.applied;
        Ok::<_, Error>(Image { bytes, versions })
    };
    let image = read().context(|| "reading the committed schema image".to_string())?;
    Ok(IMAGE.get_or_init(|| image))
}

fn versions() -> impl Iterator<Item = i64> {
    all_migrations().iter().map(|migration| migration.version)
}

fn committed_is_prefix(image: &Image) -> bool {
    image
        .versions
        .iter()
        .copied()
        .eq(versions().take(image.versions.len()))
}

/// A database in memory that holds `image`.
/// A connection of its own over the image of a database.
pub fn open_image(fs: &Fs, image: &[u8]) -> Result<Connection> {
    let mut conn = sqlite::connect(fs, MEMORY.as_ref())?;
    conn.deserialize_read_exact(MAIN_DB, image, image.len(), false)?;
    Ok(conn)
}

fn built_through(fs: &Fs, version: i64, log: Log<'_>) -> Result<Vec<u8>> {
    let mut conn = sqlite::connect(fs, MEMORY.as_ref())?;
    let history = read_history(&conn)?;
    apply_pending(&conn, &history, version, log)?;
    let image = conn.serialize(MAIN_DB)?.to_vec();
    Ok(image)
}

/// The schema as this build's migrations leave it.
/// A database that has this build's schema and no rows of its own.
pub fn migrated_image(fs: &Fs, log: Log<'_>) -> Result<Vec<u8>> {
    let image = committed(fs)?;
    if image.versions.iter().copied().eq(versions()) {
        return Ok(image.bytes.clone());
    }
    built_through(fs, migrations::latest_schema_version(), log)
}

/// Go's schemaImageAt: none where the image cannot stand for the migrations through `version`.
pub(crate) fn image_at(fs: &Fs, version: i64, log: Log<'_>) -> Result<Option<Vec<u8>>> {
    let image = committed(fs)?;
    let Some(effective) = versions().take_while(|&v| v <= version).last() else {
        return Ok(None);
    };
    if !committed_is_prefix(image) {
        return Ok(None);
    }
    if image.versions.last() == Some(&effective) {
        return Ok(Some(image.bytes.clone()));
    }
    built_through(fs, effective, log).map(Some)
}

/// Go's copyMigratedSchema.
pub(crate) fn copy_migrated_schema(
    fs: &Fs,
    destination: &mut Connection,
    log: Log<'_>,
) -> Result<()> {
    copy_migrated_schema_with_identity(fs, destination, "", "", log)
}

pub(crate) fn copy_migrated_schema_with_identity(
    fs: &Fs,
    destination: &mut Connection,
    machine_id: &str,
    machine_name: &str,
    log: Log<'_>,
) -> Result<()> {
    let image = migrated_image(fs, log).context(|| "building migrated schema".to_string())?;
    copy_with_identity(fs, destination, &image, machine_id, machine_name)
}

pub(crate) fn copy_schema_image(fs: &Fs, destination: &mut Connection, image: &[u8]) -> Result<()> {
    copy_with_identity(fs, destination, image, "", "")
}

fn copy_with_identity(
    fs: &Fs,
    destination: &mut Connection,
    image: &[u8],
    machine_id: &str,
    machine_name: &str,
) -> Result<()> {
    let home_tree = encode_layout(&home_tree()).map_err(Error::new)?;
    let machine_id = match machine_id {
        "" => uuid::Uuid::new_v4().to_string(),
        given => given.to_string(),
    };
    let machine_name = match machine_name {
        "" => sqlite::short_hostname(),
        given => given.to_string(),
    };
    let source = open_image(fs, image)?;
    stamp_identity(
        &source,
        &Identity {
            profile_id: new_profile_entity_id("profile"),
            machine_id,
            machine_name,
            home_tree,
        },
    )?;
    backup::copy_database(&source, destination)
}

struct Identity {
    profile_id: String,
    machine_id: String,
    machine_name: String,
    home_tree: String,
}

/// Go's stampIdentity: gives a copy of the image its own ids and times.
fn stamp_identity(conn: &Connection, identity: &Identity) -> Result<()> {
    let tx = begin(conn)?;
    let has_table = |name: &str| sqlite::table_exists(&tx, name);
    let mut seeded = None;
    if has_table("profiles").context(|| "checking profiles table".to_string())? {
        let mut statement = tx.prepare("SELECT id FROM profiles")?;
        let mut rows = statement.query([])?;
        if let Some(row) = rows
            .next()
            .context(|| "finding the seeded Default profile".to_string())?
        {
            seeded = Some(scan::text(row, 0)?.into_string());
        }
    }
    let now = clock::process().wall();
    let stamp = golang::sortable(now);
    let mut statements = Vec::new();
    if seeded.is_some() {
        statements.extend([
            "UPDATE profiles SET id = :new, current_desktop_id = replace(current_desktop_id, :old, :new), created_at = :stamp",
            "UPDATE desktops SET id = replace(id, :old, :new), profile_id = :new, created_at = :stamp, updated_at = :stamp",
            "UPDATE profile_migration SET imported_groups = replace(imported_groups, :old, :new)",
        ]);
    }
    statements.push("UPDATE schema_migrations SET applied_at = :applied");
    if seeded.is_some() && sqlite::column_exists(&tx, "desktops", "kind")? {
        statements.push("UPDATE desktops SET tree_json = :home WHERE kind = 'home'");
        statements.push("UPDATE profiles SET current_desktop_id = :new || '/home'");
    }
    if has_table("machines")? {
        statements.push("UPDATE machines SET id = :machine, name = :name, added_at = :stamp WHERE transport = 'self'");
    }
    let seeded = seeded.unwrap_or_default();
    let applied = golang::date_time(now);
    let values: [(&str, &dyn ToSql); 7] = [
        (":old", &seeded),
        (":new", &identity.profile_id),
        (":stamp", &stamp),
        (":applied", &applied),
        (":machine", &identity.machine_id),
        (":name", &identity.machine_name),
        (":home", &identity.home_tree),
    ];
    for statement in statements {
        let failed = || "giving the new database its own identity".to_string();
        let mut prepared = tx.prepare(statement).context(failed)?;
        for (name, value) in values {
            if let Some(at) = prepared.parameter_index(name)? {
                prepared.raw_bind_parameter(at, value).context(failed)?;
            }
        }
        prepared.raw_execute().context(failed)?;
    }
    Ok(tx.commit()?)
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_methods,
        reason = "test code exercises runtime and filesystem primitives directly"
    )]

    use super::*;

    #[test]
    fn the_schema_image_holds_the_migrations_of_this_build() {
        let image = attn_rt::files::here(|fs| committed(fs)).expect("the committed image");
        let build: BTreeSet<i64> = versions().collect();
        let differ: Vec<_> = image.versions.symmetric_difference(&build).collect();
        assert!(
            differ.is_empty(),
            "{differ:?}: a migration needs its line in this crate and in the image, see docs/internal/db-migrations.md"
        );
    }
}
