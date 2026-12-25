use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_foundation::who::{Actor, Address, NOBODY, Party};
use attn_garden::garden::{
    Moment, WAIT_END_NEW_TENDER, WAIT_SEED_CLOSES, WAIT_WAKE_KEY, Wait, WaitCondition, WaitEnd,
};
use attn_garden::inbox::{Item, NOTICE};
use attn_rt::bus::Event;
use attn_rt::docstore::{self, Write, Written};
use attn_rt::{gojson, golang};
use rusqlite::{Connection, OptionalExtension, ToSql, params, params_from_iter};

use crate::automations::{RFC3339_NANO_LAYOUT, parse_time_as};
use crate::error::{Result, StoreError};
use crate::garden_nudges::scanned_who;
use crate::inbox::{InboxKey, notice_of, put_inbox, withdraw_inbox};
use crate::sql::{Row, Sql};
use crate::store::Store;

const SEED_WAIT_COLUMNS: &str =
    "seed_id, profile_id, tender, note, deadline, conditions, set_at, set_by, ended";

/// How the open wait of a seed ends. A wait that `unless_tender` set stays.
#[derive(Debug, Clone)]
pub struct WaitEnding {
    pub end: WaitEnd,
    pub unless_tender: Option<Party>,
}

impl WaitEnding {
    /// Go's WaitEndingFor.
    pub fn by_new_tender(tender: Option<Party>, now: SystemTime) -> WaitEnding {
        WaitEnding {
            end: WaitEnd {
                at: Moment(now),
                cause: WAIT_END_NEW_TENDER.into(),
                ..WaitEnd::default()
            },
            unless_tender: tender,
        }
    }
}

/// Ends the open wait, when there is one, and takes back the wake that nobody has read.
pub(crate) fn end_seed_wait(tx: &Connection, seed: &str, ending: &WaitEnding) -> Result<()> {
    let end = golang::json(&ending.end)?;
    let ended = match &ending.unless_tender {
        None => tx.exec(
            "UPDATE seed_waits SET ended = ?, resume_blocked_reason = '' WHERE seed_id = ? AND ended = ''",
            params![end, seed],
        )?,
        Some(tender) => tx.exec(
            "UPDATE seed_waits SET ended = ?, resume_blocked_reason = '' WHERE seed_id = ? AND ended = '' AND tender != ?",
            params![end, seed, tender],
        )?,
    };
    if ended == 0 {
        return Ok(());
    }
    let wake = InboxKey {
        to: Address::tender_of(seed),
        kind: NOTICE.into(),
        key: WAIT_WAKE_KEY.into(),
    };
    withdraw_inbox(tx, &wake)
}

/// The wait of one seed. The tender is None where the column is empty, and such a wait cannot be stored again.
#[derive(Clone, Debug, Default)]
pub struct SeedWait {
    pub profile_id: String,
    pub tender: Option<Party>,
    pub wait: Wait,
    pub ended: Option<WaitEnd>,
    pub resume_blocked: String,
}

impl SeedWait {
    pub fn open(&self) -> bool {
        self.ended.is_none()
    }
}

/// What a change of a seed does besides writing its documents.
#[derive(Default)]
pub struct SeedChangeEffects {
    pub seed_id: String,
    pub post: Option<Item>,
    pub withdraw: Option<InboxKey>,
    pub wait: Option<SeedWait>,
    pub end: Option<WaitEnding>,
}

/// The writes in the order given, and the seqs of the events that were given.
pub type SeedChange = (Vec<Written>, Vec<i64>);

fn at_unix(seconds: i64) -> SystemTime {
    let from_epoch = Duration::from_secs(seconds.unsigned_abs());
    match seconds < 0 {
        true => UNIX_EPOCH - from_epoch,
        false => UNIX_EPOCH + from_epoch,
    }
}

