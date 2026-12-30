#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use attn_rt::files::here;
use attn_schema::migrations::{check_schema, open_db_at_schema_version};
use attn_schema::open_upgraded_store;

const BEFORE_SESSION_LINKS: i64 = 1798589956855368;

#[test]
fn upgrade_creates_session_links_and_drivers_with_triggers_and_unique_constraints() {
    let dir = tempfile::tempdir().unwrap();
    here(|fs| {
        let path = dir.path().join("home.db");
        let home = open_db_at_schema_version(fs, &path, BEFORE_SESSION_LINKS, &|_| ()).unwrap();
        home.execute_batch(
            "INSERT INTO profiles (id, name, created_at) VALUES ('p1', 'Work', '2026-01-01T00:00:00Z');
             INSERT INTO sessions (id, user_label, directory, agent, kind, profile_id, created_at, host)
             VALUES ('main-1', 'Main', '/tmp/work', 'attnx', 'chat', 'p1', '2026-01-01T00:00:00Z', 'self'),
                    ('sub-1', 'Sub', '/tmp/work', 'attnx', 'chat', 'p1', '2026-01-01T00:00:00Z', 'self');",
        )
        .unwrap();
        drop(home);

        let home = open_upgraded_store(fs, &path, &|_| ()).unwrap().home;
        home.execute_batch(
            "INSERT INTO session_drivers (main_session_id, profile_id, driver_file, root_conversation, updated_at)
             VALUES ('main-1', 'p1', 'drv-1', 1, '2026-01-01T00:00:00Z');
             INSERT INTO session_links (session_id, profile_id, main_session_id, driver_file, root_conversation, agent_conversation, parent_session_id, origin_program, separate, archived, created_at)
             VALUES ('sub-1', 'p1', 'main-1', 'drv-1', 1, 2, 'main-1', 15, 0, 0, '2026-01-01T00:00:00Z');",
        )
        .unwrap();

        let dup = home.execute(
            "INSERT INTO session_links (session_id, profile_id, main_session_id, driver_file, root_conversation, agent_conversation, parent_session_id, origin_program, separate, archived, created_at)
             VALUES ('sub-2', 'p1', 'main-1', 'drv-1', 1, 2, 'main-1', 15, 0, 0, '2026-01-01T00:00:00Z')",
            [],
        );
        assert!(
            dup.is_err(),
            "duplicate agent_conversation link must fail UNIQUE constraint"
        );

        home.execute_batch("DELETE FROM sessions WHERE id IN ('sub-1', 'main-1');")
            .unwrap();
        let links: i64 = home
            .query_row("SELECT COUNT(*) FROM session_links", [], |r| r.get(0))
            .unwrap();
        let drivers: i64 = home
            .query_row("SELECT COUNT(*) FROM session_drivers", [], |r| r.get(0))
            .unwrap();
        assert_eq!(links, 0);
        assert_eq!(drivers, 0);

        drop(home);
        check_schema(fs, &path).unwrap();
    });
}
