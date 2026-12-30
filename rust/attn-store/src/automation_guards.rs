use std::time::SystemTime;

use attn_rt::bus::Event;
use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, params};

use crate::automations::parse_time;
use crate::error::Result;
use crate::sql::Sql;
use crate::store::Store;

#[derive(Debug, Clone, PartialEq)]
pub struct AutomationGuardCheck {
    pub guard: String,
    pub checked_at: SystemTime,
    pub outcome: String,
    pub detail: String,
    pub checks_since_run: i64,
    pub handled_output: String,
    pub handled_run_id: String,
    pub handled_run_state: String,
}

/// A claim that a guard let through records what the guard printed with the run it started.
pub(crate) fn record_automation_guard_launch(
    tx: &Connection,
    definition_id: i64,
    check: Option<&AutomationGuardCheck>,
    run_id: &str,
    at: SystemTime,
) -> Result<()> {
    let Some(check) = check else {
        return Ok(());
    };
    tx.exec(
        "INSERT INTO automation_guard_checks(definition_id,guard,checked_at,outcome,handled_output,handled_run_id) VALUES(?,?,?,'launched',?,?)
 ON CONFLICT(definition_id) DO UPDATE SET guard=excluded.guard,checked_at=excluded.checked_at,outcome=excluded.outcome,detail='',checks_since_run=0,handled_output=excluded.handled_output,handled_run_id=excluded.handled_run_id",
        params![definition_id, check.guard, golang::rfc3339(at), check.handled_output, run_id],
    )?;
    Ok(())
}

impl Store {
    pub(crate) async fn automation_guard_check(
        &self,
        definition_id: i64,
    ) -> Result<Option<AutomationGuardCheck>> {
        self.0
            .read(move |files| {
                let found: Option<(AutomationGuardCheck, String)> = files
                    .home()
                    .one(
                        "SELECT c.guard,c.checked_at,c.outcome,c.detail,c.checks_since_run,c.handled_output,c.handled_run_id,COALESCE(r.state,'') FROM automation_guard_checks c LEFT JOIN automation_runs r ON r.id=c.handled_run_id WHERE c.definition_id=?",
                        [definition_id],
                        |row| {
                            let check = AutomationGuardCheck {
                                guard: row.get(0)?,
                                checked_at: golang::zero_time(),
                                outcome: row.get(2)?,
                                detail: row.get(3)?,
                                checks_since_run: row.get(4)?,
                                handled_output: row.get(5)?,
                                handled_run_id: row.get(6)?,
                                handled_run_state: row.get(7)?,
                            };
                            Ok((check, row.get(1)?))
                        },
                    )
                    .optional()?;
                let Some((mut check, checked_at)) = found else {
                    return Ok(None);
                };
                check.checked_at = parse_time(&checked_at)?;
                Ok(Some(check))
            })
            .await
    }

    pub async fn record_automation_guard_skip(
        &self,
        definition_id: i64,
        guard: &str,
        outcome: &str,
        detail: &str,
        at: SystemTime,
        facts: Vec<Event>,
    ) -> Result<()> {
        let [guard, outcome, detail] = [guard, outcome, detail].map(str::to_string);
        self.0
            .locked(move |files| {
                files.exec_with_facts(
                    "INSERT INTO automation_guard_checks(definition_id,guard,checked_at,outcome,detail,checks_since_run) VALUES(?,?,?,?,?,1)
 ON CONFLICT(definition_id) DO UPDATE SET
 handled_output=CASE WHEN excluded.outcome='empty' OR guard!=excluded.guard THEN '' ELSE handled_output END,
 handled_run_id=CASE WHEN excluded.outcome='empty' OR guard!=excluded.guard THEN '' ELSE handled_run_id END,
 guard=excluded.guard,checked_at=excluded.checked_at,outcome=excluded.outcome,detail=excluded.detail,checks_since_run=checks_since_run+1",
                    params![definition_id, guard, golang::rfc3339(at), outcome, detail],
                    &facts,
                )?;
                Ok(())
            })
            .await
    }
}
