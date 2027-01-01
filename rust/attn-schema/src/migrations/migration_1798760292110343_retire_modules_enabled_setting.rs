//! Go's internal/store/migration_1798760292110343_retire_modules_enabled_setting.go.

use attn_foundation::rankkey;
use rusqlite::{Connection, params};

use crate::error::Result;
use crate::scan::{self, Text};

pub(super) fn apply(tx: &Connection) -> Result<()> {
    let raw = scan::first_row(
        tx,
        "SELECT value FROM settings WHERE key = 'modules_enabled'",
        [],
        |row| scan::text(row, 0),
    )?;
    let modules_was_on = raw.is_some_and(|v| {
        matches!(
            v.lossy().trim().to_ascii_lowercase().as_str(),
            "true" | "1" | "yes" | "on"
        )
    });

    if !modules_was_on {
        let profile_ids = scan::all_rows(
            tx,
            "SELECT id FROM profiles WHERE deleted_at = '' ORDER BY id",
            [],
            |row| scan::text(row, 0),
        )?;
        for profile_id in profile_ids {
            let Some((home_id, home_order)) = scan::first_row(
                tx,
                "SELECT id, order_key FROM desktops WHERE profile_id = ? AND kind = 'home'",
                params![&profile_id],
                |row| Ok((scan::text(row, 0)?, scan::text(row, 1)?)),
            )?
            else {
                continue;
            };
            let ordinary: Vec<(Text, Text)> = scan::all_rows(
                tx,
                "SELECT id, order_key FROM desktops WHERE profile_id = ? AND kind != 'home' ORDER BY order_key, id",
                params![&profile_id],
                |row| Ok((scan::text(row, 0)?, scan::text(row, 1)?)),
            )?;
            let Some((_, first_order)) = ordinary.first() else {
                continue;
            };
            if home_order.0 < first_order.0 {
                continue;
            }
            if let Ok(key) = rankkey::between("", &first_order.lossy())
                && key.as_bytes() < &first_order.0[..]
            {
                tx.execute(
                    "UPDATE desktops SET order_key = ? WHERE id = ?",
                    params![key, home_id],
                )?;
                continue;
            }
            let seeds = rankkey::seed(1 + ordinary.len());
            tx.execute(
                "UPDATE desktops SET order_key = ? WHERE id = ?",
                params![&seeds[0], home_id],
            )?;
            for (i, (id, _)) in ordinary.iter().enumerate() {
                tx.execute(
                    "UPDATE desktops SET order_key = ? WHERE id = ?",
                    params![&seeds[i + 1], id],
                )?;
            }
        }
    }

    tx.execute_batch("DELETE FROM settings WHERE key = 'modules_enabled';")?;
    Ok(())
}
