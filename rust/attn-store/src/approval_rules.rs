use std::collections::HashSet;
use std::time::SystemTime;

use attn_foundation::{protocol, shortid};
use attn_protocol::{ApprovalRule, ApprovalRuleScope, SessionID};
use rusqlite::{Connection, OptionalExtension, ToSql, params};

use crate::error::{Kind, Result, StoreError};
use crate::sql::{Row, Sql};
use crate::store::Store;

const APPROVAL_RULE_COLUMNS: &str = "id, tool, pattern, scope, made_in, made_at";

fn rule(row: &Row) -> rusqlite::Result<ApprovalRule> {
    Ok(ApprovalRule {
        id: row.get(0)?,
        tool: row.get(1)?,
        pattern: row.get(2)?,
        scope: ApprovalRuleScope::from_wire(row.get::<String>(3)?),
        made_in: row.scalar(4)?,
        made_at: row.get(5)?,
    })
}

fn rules_of(
    conn: &Connection,
    filter: &str,
    args: &[&dyn ToSql],
) -> rusqlite::Result<Vec<ApprovalRule>> {
    let query =
        format!("SELECT {APPROVAL_RULE_COLUMNS} FROM approval_rules {filter} ORDER BY rowid");
    conn.all(&query, args, rule)
}

impl Store {
    pub(crate) async fn approval_rules(&self, profile: &str) -> Result<Vec<ApprovalRule>> {
        let profile = profile.to_string();
        self.rules_where("WHERE profile_id = ?", vec![profile])
            .await
    }

    pub async fn approval_rules_in_scope(
        &self,
        profile: &str,
        session: &SessionID,
    ) -> Result<Vec<ApprovalRule>> {
        let args = vec![profile.to_string(), session.to_string()];
        let filter = "WHERE profile_id = ? AND (scope = 'always' OR made_in = ?)";
        self.rules_where(filter, args).await
    }

    async fn rules_where(
        &self,
        filter: &'static str,
        args: Vec<String>,
    ) -> Result<Vec<ApprovalRule>> {
        self.0
            .read(move |files| {
                let args: Vec<&dyn ToSql> = args.iter().map(|arg| arg as &dyn ToSql).collect();
                let mut rules = Vec::new();
                let mut seen = HashSet::new();
                for conn in files.all() {
                    for rule in rules_of(conn, filter, &args)? {
                        if seen.insert(rule.id.clone()) {
                            rules.push(rule);
                        }
                    }
                }
                Ok(rules)
            })
            .await
    }

    pub async fn keep_approval_rules(
        &self,
        profile: &str,
        made_in: &SessionID,
        scope: &str,
        tool: &str,
        patterns: Vec<String>,
        now: SystemTime,
    ) -> Result<Vec<ApprovalRule>> {
        let (profile, made_in) = (profile.to_string(), made_in.to_string());
        let (scope, tool) = (scope.to_string(), tool.to_string());
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let mut kept = Vec::with_capacity(patterns.len());
                for pattern in patterns {
                    let id = shortid::new("rule-");
                    tx.exec(
                        "INSERT INTO approval_rules (id, profile_id, tool, pattern, scope, made_in, made_at) VALUES (?, ?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING",
                        params![id, profile, tool, pattern, scope, made_in, protocol::timestamp(now)],
                    )?;
                    let query = format!(
                        "SELECT {APPROVAL_RULE_COLUMNS} FROM approval_rules
			WHERE profile_id = ? AND scope = ? AND (scope = 'always' OR made_in = ?) AND tool = ? AND pattern = ?"
                    );
                    let args = params![profile, scope, made_in, tool, pattern];
                    kept.push(tx.one(&query, args, rule)?);
                }
                tx.commit()?;
                Ok(kept)
            })
            .await
    }

    /// None when no rule has that id.
    pub async fn approval_rule_profile(&self, id: &str) -> Result<Option<String>> {
        let id = id.to_string();
        self.0
            .read(move |files| {
                let query = "SELECT profile_id FROM approval_rules WHERE id = ?";
                Ok(files.home().value(query, [id]).optional()?)
            })
            .await
    }

    pub(crate) async fn revoke_approval_rule(&self, profile: &str, id: &str) -> Result<()> {
        let (profile, id) = (profile.to_string(), id.to_string());
        self.0
            .locked(move |files| {
                let query = "DELETE FROM approval_rules WHERE profile_id = ? AND id = ?";
                match files.home().exec(query, [profile, id])? {
                    0 => Err(StoreError::of(
                        Kind::NoApprovalRule,
                        "no approval rule has that id in this profile",
                    )),
                    _ => Ok(()),
                }
            })
            .await
    }
}
