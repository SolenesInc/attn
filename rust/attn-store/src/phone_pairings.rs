use std::time::SystemTime;

use attn_rt::bus::{Event, log};
use attn_rt::golang;
use rusqlite::{params, params_from_iter};

use crate::error::Result;
use crate::files::Files;
use crate::phone_push_bells::{
    PHONE_PUSH_LEVEL_ALL, format_optional_time, invalid_push_level, valid_phone_push_level,
};
use crate::sql::{Row, Sql};
use crate::store::Store;

/// A phone, as one profile paired it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhonePairing {
    pub phone_id: String,
    pub profile_id: String,
    pub phone_sign_pub: Vec<u8>,
    pub phone_noise_pub: Vec<u8>,
    pub name: String,
    pub created_at: Option<SystemTime>,
    pub last_seen_at: Option<SystemTime>,
    pub push_key: Option<PhonePushKey>,
    pub push_default: String,
    pub push_paused: bool,
    /// None for a pause without an end.
    pub push_paused_until: Option<SystemTime>,
    pub api: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhonePushKey {
    pub id: Vec<u8>,
    pub key: Vec<u8>,
}

struct ExpiredPause {
    phone_id: String,
    profile_id: String,
    raw_until: String,
}

struct StoredPairing {
    pairing: PhonePairing,
    created: String,
    seen: String,
    paused_until: String,
}

fn stored_pairing(row: &Row) -> rusqlite::Result<StoredPairing> {
    let push_key_id: Option<Vec<u8>> = row.get(7)?;
    let push_key: Option<Vec<u8>> = row.get(8)?;
    Ok(StoredPairing {
        pairing: PhonePairing {
            phone_id: row.get(0)?,
            profile_id: row.get(1)?,
            phone_sign_pub: row.get(2)?,
            phone_noise_pub: row.get(3)?,
            name: row.get(4)?,
            push_key: push_key_id.map(|id| PhonePushKey {
                id,
                key: push_key.unwrap_or_default(),
            }),
            push_default: row.get(9)?,
            push_paused: row.get::<i64>(10)? != 0,
            api: row.get(12)?,
            ..PhonePairing::default()
        },
        created: row.get(5)?,
        seen: row.get(6)?,
        paused_until: row.get(11)?,
    })
}

fn stored_time(text: &str) -> Option<SystemTime> {
    golang::parse_rfc3339(text).filter(|at| *at != golang::zero_time())
}

fn scan_phone_pairings(
    files: &Files,
    profile_id: &str,
    now: Option<SystemTime>,
) -> Result<(Vec<PhonePairing>, Vec<ExpiredPause>)> {
    let query = if profile_id.is_empty() {
        "SELECT device_id, profile_id, device_sign_pub, device_noise_pub, name, created_at, last_seen_at, push_key_id, push_key, push_default, push_paused, push_paused_until, api
			FROM phone_pairings ORDER BY created_at, device_id, profile_id"
    } else {
        "SELECT device_id, profile_id, device_sign_pub, device_noise_pub, name, created_at, last_seen_at, push_key_id, push_key, push_default, push_paused, push_paused_until, api
			FROM phone_pairings WHERE profile_id = ? ORDER BY created_at, device_id, profile_id"
    };
    let args = Some(profile_id).filter(|id| !id.is_empty());
    let rows = files
        .home()
        .all(query, params_from_iter(args), stored_pairing)?;
    let mut pairings = Vec::with_capacity(rows.len());
    let mut expired = Vec::new();
    for row in rows {
        let mut p = row.pairing;
        if !valid_phone_push_level(&p.push_default) {
            p.push_default = PHONE_PUSH_LEVEL_ALL.into();
        }
        if p.push_paused && !row.paused_until.is_empty() {
            let parsed = golang::parse_rfc3339(&row.paused_until);
            match now {
                Some(now) if !parsed.is_some_and(|until| until > now) => {
                    p.push_paused = false;
                    expired.push(ExpiredPause {
                        phone_id: p.phone_id.clone(),
                        profile_id: p.profile_id.clone(),
                        raw_until: row.paused_until,
                    });
                }
                _ => p.push_paused_until = parsed.filter(|at| *at != golang::zero_time()),
            }
        }
        p.created_at = stored_time(&row.created);
        p.last_seen_at = stored_time(&row.seen);
        pairings.push(p);
    }
    Ok((pairings, expired))
}

