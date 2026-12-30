use std::collections::HashSet;
use std::time::SystemTime;

use attn_foundation::who::{Address, Party};
use attn_garden::garden::events::stronger_change;
use attn_garden::inbox::{AUTHORIZATION, Item, SEED_UPDATE};
use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{Doing, Result, StoreError};
use crate::inbox::{InboxKey, put_inbox};
use crate::sql::{Row, Sql};
use crate::store::Store;

/// Who hears of what happens to a seed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedWatch {
    pub watcher: Party,
    pub seed_id: String,
}

/// True when there was a watch to write, also one that was there already.
pub(crate) fn subscribe(tx: &Connection, watches: &[SeedWatch], now: SystemTime) -> Result<bool> {
    let mut subscribed = false;
    for SeedWatch { watcher, seed_id } in watches {
        if seed_id.is_empty() {
            continue;
        }
        tx.exec(
            "INSERT OR IGNORE INTO garden_seed_watches(watcher, seed_id, created_at) VALUES (?, ?, ?)",
            params![watcher, seed_id, golang::sortable(now)],
        )
        .doing(|| format!("subscribe {watcher} to {seed_id}"))?;
        subscribed = true;
    }
    Ok(subscribed)
}

#[derive(Clone, Debug)]
pub struct GardenSeedMailboxItem {
    pub to: Address,
    pub seed_id: String,
    pub bell_name: String,
}

#[derive(Clone, Debug)]
pub struct GardenSeedBellDelivery {
    pub to: Address,
    pub item_id: String,
}

/// A who reference in a column, with the words of Go's Scan when it is none.
pub(crate) fn scanned_who<T>(
    row: &Row,
    index: usize,
    parse: impl FnOnce(&str) -> std::result::Result<T, String>,
) -> rusqlite::Result<Option<T>> {
    let text: String = row.get(index)?;
    if text.is_empty() {
        return Ok(None);
    }
    match parse(&text) {
        Ok(found) => Ok(Some(found)),
        Err(err) => {
            let name = row.column_name(index)?;
            let failed = StoreError::new(format!(
                "sql: Scan error on column index {index}, name {}: {err}",
                golang::quote(name)
            ));
            Err(rusqlite::Error::UserFunctionError(Box::new(failed)))
        }
    }
}

impl Store {
    /// True when this call changed whether the watcher watches the seed.
    pub async fn set_garden_seed_watch(
        &self,
        watcher: &Party,
        seed_id: &str,
        watching: bool,
        now: SystemTime,
    ) -> Result<bool> {
        let (watcher, seed_id) = (watcher.clone(), seed_id.to_string());
        self.0
            .locked(move |files| {
                let home = files.home();
                let changed = if watching {
                    home.exec(
                        "
			INSERT OR IGNORE INTO garden_seed_watches(watcher, seed_id, created_at)
			VALUES (?, ?, ?)
		",
                        params![watcher, seed_id, golang::sortable(now)],
                    )
                } else {
                    home.exec(
                        "DELETE FROM garden_seed_watches WHERE watcher = ? AND seed_id = ?",
                        params![watcher, seed_id],
                    )
                };
                Ok(changed.doing(|| "set garden seed watch")? > 0)
            })
            .await
    }

    pub async fn garden_seed_watching(&self, watcher: &Party, seed_id: &str) -> Result<bool> {
        let (watcher, seed_id) = (watcher.clone(), seed_id.to_string());
        self.0
            .read(move |files| {
                let query = "
		SELECT EXISTS(SELECT 1 FROM garden_seed_watches WHERE watcher = ? AND seed_id = ?)
	";
                files
                    .home()
                    .value(query, params![watcher, seed_id])
                    .doing(|| "read garden seed watch")
            })
            .await
    }

