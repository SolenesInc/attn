use std::time::{Duration, SystemTime};

use attn_rt::golang;
use rusqlite::{OptionalExtension, params};

use crate::automations::{RFC3339_NANO_LAYOUT, parse_time_as};
use crate::error::Result;
use crate::file_activity::halved;
use crate::profiles::load_live_profile;
use crate::sql::{Row, Sql};
use crate::store::Store;

#[derive(Debug, Clone, PartialEq)]
pub struct CommandUsage {
    pub command_id: String,
    pub score: f64,
    pub last_used_at: SystemTime,
}

const COMMAND_USAGE_HALF_LIFE: Duration = Duration::from_secs(14 * 24 * 60 * 60);

fn decayed_command_score(score: f64, last_used_at: SystemTime, now: SystemTime) -> f64 {
    score * halved(now, last_used_at, COMMAND_USAGE_HALF_LIFE)
}

fn used_at(stamp: &str) -> Result<SystemTime> {
    parse_time_as(stamp, RFC3339_NANO_LAYOUT)
}

fn stored(row: &Row) -> rusqlite::Result<(String, f64, String)> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
}

impl Store {
    pub(crate) async fn record_command_usage(&self, profile: &str, command: &str) -> Result<()> {
        let (profile, command) = (profile.to_string(), command.to_string());
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                load_live_profile(&tx, &profile)?;
                let query = "SELECT score, last_used_at FROM command_usage WHERE profile_id = ? AND command_id = ?";
                let found = tx
                    .one(query, [&profile, &command], |row| {
                        Ok((row.get::<f64>(0)?, row.get::<String>(1)?))
                    })
                    .optional()?;
                let mut now = files.store.clock.wall();
                let mut score = 0.0;
                if let Some((kept, stamp)) = found {
                    let last = used_at(&stamp)?;
                    now = now.max(last);
                    score = decayed_command_score(kept, last, now);
                }
                tx.exec(
                    "INSERT INTO command_usage(profile_id, command_id, score, last_used_at) VALUES(?, ?, ?, ?) ON CONFLICT(profile_id, command_id) DO UPDATE SET score = excluded.score, last_used_at = excluded.last_used_at",
                    params![profile, command, score + 1.0, golang::rfc3339_nano(now)],
                )?;
                Ok(tx.commit()?)
            })
            .await
    }

    /// The scores as they are now, by command.
    pub(crate) async fn command_usage(&self, profile: &str) -> Result<Vec<CommandUsage>> {
        let profile = profile.to_string();
        self.0
            .read(move |files| {
                load_live_profile(files.home(), &profile)?;
                let query = "SELECT command_id, score, last_used_at FROM command_usage WHERE profile_id = ? ORDER BY command_id";
                let now = files.store.clock.wall();
                let rows = files.home().all(query, [profile], stored)?;
                rows.into_iter()
                    .map(|(command_id, score, stamp)| {
                        let last_used_at = used_at(&stamp)?;
                        Ok(CommandUsage {
                            command_id,
                            score: decayed_command_score(score, last_used_at, now),
                            last_used_at,
                        })
                    })
                    .collect()
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_score_decays_to_the_last_digit_as_gos_does() {
        for (score, idle, decayed) in [
            (4.25, 2_842_243_117_867_234, 0x3fea_ae42_995a_1a86),
            (5.75, 4_256_537_820_121_698, 0x3fe0_0d13_d454_666f),
            (3.25, 4_065_909_086_347_804, 0x3fd4_3d35_8465_9017),
            (6.25, 3_988_431_028_388_534, 0x3fe4_581a_4991_b9e2),
            (8.0, 4_066_474_760_600_367, 0x3fe8_e6ce_517f_a4dc),
            (0.5, 1_214_488_187_196_889, 0x3fcf_e915_d91a_3167),
        ] {
            let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_750_000_000);
            let kept = decayed_command_score(score, now - Duration::from_nanos(idle), now);
            assert_eq!(kept.to_bits(), decayed, "{score} after {idle} ns");
        }
    }
}