/// Go's Time.Unix, which rounds down also before 1970.
fn unix_seconds(at: SystemTime) -> i64 {
    let whole = |d: Duration| i64::try_from(d.as_secs()).unwrap_or(i64::MAX);
    match at.duration_since(UNIX_EPOCH) {
        Ok(after) => whole(after),
        Err(before) => {
            let before = before.duration();
            -whole(before) - i64::from(before.subsec_nanos() > 0)
        }
    }
}

struct Stored {
    seed_id: String,
    profile_id: String,
    tender: Option<Party>,
    note: String,
    deadline: i64,
    conditions: String,
    set_at: String,
    set_by: Option<Actor>,
    ended: String,
    resume_blocked: String,
}

fn stored(row: &Row) -> rusqlite::Result<Stored> {
    Ok(Stored {
        seed_id: row.get(0)?,
        profile_id: row.get(1)?,
        tender: scanned_who(row, 2, Party::parse)?,
        note: row.get(3)?,
        deadline: row.get(4)?,
        conditions: row.get(5)?,
        set_at: row.get(6)?,
        set_by: scanned_who(row, 7, Actor::parse)?,
        ended: row.get(8)?,
        resume_blocked: row.get(9)?,
    })
}

fn seed_wait_of(stored: Stored) -> Result<(String, SeedWait)> {
    let set_at = parse_time_as(&stored.set_at, RFC3339_NANO_LAYOUT)?;
    let conditions = gojson::parse::<Option<Vec<WaitCondition>>>(stored.conditions.as_bytes())?;
    let mut ended = None;
    if !stored.ended.is_empty() {
        let end = gojson::parse::<WaitEnd>(stored.ended.as_bytes())?;
        ended = Some(end);
    }
    let wait = SeedWait {
        profile_id: stored.profile_id,
        tender: stored.tender,
        wait: Wait {
            note: stored.note,
            deadline: Moment(at_unix(stored.deadline)),
            conditions: conditions.unwrap_or_default(),
            set_at: Moment(set_at),
            set_by: stored.set_by,
        },
        ended,
        resume_blocked: stored.resume_blocked,
    };
    Ok((stored.seed_id, wait))
}

fn seed_wait_query(filter: &str) -> String {
    format!("SELECT {SEED_WAIT_COLUMNS}, resume_blocked_reason FROM seed_waits {filter}")
}

fn nobody_as_argument(at: usize) -> StoreError {
    StoreError::new(format!("sql: converting argument ${at} type: {NOBODY}"))
}

fn put_seed_wait(tx: &Connection, seed_id: &str, wait: &SeedWait) -> Result<()> {
    let stored = golang::json(&wait.wait.conditions)?;
    let tender = wait.tender.as_ref().ok_or_else(|| nobody_as_argument(3))?;
    let set_by = wait
        .wait
        .set_by
        .as_ref()
        .ok_or_else(|| nobody_as_argument(8))?;
    let query = format!(
        "INSERT INTO seed_waits ({SEED_WAIT_COLUMNS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, '')
		ON CONFLICT(seed_id) DO UPDATE SET profile_id = excluded.profile_id, tender = excluded.tender, note = excluded.note,
			deadline = excluded.deadline, conditions = excluded.conditions, set_at = excluded.set_at, set_by = excluded.set_by, ended = '', resume_blocked_reason = ''"
    );
    tx.exec(
        &query,
        params![
            seed_id,
            wait.profile_id,
            tender,
            wait.wait.note,
            unix_seconds(wait.wait.deadline.0),
            stored,
            golang::rfc3339_nano(wait.wait.set_at.0),
            set_by
        ],
    )?;
    withdraw_inbox(
        tx,
        &InboxKey {
            to: Address::tender_of(seed_id),
            kind: NOTICE.to_string(),
            key: WAIT_WAKE_KEY.to_string(),
        },
    )
}

impl Store {
    pub async fn seed_wait(&self, seed_id: &str) -> Result<Option<SeedWait>> {
        let seed_id = seed_id.to_string();
        self.0
            .read(move |files| {
                let query = seed_wait_query("WHERE seed_id = ?");
                let found = files.home().one(&query, [seed_id], stored).optional()?;
                found.map(|found| Ok(seed_wait_of(found)?.1)).transpose()
            })
            .await
    }

