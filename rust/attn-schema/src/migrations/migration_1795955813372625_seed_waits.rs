//! Go's internal/store/migration_1795955813372625_seed_waits.go.

use std::time::SystemTime;

use attn_rt::golang::{rfc3339_nano, zero_time};
use rusqlite::{Connection, params};

use crate::documents::table_name;
use crate::error::{Error, Result};
use crate::go_json::{self, Value};
use crate::go_time;
use crate::scan::{self, Text};

const NO_DEADLINE: &str = "\n\nattn turned this standby into a wait when it replaced standby. The standby had no time, and every wait now has a deadline, so this wait's deadline was the upgrade. When you wait again, give it a deadline: attn seed wait <seed> -m \"…\" --in <duration>.";

pub(super) fn apply(tx: &Connection) -> Result<()> {
    tx.execute_batch(
        r#"CREATE TABLE seed_waits (
		seed_id TEXT PRIMARY KEY,
		profile_id TEXT NOT NULL,
		tender TEXT NOT NULL,
		note TEXT NOT NULL,
		deadline INTEGER NOT NULL,
		conditions TEXT NOT NULL DEFAULT '[]',
		set_at TEXT NOT NULL,
		set_by TEXT NOT NULL,
		ended TEXT NOT NULL DEFAULT ''
	)"#,
    )?;
    tx.execute_batch(
        r#"INSERT INTO seed_waits (seed_id, profile_id, tender, note, deadline, set_at, set_by)
		SELECT s.seed_id, s.profile_id, s.tender, s.note, r.remind_at, s.set_at, s.set_by
		FROM seed_standby s JOIN seed_reminders r ON r.seed_id = s.seed_id"#,
    )?;
    let now = attn_rt::clock::process().wall();
    tx.execute(
        r#"INSERT INTO seed_waits (seed_id, profile_id, tender, note, deadline, set_at, set_by)
		SELECT s.seed_id, s.profile_id, s.tender, s.note || ?, ?, s.set_at, s.set_by
		FROM seed_standby s WHERE s.seed_id NOT IN (SELECT seed_id FROM seed_reminders)"#,
        params![NO_DEADLINE, unix_seconds(now)],
    )?;
    move_reminders_alone_to_waits(tx)?;
    tx.execute_batch(
        r#"DROP TABLE seed_standby; DROP TABLE seed_reminders;
		UPDATE profile_settings SET value = 'on' WHERE key = 'garden.tender_resume' AND lower(trim(value)) IN ('any', 'watches')"#,
    )?;
    Ok(())
}

fn unix_seconds(at: SystemTime) -> i64 {
    let since = at.duration_since(SystemTime::UNIX_EPOCH);
    since.unwrap_or_default().as_secs() as i64
}

struct ReminderAlone {
    seed_id: Text,
    at: i64,
    profile_id: Text,
    tender: Text,
    reminder: Reminder,
}

struct Reminder {
    message: String,
    set_at: SystemTime,
    set_by: String,
}

fn move_reminders_alone_to_waits(tx: &Connection) -> Result<()> {
    let collection = scan::first_row(
        tx,
        r#"SELECT id FROM document_collections WHERE namespace = 'core/garden' AND collection = 'seeds'"#,
        [],
        |row| scan::int64(row, 0),
    )?;
    let Some(collection) = collection else {
        return Ok(());
    };
    let moved = scan::rows_before_an_error(
        tx,
        &[
            r#"SELECT r.seed_id, r.remind_at, r.reminder,
			COALESCE(json_extract(d.body, '$.profile_id'), ''), COALESCE(json_extract(d.body, '$.tender'), '')
		FROM seed_reminders r JOIN "#,
            &table_name(collection),
            r#" d ON d.id = r.seed_id
		WHERE r.seed_id NOT IN (SELECT seed_id FROM seed_standby)"#,
        ]
        .concat(),
        |row| {
            let seed_id = scan::text(row, 0)?;
            let at = scan::int64(row, 1)?;
            let stored = scan::text(row, 2)?;
            let profile_id = scan::text(row, 3)?;
            let tender = scan::text(row, 4)?;
            let reminder = read_reminder(&stored.0).map_err(|err| {
                Error::new(format!("the reminder of {seed_id} is not readable: {err}"))
            })?;
            Ok(ReminderAlone {
                seed_id,
                at,
                profile_id,
                tender,
                reminder,
            })
        },
    )?;
    for moved in moved.into_iter().filter(|moved| !moved.tender.is_empty()) {
        tx.execute(
            r#"INSERT INTO seed_waits (seed_id, profile_id, tender, note, deadline, set_at, set_by) VALUES (?, ?, ?, ?, ?, ?, ?)"#,
            params![
                moved.seed_id,
                moved.profile_id,
                moved.tender,
                moved.reminder.message,
                moved.at,
                go_time::four_digit_year(rfc3339_nano(moved.reminder.set_at)),
                moved.reminder.set_by
            ],
        )?;
    }
    Ok(())
}

fn read_reminder(stored: &[u8]) -> Result<Reminder> {
    const GO_TYPE: &str = r#"struct { Message string "json:\"message\""; SetAt time.Time "json:\"set_at\""; SetBy string "json:\"set_by\"" }"#;
    let json = go_json::unmarshal(stored)?;
    let mut reminder = Reminder {
        message: String::new(),
        set_at: zero_time(),
        set_by: String::new(),
    };
    let root = json.root();
    match json.value(root) {
        Value::Null | Value::Object(_) => {}
        _ => return Err(go_json::type_error(json.kind(root), "", &[], GO_TYPE)),
    }
    let mut mismatch = None;
    for (name, member) in json.members(root) {
        let (field, value) = (
            go_json::field(name, &["message", "set_at", "set_by"]),
            *member,
        );
        let refused = |go_type| {
            let path = std::slice::from_ref(name);
            go_json::type_error(json.kind(value), "", path, go_type)
        };
        match (field, json.value(value)) {
            (None, _) | (_, Value::Null) => {}
            (Some("set_at"), Value::String(text)) => {
                match go_time::parse_rfc3339(text.as_bytes()) {
                    Ok(at) => reminder.set_at = at,
                    Err(why) => return Err(mismatch.unwrap_or_else(|| Error::new(why))),
                }
            }
            (Some("set_at"), _) => {
                mismatch.get_or_insert_with(|| refused("time.Time"));
            }
            (Some("message"), Value::String(text)) => reminder.message.clone_from(text),
            (Some(_), Value::String(text)) => reminder.set_by.clone_from(text),
            (Some(_), _) => {
                mismatch.get_or_insert_with(|| refused("string"));
            }
        }
    }
    mismatch.map_or(Ok(reminder), Err)
}
