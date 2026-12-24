//! Go's internal/store/migration_1796690550440126_file_activity_profile_id.go.

use std::collections::{BTreeMap, btree_map::Entry};

use attn_foundation::config;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::to_lower;
use rusqlite::{Connection, params};

use crate::error::Result;
use crate::scan::{self, Text};

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let columns = scan::all_rows(tx, r#"PRAGMA table_info("file_activity")"#, [], |row| {
        scan::text(row, 1)
    })?;
    tx.execute_batch(
        r#"
		CREATE TABLE file_activity_new (
			path TEXT NOT NULL,
			source TEXT NOT NULL,
			session_id TEXT,
			last_at TEXT NOT NULL,
			count INTEGER NOT NULL DEFAULT 1,
			host TEXT NOT NULL DEFAULT '',
			use_score REAL NOT NULL DEFAULT 0,
			profile_id TEXT NOT NULL DEFAULT '',
			PRIMARY KEY (profile_id, host, path, source)
		)
	"#,
    )?;
    let quoted = columns
        .iter()
        .map(|column| format!("\"{}\"", column.lossy().replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(", ");
    tx.execute_batch(&format!(
        "INSERT INTO file_activity_new ({quoted}) SELECT {quoted} FROM file_activity"
    ))?;
    tx.execute_batch(r#"DROP TABLE file_activity"#)?;
    tx.execute_batch(r#"ALTER TABLE file_activity_new RENAME TO file_activity"#)?;
    tx.execute_batch(r#"CREATE INDEX idx_file_activity_last_at ON file_activity(last_at DESC)"#)?;
    tx.execute_batch(
        r#"CREATE TRIGGER machine_required_file_activity_insert BEFORE INSERT ON file_activity WHEN NEW.host = '' BEGIN SELECT RAISE(ABORT, 'file_activity.host must name a machine'); END"#,
    )?;
    tx.execute_batch(
        r#"CREATE TRIGGER machine_required_file_activity_update BEFORE UPDATE ON file_activity WHEN NEW.host = '' BEGIN SELECT RAISE(ABORT, 'file_activity.host must name a machine'); END"#,
    )?;
    tx.execute_batch(
        r#"
		UPDATE file_activity
		SET profile_id = (
			SELECT s.profile_id FROM sessions s
			WHERE s.id = file_activity.session_id AND s.profile_id != ''
		)
		WHERE profile_id = ''
		  AND session_id IS NOT NULL
		  AND EXISTS (
			SELECT 1 FROM sessions s
			WHERE s.id = file_activity.session_id AND s.profile_id != ''
		  )
	"#,
    )?;
    #[allow(clippy::disallowed_methods)]
    attn_rt::files::here(|fs| backfill_by_notebook_root(tx, fs))?;
    tx.execute_batch(
        r#"
		UPDATE file_activity
		SET profile_id = (SELECT id FROM profiles LIMIT 1)
		WHERE profile_id = ''
		  AND (SELECT COUNT(*) FROM profiles) = 1
	"#,
    )?;
    Ok(())
}

fn default_notebook_root(fs: &Fs) -> String {
    let root = config::harness_notebook_root();
    if !root.is_empty() {
        return root;
    }
    if config::data_dir_is_foreign(fs).unwrap_or(false) {
        return filepath::join(&[&config::data_dir(), "notebook"]);
    }
    config::user_home_dir()
        .map(|home| default_root(&home, &config::instance()))
        .unwrap_or_default()
}

fn default_root(home: &str, instance: &str) -> String {
    let base = filepath::join(&[home, "attn-notebook"]);
    match to_lower(instance.trim()).as_str() {
        "" | "default" => base,
        instance => format!("{base}-{instance}"),
    }
}

fn canonical_path(fs: &Fs, raw: &str) -> String {
    let clean = filepath::clean(raw);
    if let Ok(resolved) = filepath::eval_symlinks(fs, &clean) {
        return filepath::clean(&resolved);
    }
    let mut current = clean.clone();
    let mut tail = Vec::new();
    loop {
        let parent = filepath::dir(&current);
        if parent == current {
            return clean;
        }
        tail.push(filepath::base(&current).to_string());
        current = parent;
        if let Ok(resolved) = filepath::eval_symlinks(fs, &current) {
            let mut parts = vec![resolved.as_str()];
            parts.extend(tail.iter().rev().map(String::as_str));
            return filepath::clean(&filepath::join(&parts));
        }
    }
}

fn backfill_by_notebook_root(tx: &Connection, fs: &Fs) -> Result<()> {
    let own = scan::first_row(
        tx,
        r#"SELECT id FROM machines WHERE transport = 'self' LIMIT 1"#,
        [],
        |row| scan::text(row, 0),
    );
    let Some(own) = own.ok().flatten().filter(|own| !own.is_empty()) else {
        return Ok(());
    };
    let profiles = scan::all_rows(
        tx,
        r#"
		SELECT p.id, COALESCE(ps.value, '')
		FROM profiles p
		LEFT JOIN profile_settings ps
		  ON ps.profile_id = p.id AND ps.key = 'notebook.root'
	"#,
        [],
        |row| Ok((scan::text(row, 0)?, scan::text(row, 1)?)),
    )?;
    let home = config::user_home_dir().unwrap_or_default();
    let default_root = default_notebook_root(fs);
    let mut owners: BTreeMap<String, Text> = BTreeMap::new();
    for (profile, raw_root) in profiles {
        let raw_root = raw_root.lossy();
        let mut root = raw_root.trim().to_string();
        if root.is_empty() {
            root.clone_from(&default_root);
        } else if !home.is_empty() {
            if root == "~" {
                root.clone_from(&home);
            } else if let Some(below) = root.strip_prefix("~/") {
                root = filepath::join(&[&home, below]);
            }
        }
        if root.is_empty() {
            continue;
        }
        match owners.entry(canonical_path(fs, &root)) {
            Entry::Vacant(free) => {
                free.insert(profile);
            }
            Entry::Occupied(mut taken) => {
                if *taken.get() != profile {
                    taken.insert(Text::default());
                }
            }
        }
    }
    if owners.is_empty() {
        return Ok(());
    }
    let unowned = scan::all_rows(
        tx,
        r#"SELECT path, source FROM file_activity WHERE profile_id = '' AND host = ?"#,
        params![own],
        |row| Ok((scan::text(row, 0)?, scan::text(row, 1)?)),
    )?;
    for (path, source) in unowned {
        let canonical = canonical_path(fs, &path.lossy());
        let mut best: Option<(&str, &Text)> = None;
        for (root, owner) in &owners {
            let within = filepath::rel(root, &canonical)
                .is_ok_and(|way| way != ".." && !way.starts_with("../"));
            if within && best.is_none_or(|(held, _)| root.len() > held.len()) {
                best = Some((root, owner));
            }
        }
        let Some((_, owner)) = best.filter(|(_, owner)| !owner.is_empty()) else {
            continue;
        };
        tx.execute(
            r#"UPDATE file_activity SET profile_id = ? WHERE profile_id = '' AND host = ? AND path = ? AND source = ?"#,
            params![owner, own, path, source],
        )?;
    }
    Ok(())
}
