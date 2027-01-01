#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use attn_rt::files::here;
use attn_schema::migrations::{check_schema, open_db_at_schema_version};
use attn_schema::open_upgraded_store;

const BEFORE_RETIRE_MODULES_ENABLED: i64 = 1798680000262946;

#[test]
fn upgrade_deletes_stored_modules_enabled_and_puts_hidden_home_first() {
    let dir = tempfile::tempdir().unwrap();
    here(|fs| {
        let path = dir.path().join("home.db");
        let home =
            open_db_at_schema_version(fs, &path, BEFORE_RETIRE_MODULES_ENABLED, &|_| ()).unwrap();
        let profile_id: String = home
            .query_row("SELECT id FROM profiles LIMIT 1", [], |r| r.get(0))
            .unwrap();
        home.execute_batch(&format!(
            "INSERT INTO settings (key, value) VALUES ('modules_enabled', 'false'), ('theme', 'dark');
             UPDATE desktops SET order_key = '9' WHERE id = '{profile_id}/desktop_1';
             INSERT INTO desktops (id, profile_id, name, kind, order_key, tree_json, active_pane_id, revision, created_at, updated_at)
             VALUES ('{profile_id}/desktop_2', '{profile_id}', '', 'desktop', 'i', '', '', 1, '', '');"
        ))
        .unwrap();
        drop(home);

        let home = open_upgraded_store(fs, &path, &|_| ()).unwrap().home;
        check_schema(fs, &path).unwrap();

        let modules_rows: i64 = home
            .query_row(
                "SELECT COUNT(*) FROM settings WHERE key = 'modules_enabled'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(modules_rows, 0);

        let theme: String = home
            .query_row("SELECT value FROM settings WHERE key = 'theme'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(theme, "dark");

        let mut stmt = home
            .prepare(
                "SELECT kind, order_key FROM desktops WHERE profile_id = ? ORDER BY order_key, id",
            )
            .unwrap();
        let rows: Vec<(String, String)> = stmt
            .query_map([&profile_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(rows[0].0, "home", "Home must sort first: {rows:?}");
        assert!(
            rows[0].1 < rows[1].1,
            "Home order_key must be strictly less than first ordinary desktop: {rows:?}"
        );
    });
}

#[test]
fn upgrade_preserves_custom_home_position_and_active_desktop_when_modules_was_on() {
    let dir = tempfile::tempdir().unwrap();
    here(|fs| {
        let path = dir.path().join("home.db");
        let home =
            open_db_at_schema_version(fs, &path, BEFORE_RETIRE_MODULES_ENABLED, &|_| ()).unwrap();
        let profile_id: String = home
            .query_row("SELECT id FROM profiles LIMIT 1", [], |r| r.get(0))
            .unwrap();
        home.execute_batch(&format!(
            "INSERT INTO settings (key, value) VALUES ('modules_enabled', 'true');
             UPDATE desktops SET order_key = '9' WHERE id = '{profile_id}/desktop_1';
             UPDATE desktops SET order_key = 'i' WHERE id = '{profile_id}/home';
             UPDATE profiles SET current_desktop_id = '{profile_id}/desktop_1', last_used_at = '2026-12-30T20:00:00Z' WHERE id = '{profile_id}';"
        ))
        .unwrap();
        drop(home);

        let home = open_upgraded_store(fs, &path, &|_| ()).unwrap().home;
        check_schema(fs, &path).unwrap();

        let current: String = home
            .query_row(
                "SELECT current_desktop_id FROM profiles WHERE id = ?",
                [&profile_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(current, format!("{profile_id}/desktop_1"));

        let mut stmt = home
            .prepare(
                "SELECT kind, order_key FROM desktops WHERE profile_id = ? ORDER BY order_key, id",
            )
            .unwrap();
        let rows: Vec<(String, String)> = stmt
            .query_map([&profile_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(rows[0].0, "desktop", "custom order preserved: {rows:?}");
        assert_eq!(rows[1].0, "home", "custom order preserved: {rows:?}");
    });
}

#[test]
fn fresh_database_starts_on_home_desktop() {
    let dir = tempfile::tempdir().unwrap();
    here(|fs| {
        let path = dir.path().join("home.db");
        let home = open_upgraded_store(fs, &path, &|_| ()).unwrap().home;
        let (profile_id, current): (String, String) = home
            .query_row(
                "SELECT id, current_desktop_id FROM profiles WHERE deleted_at = '' LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(current, format!("{profile_id}/home"));
    });
}