impl Store {
    /// The phones of all profiles.
    pub(crate) async fn phone_pairings(&self) -> Result<Vec<PhonePairing>> {
        let (pairings, _) = self.scan_pairings(String::new(), None).await?;
        Ok(pairings)
    }

    /// `phone_pairings`, with the pauses that ended before `now` cleared.
    pub(crate) async fn active_phone_pairings(&self, now: SystemTime) -> Result<Vec<PhonePairing>> {
        self.active_pairings(String::new(), now).await
    }

    pub(crate) async fn phone_pairings_for_profile(
        &self,
        profile_id: &str,
    ) -> Result<Vec<PhonePairing>> {
        if profile_id.is_empty() {
            return Ok(Vec::new());
        }
        let (pairings, _) = self.scan_pairings(profile_id.into(), None).await?;
        Ok(pairings)
    }

    pub(crate) async fn active_phone_pairings_for_profile(
        &self,
        profile_id: &str,
        now: SystemTime,
    ) -> Result<Vec<PhonePairing>> {
        if profile_id.is_empty() {
            return Ok(Vec::new());
        }
        self.active_pairings(profile_id.into(), now).await
    }

    async fn active_pairings(
        &self,
        profile_id: String,
        now: SystemTime,
    ) -> Result<Vec<PhonePairing>> {
        let now = Some(now).filter(|now| *now != golang::zero_time());
        let (pairings, expired) = self.scan_pairings(profile_id, now).await?;
        if !expired.is_empty() {
            self.purge_expired_phone_pauses(expired).await;
        }
        Ok(pairings)
    }

    async fn scan_pairings(
        &self,
        profile_id: String,
        now: Option<SystemTime>,
    ) -> Result<(Vec<PhonePairing>, Vec<ExpiredPause>)> {
        self.0
            .read(move |files| scan_phone_pairings(files, &profile_id, now))
            .await
    }

    async fn purge_expired_phone_pauses(&self, expired: Vec<ExpiredPause>) {
        let purge = move |files: &mut Files| {
            for row in expired {
                if let Err(err) = files.home().exec(
                    "UPDATE phone_pairings SET push_paused = 0, push_paused_until = '' WHERE device_id = ? AND profile_id = ? AND push_paused = 1 AND push_paused_until = ?",
                    [&row.phone_id, &row.profile_id, &row.raw_until],
                ) {
                    files.store.log(format!(
                        "purge expired phone pause for {}: {err}",
                        row.phone_id
                    ));
                }
            }
            Ok(())
        };
        if let Err(err) = self.0.locked(purge).await {
            self.0.log(format!("purge expired phone pauses: {err}"));
        }
    }

    /// Whether the profile has the phone.
    pub(crate) async fn set_phone_pairing_push_prefs(
        &self,
        phone_id: &str,
        profile_id: &str,
        default_level: &str,
        paused: bool,
        paused_until: Option<SystemTime>,
        facts: Vec<Event>,
    ) -> Result<bool> {
        if !valid_phone_push_level(default_level) {
            return Err(invalid_push_level(default_level));
        }
        let paused_until = paused_until.filter(|_| paused);
        let (phone_id, profile_id) = (phone_id.to_string(), profile_id.to_string());
        let default_level = default_level.to_string();
        let set = move |files: &mut Files| {
            let tx = files.begin()?;
            let changed = tx.exec(
                "UPDATE phone_pairings SET push_default = ?, push_paused = ?, push_paused_until = ? WHERE device_id = ? AND profile_id = ?",
                params![
                    default_level,
                    i64::from(paused),
                    format_optional_time(paused_until),
                    phone_id,
                    profile_id
                ],
            )?;
            if changed > 0 {
                files.append_home_facts(&facts)?;
            }
            tx.commit()?;
            Ok(changed > 0)
        };
        self.0.locked(set).await
    }

