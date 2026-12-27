use std::collections::BTreeSet;

use rusqlite::{Connection, TransactionBehavior};

use crate::Error;

macro_rules! migrations {
    ($($version:literal $name:literal,)*) => {
        &[$((
            $version,
            include_str!(concat!(
                "../../../../internal/chatlog/migrations/",
                $version, "_", $name, ".sql"
            )),
        ),)*]
    };
}

/// Go's own files, by version.
const MIGRATIONS: &[(i64, &str)] = migrations![
    1796692742131123 "chat_log",
    1796703550315000 "input_stored",
    1796706115372777 "agent_config",
    1796708207103881 "input_ring",
    1797222951983375 "harness_session",
    1797642540893446 "journal_state",
    1797788108105209 "held_calls",
    1797792542632590 "held_rule",
    1797806262057933 "compaction",
    1797813071098878 "input_compact",
    1797816645670838 "cache_expires_at",
    1797817781580891 "desired_applied_config",
    1797822763716940 "durable_chat_core",
    1797891943221287 "permission_mode",
    1797898401896949 "input_pictures",
    1797901630259717 "chat_background",
    1797918457035873 "input_from",
    1797932300087000 "input_ask",
    1797990013981093 "input_shown",
    1797991695810989 "instructions_loaded",
    1797992178697212 "input_bot_instructions",
    1798069613930587 "input_bot_routines",
    1798300854931243 "go_back",
    1798411668213407 "end_failure",
];

/// The versions of the log's schema that this build knows, oldest first.
pub fn migrations() -> impl Iterator<Item = i64> {
    MIGRATIONS.iter().map(|(version, _)| *version)
}

pub(super) fn migrate(db: &mut Connection, file: &str) -> Result<(), Error> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY)")?;
    let applied: BTreeSet<i64> = db
        .prepare("SELECT version FROM schema_migrations")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let unknown = |version: &&i64| MIGRATIONS.iter().all(|(known, _)| known != *version);
    if let Some(version) = applied.iter().find(unknown) {
        return Err(format!("the chat log at {file} contains migration {version}, which this attn build does not support; install an attn build that supports it").into());
    }
    for (version, sql) in MIGRATIONS {
        if applied.contains(version) {
            continue;
        }
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(sql)
            .map_err(|err| format!("chat log migration {version}: {err}"))?;
        tx.execute(
            "INSERT INTO schema_migrations (version) VALUES (?)",
            [version],
        )?;
        tx.commit()?;
    }
    Ok(())
}
