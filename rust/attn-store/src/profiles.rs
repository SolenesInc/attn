use attn_garden::profiles::{Code, Error, Profile};
use attn_rt::golang::quote;
use rusqlite::{Connection, OptionalExtension, Row};

use crate::error::Result;
use crate::sql::Sql;

const PROFILE_COLUMNS: &str =
    "id, name, current_desktop_id, last_used_at, revision, deleted_at, chief_session_id";

fn profile(row: &Row) -> rusqlite::Result<Profile> {
    Ok(Profile {
        id: row.get(0)?,
        name: row.get(1)?,
        current_desktop_id: row.get(2)?,
        last_used_at: row.get(3)?,
        revision: row.get(4)?,
        deleted_at: row.get(5)?,
        chief_session_id: row.get(6)?,
    })
}

pub(crate) fn load_profile(conn: &Connection, id: &str) -> Result<Profile> {
    let query = format!("SELECT {PROFILE_COLUMNS} FROM profiles WHERE id = ?");
    let found = conn.one(&query, [id], profile).optional()?;
    Ok(found.ok_or_else(|| {
        Error::new(
            Code::NotFound,
            format!("profile {} does not exist", quote(id)),
        )
    })?)
}

pub(crate) fn load_live_profile(conn: &Connection, id: &str) -> Result<Profile> {
    let profile = load_profile(conn, id)?;
    if profile.deleted() {
        let (name, id, at) = (quote(&profile.name), &profile.id, &profile.deleted_at);
        let refusal = format!("profile {name} ({id}) was deleted at {at}");
        return Err(Error::new(Code::ProfileDeleted, refusal).into());
    }
    Ok(profile)
}