    /// A phone that pairs again loses its push key and the version of its app.
    pub async fn add_phone_pairing(&self, p: PhonePairing) -> Result<()> {
        let add = move |files: &mut Files| {
            let now = golang::rfc3339_nano(p.created_at.unwrap_or_else(golang::zero_time));
            files.home().exec(
                "INSERT INTO phone_pairings (device_id, profile_id, device_sign_pub, device_noise_pub, name, created_at, last_seen_at)
		VALUES (?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT(device_id, profile_id) DO UPDATE SET device_sign_pub = excluded.device_sign_pub,
			device_noise_pub = excluded.device_noise_pub, name = excluded.name, created_at = excluded.created_at, last_seen_at = excluded.last_seen_at,
			push_key_id = NULL, push_key = NULL, api = 0",
                params![
                    p.phone_id,
                    p.profile_id,
                    p.phone_sign_pub,
                    p.phone_noise_pub,
                    p.name,
                    now,
                    now
                ],
            )?;
            Ok(())
        };
        self.0.locked(add).await
    }

    pub async fn set_phone_pairing_api(
        &self,
        phone_id: &str,
        profile_id: &str,
        api: i64,
    ) -> Result<()> {
        let (phone_id, profile_id) = (phone_id.to_string(), profile_id.to_string());
        let set = move |files: &mut Files| {
            files.home().exec(
                "UPDATE phone_pairings SET api = ? WHERE device_id = ? AND profile_id = ?",
                params![api, phone_id, profile_id],
            )?;
            Ok(())
        };
        self.0.locked(set).await
    }

    /// The phone's push key: `fresh` when it had none.
    pub async fn phone_push_key(
        &self,
        phone_id: &str,
        profile_id: &str,
        fresh: PhonePushKey,
    ) -> Result<PhonePushKey> {
        let (phone_id, profile_id) = (phone_id.to_string(), profile_id.to_string());
        let kept = move |files: &mut Files| {
            files.home().exec(
                "UPDATE phone_pairings SET push_key_id = ?, push_key = ? WHERE device_id = ? AND profile_id = ? AND push_key_id IS NULL",
                params![fresh.id, fresh.key, phone_id, profile_id],
            )?;
            let query = "SELECT push_key_id, push_key FROM phone_pairings WHERE device_id = ? AND profile_id = ?";
            let key = files.home().one(query, [&phone_id, &profile_id], |row| {
                Ok(PhonePushKey {
                    id: row.get::<Option<Vec<u8>>>(0)?.unwrap_or_default(),
                    key: row.get::<Option<Vec<u8>>>(1)?.unwrap_or_default(),
                })
            })?;
            Ok(key)
        };
        self.0.locked(kept).await
    }

    pub async fn touch_phone_pairing(
        &self,
        phone_id: &str,
        profile_id: &str,
        seen: SystemTime,
        facts: Vec<Event>,
    ) -> Result<()> {
        let (phone_id, profile_id) = (phone_id.to_string(), profile_id.to_string());
        let touch = move |files: &mut Files| {
            let tx = files.begin()?;
            tx.exec(
                "UPDATE phone_pairings SET last_seen_at = ? WHERE device_id = ? AND profile_id = ?",
                [&golang::rfc3339_nano(seen), &phone_id, &profile_id],
            )?;
            let at = match seen == golang::zero_time() {
                true => files.store.clock.wall(),
                false => seen,
            };
            log::append(&tx, &facts, at)?;
            Ok(tx.commit()?)
        };
        self.0.locked(touch).await
    }

    /// Forgets the phone of the profile, with what was sent to it and its bells. Whether there was one.
    pub(crate) async fn remove_phone_pairing(
        &self,
        phone_id: &str,
        profile_id: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let (phone_id, profile_id) = (phone_id.to_string(), profile_id.to_string());
        let remove = move |files: &mut Files| {
            let tx = files.begin()?;
            let of = [&phone_id, &profile_id];
            let removed = tx.exec(
                "DELETE FROM phone_pairings WHERE device_id = ? AND profile_id = ?",
                of,
            )?;
            tx.exec(
                "DELETE FROM sent_phone_pushes WHERE phone_id = ? AND profile_id = ?",
                of,
            )?;
            tx.exec(
                "DELETE FROM phone_push_bells WHERE device_id = ? AND profile_id = ?",
                of,
            )?;
            if removed > 0 {
                files.append_home_facts(&facts)?;
            }
            tx.commit()?;
            Ok(removed > 0)
        };
        self.0.locked(remove).await
    }
}
