#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use attn_rt::files::here;
use attn_schema::migrations::open_db_at_schema_version;
use attn_schema::open_upgraded_store;
use rusqlite::Connection;

const BEFORE_ROUTING_WAS_ALWAYS_ON: i64 = 1798474154474243;

fn routings(home: &Connection) -> Vec<(String, String)> {
    let query = "SELECT session_id, routing FROM session_routings UNION ALL SELECT key, value FROM settings WHERE key LIKE 'delegation%' ORDER BY 1";
    let mut query = home.prepare(query).unwrap();
    let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
    rows.unwrap().map(Result::unwrap).collect()
}

#[test]
fn an_upgrade_keeps_the_routings_that_name_something_and_forgets_the_others() {
    for (home_wide, kept) in [("GPU", true), ("box-id", true), ("old-box", false)] {
        let dir = tempfile::tempdir().unwrap();
        here(|fs| {
            let path = dir.path().join("home.db");
            let home = open_db_at_schema_version(fs, &path, BEFORE_ROUTING_WAS_ALWAYS_ON, &|_| ())
                .unwrap();
            home.execute_batch(&format!(
                "INSERT INTO machines (id, name, transport, added_at, groups) VALUES ('box-id', 'box', 'ssh', '', '[\"gpu\"]');
                INSERT INTO settings (key, value) VALUES ('delegation_routing_enabled', 'false'), ('delegation.routing', '{home_wide}');
                INSERT INTO session_routings (session_id, routing) VALUES ('a', 'box'), ('b', 'old-box'), ('c', 'auto'), ('d', 'gpu'), ('e', 'fast'), ('f', 'home');"
            ))
            .unwrap();
            drop(home);

            let home = open_upgraded_store(fs, &path, &|_| ()).unwrap().home;
            let mut want = vec![("a", "box"), ("c", "auto"), ("d", "gpu")];
            want.extend(kept.then_some(("delegation.routing", home_wide)));
            want.push(("f", "home"));
            let want = want.into_iter().map(|(of, to)| (of.into(), to.into()));
            assert_eq!(routings(&home), want.collect::<Vec<_>>(), "{home_wide}");
        });
    }
}