    /// The waits that are open, and those that ended since then, by seed id.
    pub async fn seed_waits(&self, ended_since: SystemTime) -> Result<HashMap<String, SeedWait>> {
        self.0
            .read(move |files| {
                let query = seed_wait_query(
                    "WHERE ended = '' OR julianday(json_extract(ended, '$.at')) >= julianday(?)",
                );
                let since = golang::rfc3339_nano(ended_since);
                let mut statement = files.home().prepare_cached(&query)?;
                let mut rows = statement.query([since])?;
                let mut waits = HashMap::new();
                while let Some(row) = rows.next()? {
                    let (seed_id, wait) = seed_wait_of(stored(&Row::of(row))?)?;
                    waits.insert(seed_id, wait);
                }
                Ok(waits)
            })
            .await
    }

    pub async fn any_open_seed_wait(&self) -> Result<bool> {
        self.0
            .read(|files| {
                let query = "SELECT EXISTS(SELECT 1 FROM seed_waits WHERE ended = '')";
                Ok(files.home().value(query, [])?)
            })
            .await
    }

    pub async fn block_seed_wait_resume(&self, seed_id: &str, reason: &str) -> Result<bool> {
        let query = "UPDATE seed_waits SET resume_blocked_reason = ? WHERE seed_id = ? AND ended = '' AND resume_blocked_reason != ?";
        let args = vec![reason.to_string(), seed_id.to_string(), reason.to_string()];
        self.change_seed_wait_resume_block(query, args).await
    }

    pub async fn unblock_seed_wait_resume(&self, seed_id: &str) -> Result<bool> {
        let query = "UPDATE seed_waits SET resume_blocked_reason = '' WHERE seed_id = ? AND resume_blocked_reason != ''";
        self.change_seed_wait_resume_block(query, vec![seed_id.to_string()])
            .await
    }

    async fn change_seed_wait_resume_block(
        &self,
        query: &'static str,
        args: Vec<String>,
    ) -> Result<bool> {
        self.0
            .locked(move |files| Ok(files.home().exec(query, params_from_iter(args))? > 0))
            .await
    }

    pub async fn due_seed_waits(&self, now: SystemTime) -> Result<Vec<String>> {
        let query =
            "SELECT seed_id FROM seed_waits WHERE ended = '' AND deadline <= ? ORDER BY seed_id";
        self.seed_ids(query, move || {
            Ok(vec![Box::new(unix_seconds(now)) as Box<dyn ToSql>])
        })
        .await
    }

    pub async fn waits_naming(&self, closed_seed_id: &str) -> Result<Vec<String>> {
        let query = "SELECT seed_id FROM seed_waits, json_each(seed_waits.conditions)
		WHERE ended = '' AND json_extract(json_each.value, '$.kind') = ? AND json_extract(json_each.value, '$.target') = ?
		ORDER BY seed_id";
        let closed = closed_seed_id.to_string();
        self.seed_ids(query, move || {
            Ok(vec![
                Box::new(WAIT_SEED_CLOSES) as Box<dyn ToSql>,
                Box::new(closed),
            ])
        })
        .await
    }

    pub async fn open_waits_tended_by(
        &self,
        profile_id: &str,
        tender: &Party,
    ) -> Result<Vec<String>> {
        let query = "SELECT seed_id FROM seed_waits WHERE ended = '' AND profile_id = ? AND tender = ? ORDER BY seed_id";
        let (profile_id, tender) = (profile_id.to_string(), tender.clone());
        self.seed_ids(query, move || {
            Ok(vec![
                Box::new(profile_id) as Box<dyn ToSql>,
                Box::new(tender),
            ])
        })
        .await
    }

    async fn seed_ids(
        &self,
        query: &'static str,
        args: impl FnOnce() -> Result<Vec<Box<dyn ToSql>>> + Send + 'static,
    ) -> Result<Vec<String>> {
        self.0
            .read(move |files| Ok(files.home().column(query, params_from_iter(args()?))?))
            .await
    }

