#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use attn_rt::files::here;
use attn_schema::migrations::{check_schema, open_db_at_schema_version};
use attn_schema::open_upgraded_store;

const BEFORE_DROP_SESSION_LINKS: i64 = 1798640831730517;

#[test]
fn upgrade_drops_session_links_and_drivers_and_adds_started_by() {
    let dir = tempfile::tempdir().unwrap();
    here(|fs| {
        let path = dir.path().join("home.db");
        let home =
            open_db_at_schema_version(fs, &path, BEFORE_DROP_SESSION_LINKS, &|_| ()).unwrap();
        home.execute_batch(
            "INSERT INTO profiles (id, name, created_at) VALUES ('p1', 'Work', '2026-01-01T00:00:00Z');
             INSERT INTO sessions (id, user_label, directory, agent, kind, profile_id, created_at, host)
             VALUES ('main-1', 'Main', '/tmp/shop', 'attnx', 'chat', 'p1', '2026-01-01T00:00:00Z', 'self');
             INSERT INTO session_drivers (main_session_id, profile_id, driver_file, root_conversation, updated_at)
             VALUES ('main-1', 'p1', 'drv.db', 1, '2026-12-30T14:00:00Z');",
        )
        .unwrap();
        drop(home);

        let home = open_upgraded_store(fs, &path, &|_| ()).unwrap().home;
        check_schema(fs, &path).unwrap();

        let tables: i64 = home
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('session_links', 'session_drivers')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 0);

        let triggers: i64 = home
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND name IN ('session_links_follow_session', 'session_drivers_follow_session')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(triggers, 0);

        let indexes: i64 = home
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name IN ('idx_session_links_main', 'idx_session_links_profile_main')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(indexes, 0);

        let started_by: String = home
            .query_row(
                "SELECT started_by FROM sessions WHERE id = 'main-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(started_by, "");
    });
}