    pub async fn garden_seed_watches(&self, seed_ids: Vec<String>) -> Result<Vec<SeedWatch>> {
        let ids = golang::json(&seed_ids)?;
        self.0
            .read(move |files| {
                let query = "SELECT watcher, seed_id FROM garden_seed_watches WHERE seed_id IN (SELECT value FROM json_each(?))";
                let home = files.home();
                let mut listed = home
                    .prepare_cached(query)
                    .doing(|| "list garden seed watches")?;
                let watches = listed
                    .query_map([ids], |row| {
                        let row = &Row::of(row);
                        let watcher = scanned_who(row, 0, Party::parse)?;
                        let seed_id = row.get(1)?;
                        Ok(watcher.map(|watcher| SeedWatch { watcher, seed_id }))
                    })
                    .doing(|| "list garden seed watches")?;
                let watches = watches.filter_map(rusqlite::Result::transpose);
                watches
                    .collect::<rusqlite::Result<_>>()
                    .doing(|| "scan garden seed watch")
            })
            .await
    }

    pub async fn garden_seeds_watched_by(&self, watcher: &Party) -> Result<Vec<String>> {
        let watcher = watcher.clone();
        self.0
            .read(move |files| {
                let query =
                    "SELECT seed_id FROM garden_seed_watches WHERE watcher = ? ORDER BY seed_id";
                files
                    .home()
                    .column(query, [&watcher])
                    .doing(|| format!("list seeds watched by {watcher}"))
            })
            .await
    }

    /// Who was rung, and whether this call is the one that handled the event.
    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
    pub async fn handle_garden_seed_event(
        &self,
        event_seq: i64,
        seed_id: &str,
        event_name: &str,
        text: &str,
        bell_name: &str,
        deliveries: Vec<GardenSeedBellDelivery>,
        now: SystemTime,
    ) -> Result<(Vec<String>, bool)> {
        if event_seq <= 0 {
            return Err(StoreError::new(format!(
                "handle Garden seed event: event_seq must be positive, got {event_seq}"
            )));
        }
        let refused =
            |why: String| StoreError::new(format!("handle Garden seed event {event_seq}: {why}"));
        if seed_id.is_empty() {
            return Err(refused("seed id is required".into()));
        }
        if event_name.is_empty() {
            return Err(refused("event name is required".into()));
        }
        if bell_name.is_empty() && !deliveries.is_empty() {
            let count = deliveries.len();
            return Err(refused(format!("quiet event has {count} deliveries")));
        }
        if deliveries
            .iter()
            .any(|delivery| delivery.item_id.is_empty())
        {
            return Err(refused(
                "delivery recipient and item id are required".into(),
            ));
        }
        let (seed_id, event_name) = (seed_id.to_string(), event_name.to_string());
        let (text, bell_name) = (text.to_string(), bell_name.to_string());
        self.0
            .locked(move |files| {
                let failed = |what: &str| format!("handle Garden seed event {event_seq}: {what}");
                let tx = files.begin()?;
                let written = tx
                    .exec(
                        "
		INSERT OR IGNORE INTO garden_seed_event_receipts(event_seq, handled_at)
		VALUES (?, ?)
	",
                        params![event_seq, golang::sortable(now)],
                    )
                    .doing(|| failed("write receipt"))?;
                if written == 0 {
                    tx.commit()?;
                    return Ok((Vec::new(), false));
                }
                let mut rung = Vec::with_capacity(deliveries.len());
                let mut seen = HashSet::new();
                for delivery in deliveries {
                    let to = delivery.to.to_string();
                    if !seen.insert(to.clone()) {
                        return Err(StoreError::new(failed(&format!("duplicate recipient {to}"))));
                    }
                    let held = tx
                        .one(
                            "SELECT id, hint FROM inbox_items WHERE address=? AND kind=? AND coalesce_key=? AND read_at=''",
                            params![to, SEED_UPDATE, seed_id],
                            |row| Ok((row.get::<String>(0)?, row.get::<String>(1)?)),
                        )
                        .optional()?;
                    let Some((existing, held)) = held else {
                        let item = Item {
                            id: delivery.item_id,
                            to: delivery.to,
                            kind: SEED_UPDATE.to_string(),
                            source: seed_id.clone(),
                            key: seed_id.clone(),
                            hint: event_name.clone(),
                            text: text.clone(),
                            notice: None,
                        };
                        put_inbox(&tx, &item, now)?;
                        tx.exec(
                            "UPDATE inbox_items SET bell_name=?, after_seq=? WHERE id=?",
                            params![bell_name, event_seq - 1, item.id],
                        )?;
                        rung.push(to);
                        continue;
                    };
                    if stronger_change(&held, &event_name) {
                        tx.exec(
                            "UPDATE inbox_items SET hint = ?, text = ? WHERE id = ?",
                            params![event_name, text, existing],
                        )
                        .doing(|| failed(&format!("promote coalesced delivery {existing}")))?;
                        rung.push(to);
                    }
                }
                tx.commit()?;
                Ok((rung, true))
            })
            .await
    }

