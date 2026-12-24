//! What a legacy migration needs of Go's internal/store/profile_migration.go.

use attn_garden::profilemigration::{self, Manifest};
use attn_rt::golang;
use rusqlite::Connection;

use super::profiles::list_desktops;
use super::{int64, query_row};
use crate::error::{Error, Result};
use crate::go_json;
use crate::scan;

fn decode_manifest(raw: &[u8]) -> Result<Manifest> {
    let text = golang::tolerant_text(raw);
    if !text.trim().is_empty() {
        go_json::valid(raw).map_err(|err| {
            Error::new(format!(
                "the stored migration manifest does not decode: {err}"
            ))
        })?;
    }
    profilemigration::decode_manifest(&text).map_err(Error::new)
}

fn check_plan(raw: &[u8]) -> Result<()> {
    go_json::valid(raw)
        .map_err(|err| Error::new(format!("the stored migration draft does not decode: {err}")))?;
    profilemigration::decode_plan(&golang::tolerant_text(raw)).map_err(Error::new)?;
    Ok(())
}

/// The manifest of the conversion. What Go then works out from the plan and the desktops has no lasting effect here, so
/// only what can fail is kept.
pub fn load_profile_migration(conn: &Connection) -> Result<Manifest> {
    let found = query_row(
        conn,
        "SELECT schema_version, phase, revision, imported_groups, draft FROM profile_migration WHERE id = 1",
        [],
        |row| {
            scan::int(row, 0)?;
            let phase = scan::text(row, 1)?;
            int64(row, 2)?;
            Ok((phase, scan::text(row, 3)?, scan::text(row, 4)?))
        },
    )?;
    let Some((phase, imported_groups, draft)) = found else {
        return Err(Error::new(
            "no workspace conversion is recorded in this database",
        ));
    };
    let manifest = decode_manifest(&imported_groups.0)?;
    if phase != profilemigration::PHASE_PLACEMENT_REQUIRED {
        return Ok(manifest);
    }
    check_plan(&draft.0)?;
    list_desktops(conn, &manifest.profile_id)?;
    Ok(manifest)
}
