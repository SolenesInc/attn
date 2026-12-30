use std::collections::BTreeMap;
use std::time::SystemTime;

use attn_foundation::protocol;
use attn_protocol::SessionID;
use attn_rt::bus::Event;
use attn_rt::golang::{self, quote};
use rusqlite::{params, params_from_iter};

use crate::error::{Result, StoreError};
use crate::files::Files;
use crate::sql::{Row, Sql};
use crate::store::Store;

pub const PHONE_PUSH_LEVEL_ALL: &str = "all";
pub const PHONE_PUSH_LEVEL_ATTENTION: &str = "attention";
pub const PHONE_PUSH_LEVEL_NONE: &str = "none";

pub fn valid_phone_push_level(level: &str) -> bool {
    matches!(
        level,
        PHONE_PUSH_LEVEL_ALL | PHONE_PUSH_LEVEL_ATTENTION | PHONE_PUSH_LEVEL_NONE
    )
}

pub(crate) fn invalid_push_level(level: &str) -> StoreError {
    StoreError::new(format!("invalid push level {}", quote(level)))
}

/// How loud one session is on one phone, or on every phone when `device_id` is empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhonePushBell {
    pub profile_id: String,
    pub device_id: String,
    pub session_id: String,
    pub level: String,
    /// None for a bell that stays until it is cleared.
    pub until: Option<SystemTime>,
}

struct ExpiredBell {
    profile_id: String,
    device_id: String,
    session_id: String,
    raw_until: String,
}

pub(crate) fn format_optional_time(at: Option<SystemTime>) -> String {
    at.map(protocol::timestamp).unwrap_or_default()
}

fn stored_bell(row: &Row) -> rusqlite::Result<(PhonePushBell, String)> {
    let bell = PhonePushBell {
        profile_id: row.get(0)?,
        device_id: row.get(1)?,
        session_id: row.get(2)?,
        level: row.get(3)?,
        until: None,
    };
    Ok((bell, row.get(4)?))
}

/// The bell of the phone, or the one for every phone.
pub fn effective_phone_push_bell(
    bells: &[PhonePushBell],
    device_id: &str,
) -> Option<PhonePushBell> {
    let mut session_bell = None;
    for bell in bells {
        if !device_id.is_empty() && bell.device_id == device_id {
            return Some(bell.clone());
        }
        if bell.device_id.is_empty() {
            session_bell = Some(bell);
        }
    }
    session_bell.cloned()
}

impl Store {
    pub(crate) async fn set_phone_push_bell(
        &self,
        bell: PhonePushBell,
        facts: Vec<Event>,
    ) -> Result<()> {
        if !valid_phone_push_level(&bell.level) {
            return Err(invalid_push_level(&bell.level));
        }
        if bell.profile_id.is_empty() || bell.session_id.is_empty() {
            return Err(StoreError::new("profile_id and session_id are required"));
        }
        let set = move |files: &mut Files| {
            files.exec_with_facts(
                "INSERT INTO phone_push_bells (profile_id, device_id, session_id, level, until)
		VALUES (?, ?, ?, ?, ?)
		ON CONFLICT (profile_id, device_id, session_id) DO UPDATE SET level = excluded.level, until = excluded.until",
                params![
                    bell.profile_id,
                    bell.device_id,
                    bell.session_id,
                    bell.level,
                    format_optional_time(bell.until)
                ],
                &facts,
            )?;
            Ok(())
        };
        self.0.locked(set).await
    }

    /// Whether there was such a bell.
    pub(crate) async fn clear_phone_push_bell(
        &self,
        profile_id: &str,
        device_id: &str,
        session_id: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let args = [profile_id, device_id, session_id].map(str::to_string);
        let clear = move |files: &mut Files| {
            let cleared = files.exec_with_facts_if_changed(
                "DELETE FROM phone_push_bells WHERE profile_id = ? AND device_id = ? AND session_id = ?",
                args,
                &facts,
            )?;
            Ok(cleared > 0)
        };
        self.0.locked(clear).await
    }

    pub(crate) async fn live_phone_push_bells(
        &self,
        profile_id: &str,
        now: SystemTime,
    ) -> Result<Vec<PhonePushBell>> {
        let query = "SELECT profile_id, device_id, session_id, level, until
		FROM phone_push_bells WHERE profile_id = ? ORDER BY session_id, device_id";
        self.query_live_phone_push_bells(now, query, vec![profile_id.into()])
            .await
    }

    pub(crate) async fn live_session_phone_push_bells(
        &self,
        profile_id: &str,
        session_id: &str,
        now: SystemTime,
    ) -> Result<Vec<PhonePushBell>> {
        let query = "SELECT profile_id, device_id, session_id, level, until
		FROM phone_push_bells WHERE profile_id = ? AND session_id = ? ORDER BY device_id";
        let args = vec![profile_id.into(), session_id.into()];
        self.query_live_phone_push_bells(now, query, args).await
    }

    /// The bells for every phone, of the sessions of all profiles.
    pub async fn live_all_phones_session_bells(
        &self,
        now: SystemTime,
    ) -> Result<BTreeMap<SessionID, PhonePushBell>> {
        let query = "SELECT profile_id, device_id, session_id, level, until
		FROM phone_push_bells WHERE device_id = '' ORDER BY profile_id, session_id";
        let bells = self
            .query_live_phone_push_bells(now, query, Vec::new())
            .await?;
        let by_session = |bell: PhonePushBell| (SessionID::from(bell.session_id.clone()), bell);
        Ok(bells.into_iter().map(by_session).collect())
    }

    async fn query_live_phone_push_bells(
        &self,
        now: SystemTime,
        query: &'static str,
        args: Vec<String>,
    ) -> Result<Vec<PhonePushBell>> {
        let scan = move |files: &Files| {
            let rows = files
                .home()
                .all(query, params_from_iter(args), stored_bell)?;
            let mut live = Vec::new();
            let mut expired = Vec::new();
            for (mut bell, raw_until) in rows {
                if !raw_until.is_empty() {
                    match golang::parse_rfc3339(&raw_until).filter(|until| *until > now) {
                        Some(until) => {
                            bell.until = Some(until).filter(|until| *until != golang::zero_time());
                        }
                        None => {
                            expired.push(ExpiredBell {
                                profile_id: bell.profile_id,
                                device_id: bell.device_id,
                                session_id: bell.session_id,
                                raw_until,
                            });
                            continue;
                        }
                    }
                }
                live.push(bell);
            }
            Ok((live, expired))
        };
        let (live, expired) = self.0.read(scan).await?;
        if !expired.is_empty() {
            self.purge_expired_phone_push_bells(expired).await;
        }
        Ok(live)
    }

    async fn purge_expired_phone_push_bells(&self, expired: Vec<ExpiredBell>) {
        let purge = move |files: &mut Files| {
            for row in expired {
                if let Err(err) = files.home().exec(
                    "DELETE FROM phone_push_bells WHERE profile_id = ? AND device_id = ? AND session_id = ? AND until = ?",
                    [&row.profile_id, &row.device_id, &row.session_id, &row.raw_until],
                ) {
                    files.store.log(format!(
                        "purge expired phone push bell for {}/{}: {err}",
                        row.device_id, row.session_id
                    ));
                }
            }
            Ok(())
        };
        if let Err(err) = self.0.locked(purge).await {
            self.0.log(format!("purge expired phone push bells: {err}"));
        }
    }
}