    pub async fn unread_garden_seed_mailbox_items(
        &self,
        to: &Address,
    ) -> Result<Vec<GardenSeedMailboxItem>> {
        let to = to.clone();
        self.0
            .read(move |files| {
                let query = "SELECT source_id, bell_name FROM inbox_items
  WHERE address = ? AND kind = ? AND read_at = ''";
                files
                    .home()
                    .all(query, params![to.to_string(), SEED_UPDATE], |row| {
                        Ok(GardenSeedMailboxItem {
                            to: to.clone(),
                            seed_id: row.get(0)?,
                            bell_name: row.get(1)?,
                        })
                    })
                    .doing(|| "read queued Garden seed mailbox items")
            })
            .await
    }

    /// The unread seed updates of every recipient.
    pub async fn pending_garden_seed_mailbox_items(&self) -> Result<Vec<GardenSeedMailboxItem>> {
        self.0
            .read(|files| {
                let query = "SELECT address, source_id, bell_name FROM inbox_items
  WHERE kind = ? AND read_at = '' ORDER BY address, source_id";
                let found = files
                    .home()
                    .all(query, [SEED_UPDATE], |row| {
                        Ok((row.get::<String>(0)?, row.get(1)?, row.get(2)?))
                    })
                    .doing(|| "read all queued Garden seed mailbox items")?;
                let mut items = Vec::with_capacity(found.len());
                for (address, seed_id, bell_name) in found {
                    items.push(GardenSeedMailboxItem {
                        to: Address::parse(&address)?,
                        seed_id,
                        bell_name,
                    });
                }
                Ok(items)
            })
            .await
    }

    pub async fn unread_authorizations(&self) -> Result<Vec<InboxKey>> {
        self.0
            .read(|files| {
                let query = "SELECT address, coalesce_key FROM inbox_items
  WHERE kind = ? AND read_at = ''";
                let found = files
                    .home()
                    .all(query, [AUTHORIZATION], |row| {
                        Ok((row.get::<String>(0)?, row.get::<String>(1)?))
                    })
                    .doing(|| "read queued authorizations")?;
                let mut keys = Vec::with_capacity(found.len());
                for (address, key) in found {
                    keys.push(InboxKey {
                        to: Address::parse(&address)?,
                        kind: AUTHORIZATION.to_string(),
                        key,
                    });
                }
                Ok(keys)
            })
            .await
    }

    pub async fn pending_garden_seed_bell_names(&self) -> Result<Vec<String>> {
        self.0
            .read(|files| {
                let query = "SELECT DISTINCT bell_name FROM inbox_items
	  WHERE kind = ? AND read_at = '' ORDER BY bell_name";
                files
                    .home()
                    .column(query, [SEED_UPDATE])
                    .doing(|| "read queued Garden seed bell definitions")
            })
            .await
    }
}
