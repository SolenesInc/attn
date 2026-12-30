#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod play;

use std::path::Path;
use std::time::{Duration, SystemTime};

use attn_asks::automation::{DefinitionSpec, effective};
use attn_rt::{files, golang};
use attn_schema::migrations::{latest_schema_version, open_db_at_schema_version};
use attn_store::AutomationRunReservation;
use play::{World, new_folder};
use rusqlite::{Connection, params};

const BEFORE_THE_RENAMES: i64 = 1798473130733771 - 1;

const AT: &str = "2026-12-09T09:00:00Z";

fn home_at(path: &Path, version: i64) -> Connection {
    files::here(|fs| open_db_at_schema_version(fs, path, version, &|_| {})).unwrap()
}

fn snapshot(spec: &str, revision: i64) -> String {
    let spec: DefinitionSpec = serde_json::from_str(spec).unwrap();
    golang::json(&effective(&spec, revision).unwrap()).unwrap()
}

fn begin_a_thread(home: &Connection, id: i64, model: &str, advisor: &str) {
    let spec = format!(
        r#"{{"id":{id},"name":"Sync","trigger":{{"type":"scheduled","schedule":{{"cron":"0 9 * * 1","time_zone":"UTC"}},"continuity":"singleton"}},"prompt":"Say \"model\":\"opus\".","launch":{{"driver":"claude","model":"{model}","advisor":"{advisor}"}},"location":{{"type":"directory","path":"/work"}}}}"#
    );
    home.execute(
        "INSERT INTO automation_definitions(id,name,enabled,revision,spec_json,created_at,updated_at) VALUES(?1,'Sync',1,1,?2,?3,?3)",
        params![id, spec, AT],
    )
    .unwrap();
    home.execute(
        "INSERT INTO automation_occurrences(id,definition_id,provider,occurrence_key,observed_at,payload_json,created_at) VALUES('occurrence-'||?1,?1,'schedule','first',?2,'{}',?2)",
        params![id, AT],
    )
    .unwrap();
    home.execute(
        "INSERT INTO automation_runs(id,definition_id,occurrence_id,definition_revision,snapshot_json,state,ticket_id,seed_id,session_id,created_at,updated_at) VALUES('run-'||?1,?1,'occurrence-'||?1,1,?2,'delivered','','seed-'||?1,'session-'||?1,?3,?3)",
        params![id, snapshot(&spec, 1), AT],
    )
    .unwrap();
    home.execute(
        "INSERT INTO automation_continuity_bindings(id,definition_id,continuity_key,seed_id,origin_run_id,ticket_id,session_id,created_at,updated_at) VALUES('binding-'||?1,?1,'singleton','seed-'||?1,'run-'||?1,'','session-'||?1,?2,?2)",
        params![id, AT],
    )
    .unwrap();
}

#[tokio::test]
async fn a_thread_begun_under_a_short_model_name_goes_on_after_the_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let mirror = new_folder(dir.path(), &[]);
    let path = dir.path().join("home.db");
    std::fs::remove_file(&path).unwrap();
    let old = home_at(&path, BEFORE_THE_RENAMES);
    let threads = [
        ("opus", ""),
        ("sonnet", "opus"),
        ("fable[1m]", "haiku"),
        ("default", ""),
    ];
    for (id, (model, advisor)) in (1..).zip(threads) {
        begin_a_thread(&old, id, model, advisor);
    }
    drop(old);
    drop(home_at(&path, latest_schema_version()));

    let world = World::open(dir.path(), &mirror);
    for (id, thread) in (1..).zip(threads) {
        let definition = world
            .store
            .across_profiles("test reads migrated automation definition")
            .automation_definition(id)
            .await
            .unwrap()
            .unwrap();
        let next = AutomationRunReservation {
            run_id: format!("next-{id}"),
            occurrence_id: format!("next-occurrence-{id}"),
            seed_id: "another seed".into(),
            session_id: attn_protocol::SessionID::new("another session"),
        };
        let snapshot = snapshot(&definition.spec_json, definition.revision);
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let claimed = world.store.claim_scheduled_automation_run(
            id,
            "next",
            "singleton",
            definition.revision,
            "{}",
            &snapshot,
            now,
            next,
            None,
            Vec::new(),
        );
        let run = claimed.await.unwrap().0.unwrap();
        assert_eq!(
            (run.seed_id, run.session_id.into_inner()),
            (format!("seed-{id}"), format!("session-{id}")),
            "{thread:?}"
        );
    }
}