    /// Posts the wake of the wait that was set at `set_at`, or rings it again. False when there is nothing to do:
    /// that wait is over, or its wake is there.
    #[allow(clippy::too_many_arguments)]
    pub async fn post_wait_wake(
        &self,
        item: Item,
        seed_id: &str,
        set_at: SystemTime,
        at: SystemTime,
        replace: bool,
        existing_wake_id: &str,
    ) -> Result<bool> {
        let (seed_id, existing_wake_id) = (seed_id.to_string(), existing_wake_id.to_string());
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let open: bool = tx.value(
                    "SELECT EXISTS(SELECT 1 FROM seed_waits WHERE seed_id = ? AND ended = '' AND set_at = ?)",
                    params![seed_id, golang::rfc3339_nano(set_at)],
                )?;
                if !open {
                    return Ok(false);
                }
                if !replace {
                    let exists: bool = tx.value(
                        "SELECT EXISTS(SELECT 1 FROM inbox_items WHERE id = ? OR (? != '' AND id = ? AND read_at = ''))",
                        params![item.id, existing_wake_id, existing_wake_id],
                    )?;
                    if exists {
                        return Ok(false);
                    }
                    put_inbox(&tx, &item, at)?;
                    tx.commit()?;
                    return Ok(true);
                }
                let read_at: Option<String> = tx
                    .value("SELECT read_at FROM inbox_items WHERE id = ?", [&item.id])
                    .optional()?;
                match read_at {
                    Some(read_at) if !read_at.is_empty() => return Ok(false),
                    Some(_) => {
                        tx.exec(
                            "UPDATE inbox_items SET attempts = 0, attempted_at = '' WHERE id = ? AND read_at = ''",
                            [&item.id],
                        )?;
                    }
                    None => put_inbox(&tx, &item, at)?,
                }
                tx.exec(
                    "DELETE FROM inbox_delivery WHERE address = ?",
                    [item.to.to_string()],
                )?;
                tx.commit()?;
                Ok(true)
            })
            .await
    }

    pub async fn inbox_items_by_id(&self, ids: Vec<String>) -> Result<Vec<Item>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        self.0
            .read(move |files| {
                let marks = vec!["?"; ids.len()].join(",");
                let query = format!(
                    "SELECT id, address, kind, source_id, coalesce_key, hint, text, notice FROM inbox_items WHERE id IN ({marks})"
                );
                let found = files.home().all(&query, params_from_iter(ids), |row| {
                    let address: String = row.get(1)?;
                    let fields: [String; 7] = [
                        row.get(0)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                        row.get(7)?,
                    ];
                    Ok((address, fields))
                })?;
                let mut items = Vec::with_capacity(found.len());
                for (address, [id, kind, source, key, hint, text, notice]) in found {
                    items.push(Item {
                        notice: notice_of(&id, &notice)?,
                        id,
                        to: Address::parse(&address)?,
                        kind,
                        source,
                        key,
                        hint,
                        text,
                    });
                }
                Ok(items)
            })
            .await
    }

    /// Writes the documents of a change and what follows from it, all or nothing. Without a write it does nothing.
    pub async fn commit_seed_change(
        &self,
        writes: Vec<Write>,
        events: Vec<Event>,
        effects: SeedChangeEffects,
        now: SystemTime,
    ) -> docstore::Result<SeedChange> {
        self.0
            .documents
            .commit_all_with(writes, events, now, move |tx| {
                if let Some(item) = &effects.post {
                    put_inbox(tx, item, now)?;
                }
                if let Some(key) = &effects.withdraw {
                    withdraw_inbox(tx, key)?;
                }
                if let Some(ending) = &effects.end {
                    end_seed_wait(tx, &effects.seed_id, ending)?;
                }
                if let Some(wait) = &effects.wait {
                    put_seed_wait(tx, &effects.seed_id, wait)?;
                }
                Ok(true)
            })
            .await
    }
}
