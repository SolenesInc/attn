//! Go's internal/store/migration_1798473130733771_exact_model_names.go.

use rusqlite::Connection;

use crate::documents::read_collection;
use crate::error::Result;

const NAMES: [(&str, &str); 9] = [
    ("opus", "claude-opus-5-6"),
    ("opus[1m]", "claude-opus-5-6[1m]"),
    ("fable", "claude-fable-5-2"),
    ("fable[1m]", "claude-fable-5-2[1m]"),
    ("sonnet", "claude-sonnet-5-6"),
    ("sonnet[1m]", "claude-sonnet-5-6[1m]"),
    ("haiku", "claude-haiku-5-5"),
    ("haiku[1m]", "claude-haiku-5-5[1m]"),
    ("default", ""),
];

const CLAUDE_SELECTIONS: [&str; 4] = [
    r#""harness":"claude","#,
    r#""harness":"claude","kind":"chat","#,
    r#""harness":"claude","kind":"terminal","#,
    r#""agent":"claude","#,
];

const MODEL_SETTINGS: &str = "(key IN ('model_calls.model', 'reviewer_model')
    OR (key = 'default_terminal_model_claude' AND value <> 'default')
    OR (key = 'new_chat_model' AND NOT EXISTS (
        SELECT 1 FROM settings WHERE key = 'new_chat_harness' AND value NOT IN ('', 'claude'))))";

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let members = read_collection(tx, "core/crew", "members")?.map(|members| members.table);
    for (name, exact) in NAMES {
        for (table, column) in [
            ("delegation_preference_revisions", "config"),
            ("settings", "value"),
            ("profile_settings", "value"),
        ] {
            for selection in CLAUDE_SELECTIONS {
                let old = format!(r#"{selection}"model":"{name}""#);
                let now = format!(r#"{selection}"model":"{exact}""#);
                tx.execute(
                    &format!("UPDATE {table} SET {column} = replace({column}, ?1, ?2) WHERE instr({column}, ?1)"),
                    [&old, &now],
                )?;
            }
        }
        for field in ["model", "advisor"] {
            let old = format!(r#""{field}":"{name}""#);
            let now = format!(r#""{field}":"{exact}""#);
            tx.execute(
                "UPDATE sessions SET launch_intent = replace(launch_intent, ?1, ?2) WHERE agent = 'claude' AND instr(launch_intent, ?1)",
                [&old, &now],
            )?;
            for table in ["automation_definitions", "automation_definition_versions"] {
                tx.execute(
                    &format!(r#"UPDATE {table} SET spec_json = replace(spec_json, ?1, ?2) WHERE instr(spec_json, '"driver":"claude"') AND instr(spec_json, ?1)"#),
                    [&old, &now],
                )?;
            }
            if let Some(members) = members.as_ref().filter(|_| !exact.is_empty()) {
                tx.execute(
                    &format!(r#"UPDATE {members} SET body = replace(body, ?1, ?2), rev = rev + 1 WHERE instr(body, '"agent":"claude"') AND instr(body, ?1)"#),
                    [&old, &now],
                )?;
            }
        }
        for table in ["settings", "profile_settings"] {
            tx.execute(
                &format!("UPDATE {table} SET value = ?1 WHERE value = ?2 AND {MODEL_SETTINGS}"),
                [exact, name],
            )?;
        }
    }
    Ok(())
}
