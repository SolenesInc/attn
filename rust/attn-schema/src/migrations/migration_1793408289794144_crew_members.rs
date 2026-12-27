//! Go's internal/store/migration_1793408289794144_crew_members.go.

use std::collections::{BTreeMap, HashMap, HashSet};

use attn_rt::golang::{self, text::to_lower};
use regex::Regex;
use rusqlite::{Connection, params};

use crate::Log;
use crate::documents::{collection_id, table_name};
use crate::error::{Error, Result};
use crate::scan::{self, Text};

pub(super) fn apply(tx: &Connection, log: Log<'_>) -> Result<()> {
    tx.execute_batch(
        r"ALTER TABLE crew_profiles RENAME TO crew_members;
 ALTER TABLE crew_members RENAME COLUMN member_id TO member_key;
 ALTER TABLE crew_members ADD COLUMN name TEXT NOT NULL DEFAULT '';
 ALTER TABLE crew_members ADD COLUMN latest_session TEXT NOT NULL DEFAULT '';
 ALTER TABLE sessions ADD COLUMN member_key TEXT NOT NULL DEFAULT '';
 DROP INDEX idx_crew_profiles_profile;
 DROP TRIGGER launch_review_crew_insert;
 DROP TRIGGER launch_review_crew_profile;",
    )?;
    name_members(tx, log)?;
    tx.execute_batch(
        r"CREATE INDEX idx_crew_members_profile ON crew_members(profile_id);
 CREATE UNIQUE INDEX idx_crew_members_name ON crew_members(profile_id, name COLLATE NOCASE);
 CREATE INDEX idx_sessions_member_key ON sessions(member_key) WHERE member_key != '';
 CREATE TRIGGER launch_review_crew_insert AFTER INSERT ON crew_members
 BEGIN UPDATE profile_migration SET revision = revision + 1 WHERE phase = 'launch_required'; END;
 CREATE TRIGGER launch_review_crew_update AFTER UPDATE ON crew_members WHEN OLD.profile_id != NEW.profile_id OR OLD.name != NEW.name
 BEGIN UPDATE profile_migration SET revision = revision + 1 WHERE phase = 'launch_required'; END;",
    )?;
    record_member_sessions(tx)
}

struct Member {
    key: Text,
    profile: Text,
    name: Vec<u8>,
}

fn lower(name: &[u8]) -> String {
    to_lower(&golang::tolerant_text(name))
}

fn name_members(tx: &Connection, log: Log<'_>) -> Result<()> {
    let mut members = Vec::new();
    {
        let mut statement = tx.prepare(
            r"SELECT member_key, profile_id FROM crew_members ORDER BY profile_id, member_key",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            members.push(Member {
                key: scan::text(row, 0)?,
                profile: scan::text(row, 1)?,
                name: Vec::new(),
            });
        }
    }
    let name_pattern = Regex::new(r"^[A-Za-z][A-Za-z0-9-]{0,39}$").expect("the pattern compiles");
    let id_pattern = Regex::new(r"^[A-Za-z]-[A-Za-z0-9]{6}$").expect("the pattern compiles");
    let mut preferred: HashMap<Text, HashSet<String>> = HashMap::new();
    for member in &mut members {
        let Some((&first, rest)) = member.key.0.split_first() else {
            return Err(Error::new(
                "runtime error: slice bounds out of range [:1] with length 0",
            ));
        };
        let mut name = match first.is_ascii() {
            true => vec![first.to_ascii_uppercase()],
            false => char::REPLACEMENT_CHARACTER.to_string().into_bytes(),
        };
        name.extend_from_slice(rest);
        let reserved = matches!(lower(&name).as_str(), "chief" | "attn" | "user" | "you");
        let shaped = std::str::from_utf8(&name)
            .is_ok_and(|name| name_pattern.is_match(name) && !id_pattern.is_match(name));
        if reserved || !shaped {
            name = [&member.key.0, &b"-crew"[..]].concat();
            log(format!(
                "crew migration: member {} is named {}",
                member.key,
                String::from_utf8_lossy(&name)
            ));
        }
        let names = preferred.entry(member.profile.clone()).or_default();
        names.insert(lower(&name));
        member.name = name;
    }
    let mut assigned: HashMap<Text, HashSet<String>> = HashMap::new();
    for member in &members {
        let taken = assigned.entry(member.profile.clone()).or_default();
        let mut name = member.name.clone();
        if taken.contains(&lower(&name)) {
            for number in 2.. {
                let suffix = format!("-{number}");
                let kept = member.name.len().min(40 - suffix.len());
                name = [&member.name[..kept], suffix.as_bytes()].concat();
                let wanted = lower(&name);
                let preferred = preferred.get(&member.profile);
                if !preferred.is_some_and(|names| names.contains(&wanted))
                    && !taken.contains(&wanted)
                {
                    break;
                }
            }
            log(format!(
                "crew migration: member {} is named {}; {} was taken in its profile",
                member.key,
                String::from_utf8_lossy(&name),
                String::from_utf8_lossy(&member.name)
            ));
        }
        taken.insert(lower(&name));
        tx.execute(
            r"UPDATE crew_members SET name = ? WHERE member_key = ?",
            params![Text(name), member.key],
        )?;
    }
    Ok(())
}

fn record_member_sessions(tx: &Connection) -> Result<()> {
    let Some(collection) = collection_id(tx, "core/crew", "members")? else {
        return Ok(());
    };
    let mut bindings = BTreeMap::new();
    {
        let mut statement = tx.prepare(&format!(
            "SELECT id, coalesce(json_extract(body, '$.binding_session'), '') FROM {}",
            table_name(collection)
        ))?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let (key, session) = (scan::text(row, 0)?, scan::text(row, 1)?);
            if !session.is_empty() {
                bindings.insert(key, session);
            }
        }
    }
    for (key, session) in bindings {
        let updated = tx.execute(
            r"UPDATE sessions SET member_key = ? WHERE id = ? AND closed_at = '' AND member_key = ''",
            params![key, session],
        )?;
        if updated == 0 {
            continue;
        }
        tx.execute(
            r"UPDATE crew_members SET latest_session = ? WHERE member_key = ?",
            params![session, key],
        )?;
    }
    Ok(())
}
