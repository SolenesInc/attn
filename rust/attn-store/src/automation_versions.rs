use std::time::SystemTime;

use attn_rt::golang;
use rusqlite::{Connection, params};

use crate::automations::{AutomationDefinition, definitions_where, stored_time};
use crate::error::{Kind, Result, StoreError};
use crate::sql::Sql;
use crate::store::Store;

/// Where an automation's own rows are, each by `definition_id`.
pub(crate) const AUTOMATION_DEFINITION_TABLES: [&str; 6] = [
    "automation_continuity_bindings",
    "automation_definition_versions",
    "automation_guard_checks",
    "automation_occurrences",
    "automation_provider_cursors",
    "automation_review_request_edges",
];

/// Go's number, unmeasured there too.
const AUTOMATION_VERSIONS_KEPT: i64 = 10;

#[derive(Debug, Clone, PartialEq)]
pub struct AutomationVersion {
    pub revision: i64,
    pub spec_json: String,
    pub removed: bool,
    pub saved_at: SystemTime,
}

pub(crate) fn keep_unversioned_automation_spec(tx: &Connection, definition_id: i64) -> Result<()> {
    tx.exec(
        "INSERT INTO automation_definition_versions(definition_id,revision,spec_json,removed,saved_at)
		SELECT id,revision,spec_json,deleted_at<>'',updated_at FROM automation_definitions
		WHERE id=? AND NOT EXISTS (SELECT 1 FROM automation_definition_versions WHERE definition_id=?)",
        [definition_id, definition_id],
    )?;
    Ok(())
}

pub(crate) fn record_automation_version(
    tx: &Connection,
    definition_id: i64,
    now: SystemTime,
) -> Result<()> {
    tx.exec(
        "INSERT INTO automation_definition_versions(definition_id,revision,spec_json,removed,saved_at)
		SELECT id,revision,spec_json,deleted_at<>'',? FROM automation_definitions WHERE id=?",
        params![golang::rfc3339(now), definition_id],
    )?;
    tx.exec(
        "DELETE FROM automation_definition_versions WHERE definition_id=? AND revision NOT IN (
		SELECT revision FROM automation_definition_versions WHERE definition_id=? ORDER BY revision DESC LIMIT ?)",
        [definition_id, definition_id, AUTOMATION_VERSIONS_KEPT],
    )?;
    Ok(())
}

impl Store {
    pub async fn automation_versions(&self, definition_id: i64) -> Result<Vec<AutomationVersion>> {
        self.0
            .read(move |files| {
                Ok(files.home().all(
                    "SELECT revision,spec_json,removed,saved_at FROM automation_definition_versions WHERE definition_id=? ORDER BY revision DESC",
                    [definition_id],
                    |row| {
                        Ok(AutomationVersion {
                            revision: row.get(0)?,
                            spec_json: row.get(1)?,
                            removed: row.get(2)?,
                            saved_at: stored_time(row, 3)?,
                        })
                    },
                )?)
            })
            .await
    }

    /// Go's ProfileStore.ListAutomationDefinitionsIncludingDeleted.
    pub async fn profile_automation_definitions_including_deleted(
        &self,
        profile_id: &str,
    ) -> Result<Vec<AutomationDefinition>> {
        let profile_id = profile_id.trim().to_string();
        if profile_id.is_empty() {
            return Err(StoreError::of(
                Kind::ProfileRequired,
                "profile_id is required",
            ));
        }
        self.0
            .read(move |files| {
                let filter = "profile_id=? ORDER BY id";
                Ok(definitions_where(files.home(), filter, [profile_id])?)
            })
            .await
    }

    /// Deleted definitions of every profile that have been so since `cutoff`, with no run after it.
    pub async fn expired_automation_definition_ids(&self, cutoff: SystemTime) -> Result<Vec<i64>> {
        self.0
            .read(move |files| {
                let before = golang::rfc3339(cutoff);
                Ok(files.home().column(
                    "SELECT id FROM automation_definitions d
		WHERE d.deleted_at<>'' AND d.deleted_at<=?
		  AND NOT EXISTS (SELECT 1 FROM automation_runs r WHERE r.definition_id=d.id AND r.created_at>?)
		ORDER BY d.id",
                    [&before, &before],
                )?)
            })
            .await
    }

    /// Leaves a definition that is live, was deleted after `cutoff` or still has a run.
    pub async fn delete_expired_automation_definition(
        &self,
        definition_id: i64,
        cutoff: SystemTime,
    ) -> Result<()> {
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let deleted = tx.exec(
                    "DELETE FROM automation_definitions
		WHERE id=? AND deleted_at<>'' AND deleted_at<=? AND NOT EXISTS (SELECT 1 FROM automation_runs WHERE definition_id=?)",
                    params![definition_id, golang::rfc3339(cutoff), definition_id],
                )?;
                if deleted == 0 {
                    return Ok(());
                }
                for table in AUTOMATION_DEFINITION_TABLES {
                    let query = format!("DELETE FROM {table} WHERE definition_id=?");
                    tx.exec(&query, [definition_id])?;
                }
                tx.commit()?;
                Ok(())
            })
            .await
    }
}
