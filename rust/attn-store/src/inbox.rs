use std::collections::HashMap;
use std::time::SystemTime;

use attn_foundation::who::{Actor, Address, Party};
use attn_garden::garden::events::stronger_change;
use attn_garden::inbox::{
    self, DEFAULT_INBOX_LIMIT, Item, MAX_ATTEMPTS, MAX_INBOX_LIMIT, Message, PEER_MESSAGE,
    SEED_UPDATE,
};
use attn_protocol::{SessionID, SupervisorNotice};
use attn_rt::bus::Event;
use attn_rt::docstore::Written;
use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::asks::{NoteBeside, commit_note};
use crate::error::{Doing, Kind, Result, StoreError};
use crate::sql::{Row, Sql};
use crate::store::Store;
use crate::timestamps::parse_store_time;

/// The items to one address that stand for the same thing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxKey {
    pub to: Address,
    pub kind: String,
    pub key: String,
}

/// What an agent was told of a seed, by the seed or by the seed's agent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToldOfSeed {
    pub unread: bool,
    pub last_read_at: Option<SystemTime>,
}

/// Takes back what nobody has read.
pub(crate) fn withdraw_inbox(tx: &Connection, key: &InboxKey) -> Result<()> {
    tx.exec(
        "DELETE FROM inbox_items WHERE address=? AND kind=? AND coalesce_key=? AND read_at=''",
        params![key.to.to_string(), key.kind, key.key],
    )?;
    Ok(())
}
#[derive(Debug, Clone)]
pub struct InboxItem {
    pub item: Item,
    pub attempts: i64,
    pub attempted_at: String,
    pub notified_at: String,
    pub read_at: String,
    pub read_by: String,
    pub created_at: String,
    pub bell_name: String,
    pub after_seq: i64,
}

#[derive(Debug, Clone)]
pub struct InboxDelivery {
    pub item: InboxItem,
    pub peer: Option<Message>,
}

#[derive(Debug, Clone)]
pub struct InboxBatch {
    /// What the reader is told, with one update for each seed.
    pub deliveries: Vec<InboxDelivery>,
    pub read: Vec<InboxDelivery>,
    pub remaining: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InboxAttempt {
    pub live: usize,
    pub typed: usize,
    pub unread: usize,
    pub last: Option<SystemTime>,
}

const INBOX_DELIVERY_COLUMNS: &str = "i.id, i.address, i.kind, i.source_id, i.coalesce_key,
		       i.hint, i.text, i.created_at, i.notified_at, i.read_at, i.read_by, i.attempts, i.attempted_at, i.bell_name, i.after_seq, i.notice,
		       COALESCE(p.id, ''), COALESCE(p.sender, ''),
		       COALESCE(p.body, ''), COALESCE(p.created_at, ''), COALESCE(p.turn, ''), COALESCE(p.as_user, 0)";

fn item_row(row: &Row) -> rusqlite::Result<(InboxItem, String)> {
    let address: String = row.get(1)?;
    let item = InboxItem {
        item: Item {
            id: row.get(0)?,
            to: Address::tender_of(""),
            kind: row.get(2)?,
            source: row.get(3)?,
            key: row.get(4)?,
            hint: row.get(5)?,
            text: row.get(6)?,
            notice: None,
        },
        created_at: row.get(7)?,
        notified_at: row.get(8)?,
        read_at: row.get(9)?,
        read_by: row.get(10)?,
        attempts: row.get(11)?,
        attempted_at: row.get(12)?,
        bell_name: row.get(13)?,
        after_seq: row.get(14)?,
    };
    Ok((item, address))
}

fn address_of(text: &str) -> Result<Address> {
    Address::parse(text).map_err(StoreError::new)
}

fn inbox_item_by_id(conn: &Connection, id: &str) -> Result<Option<InboxItem>> {
    let found = conn
        .one(
            "
		SELECT id, address, kind, source_id, coalesce_key,
		       hint, text, created_at, notified_at, read_at, read_by, attempts, attempted_at, bell_name, after_seq
		FROM inbox_items WHERE id = ?
	",
            [id],
            item_row,
        )
        .optional()?;
    let Some((mut item, address)) = found else {
        return Ok(None);
    };
    item.item.to = address_of(&address)?;
    Ok(Some(item))
}

pub(crate) fn notice_of(item: &str, stored: &str) -> Result<Option<SupervisorNotice>> {
    if stored.is_empty() {
        return Ok(None);
    }
    attn_rt::gojson::parse(stored.as_bytes()).doing(|| format!("inbox item {item} notice"))
}

fn delivery(row: &Row) -> Result<InboxDelivery> {
    let (mut item, address) = item_row(row)?;
    let notice: String = row.get(15)?;
    let (peer_id, sender): (String, String) = (row.get(16)?, row.get(17)?);
    let message = Message {
        id: peer_id,
        sender: None,
        body: row.get(18)?,
        created_at: row.get(19)?,
        turn: attn_protocol::PeerTurn::from_wire(row.get::<String>(20)?),
        as_user: row.get(21)?,
    };
    item.item.notice = notice_of(&item.item.id, &notice)?;
    item.item.to = address_of(&address)?;
    if item.item.kind != PEER_MESSAGE {
        return Ok(InboxDelivery { item, peer: None });
    }
    if message.id.is_empty() {
        return Err(StoreError::new(format!(
            "peer mailbox item {} has no peer message",
            item.item.id
        )));
    }
    let sender = Actor::parse(&sender)
        .map_err(StoreError::new)
        .doing(|| format!("peer message {}", message.id))?;
    let peer = Some(Message {
        sender: Some(sender),
        ..message
    });
    Ok(InboxDelivery { item, peer })
}

fn normalize_limit(limit: i64) -> usize {
    let limit = match limit {
        ..=0 => DEFAULT_INBOX_LIMIT,
        limit => limit.min(MAX_INBOX_LIMIT),
    };
    limit as usize
}

fn deliveries(conn: &Connection, addresses: &str) -> Result<Vec<InboxDelivery>> {
    let listing = || "list unread inbox items";
    let query = format!(
        "
		SELECT {INBOX_DELIVERY_COLUMNS}
		FROM inbox_items i
		LEFT JOIN peer_messages p ON i.kind = ? AND p.id = i.source_id
		WHERE i.address IN (SELECT value FROM json_each(?)) AND i.read_at = ''
		ORDER BY i.created_at, i.id
	"
    );
    let mut statement = conn.prepare_cached(&query).doing(listing)?;
    let mut rows = statement.query([PEER_MESSAGE, addresses]).doing(listing)?;
    let mut deliveries = Vec::new();
    while let Some(row) = rows.next().doing(listing)? {
        deliveries.push(delivery(&Row::of(row)).doing(|| "scan unread inbox item")?);
    }
    Ok(deliveries)
}

fn one_update_per_seed(deliveries: &[InboxDelivery]) -> Vec<InboxDelivery> {
    let mut out: Vec<InboxDelivery> = Vec::with_capacity(deliveries.len());
    let mut first: HashMap<&str, usize> = HashMap::new();
    for delivery in deliveries {
        if delivery.item.item.kind != SEED_UPDATE {
            out.push(delivery.clone());
            continue;
        }
        let Some(&at) = first.get(delivery.item.item.source.as_str()) else {
            first.insert(&delivery.item.item.source, out.len());
            out.push(delivery.clone());
            continue;
        };
        let held = &mut out[at].item;
        if stronger_change(&held.item.hint, &delivery.item.item.hint) {
            held.item.hint = delivery.item.item.hint.clone();
            held.item.text = delivery.item.item.text.clone();
        }
        held.after_seq = held.after_seq.min(delivery.item.after_seq);
    }
    out
}

fn json_strings(values: &[String]) -> String {
    golang::json(&values).unwrap_or_default()
}

pub(crate) fn address_json(addresses: &[Address]) -> String {
    let values: Vec<String> = addresses.iter().map(Address::to_string).collect();
    json_strings(&values)
}

pub(crate) fn items_json(items: &[String]) -> String {
    json_strings(items)
}

pub(crate) fn put_inbox(tx: &Connection, item: &Item, at: SystemTime) -> Result<()> {
    put_new_inbox(tx, item, at).or_else(|err| match err.is(Kind::InboxItemExists) {
        true => Ok(()),
        false => Err(err),
    })
}

pub(crate) fn put_new_inbox(tx: &Connection, item: &Item, at: SystemTime) -> Result<()> {
    let to = item.to.to_string();
    address_of(&to)?;
    let query = "SELECT EXISTS(SELECT 1 FROM inbox_items WHERE id=?)";
    if tx.value(query, [&item.id])? {
        return Err(StoreError::of(
            Kind::InboxItemExists,
            "inbox item already exists",
        ));
    }
    if !item.key.is_empty() {
        let key = InboxKey {
            to: item.to.clone(),
            kind: item.kind.clone(),
            key: item.key.clone(),
        };
        withdraw_inbox(tx, &key)?;
    }
    let notice = match &item.notice {
        Some(notice) => golang::json(notice)?,
        None => String::new(),
    };
    tx.exec(
        "INSERT INTO inbox_items(id,address,kind,source_id,coalesce_key,hint,text,notice,created_at) VALUES(?,?,?,?,?,?,?,?,?)",
        params![item.id, to, item.kind, item.source, item.key, item.hint, item.text, notice, golang::sortable(at)],
    )?;
    Ok(())
}

fn count_unread(conn: &Connection, addresses: &[Address], last: &str) -> Result<InboxAttempt> {
    let mut result = InboxAttempt {
        last: parse_store_time(last),
        ..InboxAttempt::default()
    };
    let rows = conn.all(
        "
		SELECT i.kind, i.attempts, COALESCE(p.turn, ''), COALESCE(p.as_user, 0)
		FROM inbox_items i
		LEFT JOIN peer_messages p ON i.kind = ? AND p.id = i.source_id
		WHERE i.address IN (SELECT value FROM json_each(?)) AND i.read_at = ''",
        [PEER_MESSAGE, &address_json(addresses)],
        |row| {
            let peer = Message {
                turn: attn_protocol::PeerTurn::from_wire(row.get::<String>(2)?),
                as_user: row.get(3)?,
                ..Message::default()
            };
            Ok((row.get::<String>(0)?, row.get::<i64>(1)?, peer))
        },
    )?;
    for (kind, attempts, peer) in rows {
        result.unread += 1;
        if attempts < MAX_ATTEMPTS as i64 {
            result.live += 1;
        }
        if inbox::typed(&kind, Some(&peer)) {
            result.typed += 1;
        }
    }
    Ok(result)
}

fn set_outstanding(tx: &Connection, to: &Address, at: SystemTime) -> Result<()> {
    tx.exec(
        "INSERT INTO inbox_delivery(address,outstanding_at) VALUES(?,?) ON CONFLICT(address) DO UPDATE SET outstanding_at=excluded.outstanding_at",
        params![to.to_string(), golang::sortable(at)],
    )?;
    Ok(())
}

pub(crate) fn acknowledge_read(tx: &Connection, reader: &str, addresses: &[Address]) -> Result<()> {
    tx.exec(
        "DELETE FROM inbox_delivery WHERE address IN (SELECT value FROM json_each(?))",
        [address_json(addresses)],
    )?;
    end_doorbell(tx, reader)
}

fn end_doorbell(tx: &Connection, session: &str) -> Result<()> {
    tx.exec(
        "DELETE FROM inbox_doorbells WHERE session_id=? AND pending_input=''",
        [session],
    )?;
    tx.exec(
        "UPDATE inbox_doorbells SET rung_at='' WHERE session_id=?",
        [session],
    )?;
    Ok(())
}

fn clear_pending_input(tx: &Connection, session: &str) -> Result<()> {
    tx.exec(
        "UPDATE inbox_doorbells SET pending_input='' WHERE session_id=?",
        [session],
    )?;
    tx.exec(
        "DELETE FROM inbox_doorbells WHERE session_id=? AND rung_at='' AND pending_input=''",
        [session],
    )?;
    Ok(())
}

fn ring_doorbell(tx: &Connection, session: &str, stamp: &str) -> Result<()> {
    tx.exec(
        "INSERT INTO inbox_doorbells(session_id,rung_at) VALUES(?,?) ON CONFLICT(session_id) DO UPDATE SET rung_at=excluded.rung_at",
        [session, stamp],
    )?;
    Ok(())
}

/// The stamp by which `Store::return_inbox_ring` knows what a ring marked.
pub fn inbox_ring_stamp(at: SystemTime) -> String {
    golang::sortable(at)
}

fn read_batch(
    tx: &Transaction,
    addresses: &[Address],
    read_by: &str,
    limit: i64,
    at: SystemTime,
) -> Result<InboxBatch> {
    let address_json = address_json(addresses);
    let mut mail = deliveries(tx, &address_json)?;
    mail.retain(|d| !inbox::users_voice(&d.item.item.kind, d.peer.as_ref()));
    let taken = normalize_limit(limit).min(mail.len());
    let rest = mail.split_off(taken);
    let mut taken = mail;
    let seeds: Vec<String> = taken
        .iter()
        .filter(|d| d.item.item.kind == SEED_UPDATE)
        .map(|d| d.item.item.source.clone())
        .collect();
    let (more, left): (Vec<_>, Vec<_>) = rest
        .into_iter()
        .partition(|d| d.item.item.kind == SEED_UPDATE && seeds.contains(&d.item.item.source));
    taken.extend(more);
    let stamp = golang::sortable(at);
    for InboxDelivery { item, .. } in &mut taken {
        let changed = tx
            .exec(
                "
			UPDATE inbox_items
			SET notified_at = CASE WHEN notified_at = '' THEN ? ELSE notified_at END,
			    read_at = ?, read_by = ?
			WHERE id = ? AND address IN (SELECT value FROM json_each(?)) AND read_at = ''
		",
                params![stamp, stamp, read_by, item.item.id, address_json],
            )
            .doing(|| format!("read inbox item {}", item.item.id))?;
        if changed != 1 {
            return Err(StoreError::new(format!(
                "read inbox item {}: receipt was not written",
                item.item.id
            )));
        }
        if item.notified_at.is_empty() {
            item.notified_at.clone_from(&stamp);
        }
        item.read_at.clone_from(&stamp);
        item.read_by = read_by.to_string();
    }
    acknowledge_read(tx, read_by, addresses)?;
    Ok(InboxBatch {
        deliveries: one_update_per_seed(&taken),
        remaining: one_update_per_seed(&left).len(),
        read: taken,
    })
}

impl Store {
    pub async fn inbox_item(&self, id: &str) -> Result<Option<InboxItem>> {
        let id = id.to_string();
        self.0
            .read(move |files| inbox_item_by_id(files.home(), &id))
            .await
    }

    pub async fn told_of_seed(
        &self,
        addresses: Vec<Address>,
        seed: &str,
        agent: &SessionID,
    ) -> Result<ToldOfSeed> {
        let (seed, agent) = (
            seed.to_string(),
            Party::session(agent.as_str()).actor().to_string(),
        );
        self.0
            .read(move |files| {
                let query = "
		SELECT read_at FROM inbox_items
		WHERE kind = ? AND source_id = ? AND address IN (SELECT value FROM json_each(?))
		UNION ALL
		SELECT i.read_at FROM inbox_items i JOIN peer_messages p ON p.id = i.source_id
		WHERE i.kind = ? AND p.sender = ? AND i.address IN (SELECT value FROM json_each(?))";
                let to = address_json(&addresses);
                let read: Vec<String> = files.home().column(
                    query,
                    params![SEED_UPDATE, seed, to, PEER_MESSAGE, agent, to],
                )?;
                Ok(ToldOfSeed {
                    unread: read.iter().any(String::is_empty),
                    last_read_at: read.iter().filter_map(|at| parse_store_time(at)).max(),
                })
            })
            .await
    }

    pub async fn unread_inbox_deliveries(
        &self,
        addresses: Vec<Address>,
    ) -> Result<Vec<InboxDelivery>> {
        self.0
            .read(move |files| deliveries(files.home(), &address_json(&addresses)))
            .await
    }

    /// When the session last read news of the seed or a message from the sender.
    pub async fn news_read_at(
        &self,
        read_by: &SessionID,
        seed: &str,
        sender: &Actor,
    ) -> Result<Option<SystemTime>> {
        let (read_by, seed, sender) = (read_by.to_string(), seed.to_string(), sender.clone());
        self.0
            .read(move |files| {
                let read: Option<String> = files
                    .home()
                    .value(
                        "SELECT MAX(read_at) FROM (
		SELECT read_at FROM inbox_items WHERE kind=? AND source_id=? AND read_by=?
		UNION ALL
		SELECT i.read_at FROM peer_messages p JOIN inbox_items i ON i.kind=? AND i.source_id=p.id
		WHERE p.sender=? AND i.read_by=?
	)",
                        params![SEED_UPDATE, seed, read_by, PEER_MESSAGE, sender, read_by],
                    )
                    .doing(|| format!("read when {read_by} last read of seed {seed}"))?;
                Ok(read.as_deref().and_then(golang::parse_rfc3339))
            })
            .await
    }

    /// Marks the oldest mail as read, but what the user said stays for the composer. Updates of a seed that is taken
    /// are taken with it, past the limit.
    pub async fn read_inbox(
        &self,
        addresses: Vec<Address>,
        read_by: &SessionID,
        limit: i64,
        at: SystemTime,
    ) -> Result<InboxBatch> {
        let read_by = read_by.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let batch = read_batch(&tx, &addresses, &read_by, limit, at)?;
                tx.commit()?;
                Ok(batch)
            })
            .await
    }

    pub async fn read_garden_seed_inbox_items(
        &self,
        to: &Address,
        read_by: &SessionID,
        seed: &str,
        at: SystemTime,
    ) -> Result<bool> {
        let (to, read_by, seed) = (to.clone(), read_by.to_string(), seed.to_string());
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let stamp = golang::sortable(at);
                let changed = tx.exec(
                    "UPDATE inbox_items SET notified_at=CASE WHEN notified_at='' THEN ? ELSE notified_at END,read_at=?,read_by=? WHERE address=? AND kind=? AND coalesce_key=? AND read_at=''",
                    params![stamp, stamp, read_by, to.to_string(), SEED_UPDATE, seed],
                )?;
                if changed > 0 {
                    acknowledge_read(&tx, &read_by, &[to])?;
                }
                tx.commit()?;
                Ok(changed > 0)
            })
            .await
    }

    /// Puts an item, and answers with its id also when it was there.
    pub async fn put_inbox(&self, item: Item, at: SystemTime) -> Result<String> {
        let id = item.id.clone();
        match self.put_new_inbox(item, at).await {
            Err(err) if !err.is(Kind::InboxItemExists) => Err(err),
            _ => Ok(id),
        }
    }

    pub async fn put_new_inbox(&self, item: Item, at: SystemTime) -> Result<()> {
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                put_new_inbox(&tx, &item, at)?;
                Ok(tx.commit()?)
            })
            .await
    }

    /// An item that the seed's log keeps as a note. The note, the item and every event commit together.
    pub async fn put_inbox_with_note(
        &self,
        item: Item,
        note: NoteBeside,
    ) -> Result<(Written, Vec<i64>)> {
        self.0
            .locked(move |files| {
                let now = note.now;
                commit_note(files, note, |tx| put_new_inbox(tx, &item, now))
            })
            .await
    }

    pub async fn withdraw_inbox(&self, to: &Address, kind: &str, key: &str) -> Result<()> {
        let key = InboxKey {
            to: to.clone(),
            kind: kind.to_string(),
            key: key.to_string(),
        };
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                withdraw_inbox(&tx, &key)?;
                Ok(tx.commit()?)
            })
            .await
    }

    pub async fn inbox_attempt(&self, to: &Address) -> Result<InboxAttempt> {
        let to = to.clone();
        self.0
            .read(move |files| {
                let last: String = files.home().value(
                    "SELECT COALESCE((SELECT outstanding_at FROM inbox_delivery WHERE address=?),'')",
                    [to.to_string()],
                )?;
                count_unread(files.home(), &[to], &last)
            })
            .await
    }

    pub async fn session_inbox(
        &self,
        session: &SessionID,
        addresses: Vec<Address>,
    ) -> Result<InboxAttempt> {
        let session = session.to_string();
        self.0
            .read(move |files| {
                let last: String = files.home().value(
                    "SELECT COALESCE((SELECT rung_at FROM inbox_doorbells WHERE session_id=?),'')",
                    [session],
                )?;
                count_unread(files.home(), &addresses, &last)
            })
            .await
    }

    pub async fn end_inbox_wake(&self, to: &Address) -> Result<()> {
        let to = to.to_string();
        self.0
            .locked(move |files| {
                let query = "DELETE FROM inbox_delivery WHERE address=?";
                files.home().exec(query, [to])?;
                Ok(())
            })
            .await
    }

    /// Counts a wake of an address. False when nothing unread has an attempt left.
    pub async fn stamp_inbox_wake(
        &self,
        to: &Address,
        session: &SessionID,
        at: SystemTime,
    ) -> Result<bool> {
        let (to, session) = (to.clone(), session.to_string());
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let changed = tx.exec(
                    "UPDATE inbox_items SET attempts=attempts+1,attempted_at=? WHERE address=? AND read_at='' AND attempts<?",
                    params![golang::sortable(at), to.to_string(), MAX_ATTEMPTS as i64],
                )?;
                if changed == 0 {
                    return Ok(false);
                }
                set_outstanding(&tx, &to, at)?;
                ring_doorbell(&tx, &session, &inbox_ring_stamp(at))?;
                tx.commit()?;
                Ok(true)
            })
            .await
    }

    pub async fn forget_doorbell(&self, session: &SessionID) -> Result<()> {
        let session = session.to_string();
        self.0
            .locked(move |files| {
                let query = "DELETE FROM inbox_doorbells WHERE session_id=?";
                files.home().exec(query, [session])?;
                Ok(())
            })
            .await
    }

    pub async fn pending_doorbell_input(&self, session: &SessionID) -> Result<String> {
        let session = session.to_string();
        self.0
            .read(move |files| {
                let query = "SELECT COALESCE((SELECT pending_input FROM inbox_doorbells WHERE session_id=?),'')";
                Ok(files.home().value(query, [session])?)
            })
            .await
    }

    pub async fn save_pending_doorbell_input(&self, session: &SessionID, raw: &str) -> Result<()> {
        let (session, raw) = (session.to_string(), raw.to_string());
        self.0
            .locked(move |files| {
                files.home().exec(
                    "INSERT INTO inbox_doorbells(session_id,rung_at,pending_input) VALUES(?,'',?) ON CONFLICT(session_id) DO UPDATE SET pending_input=excluded.pending_input",
                    [session, raw],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn clear_pending_doorbell_input(&self, session: &SessionID) -> Result<()> {
        let session = session.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                clear_pending_input(&tx, &session)?;
                Ok(tx.commit()?)
            })
            .await
    }

    /// Marks what a ring of the session shows. `typed` are the items that the ring types in, `opened` the address that
    /// the ring is for, and the answer the stamp that takes the ring back.
    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
    pub async fn ring_session(
        &self,
        session: &SessionID,
        addresses: Vec<Address>,
        opened: Option<Address>,
        typed: Vec<String>,
        held: bool,
        notified: bool,
        at: SystemTime,
        facts: impl FnOnce(&str) -> Vec<Event> + Send + 'static,
    ) -> Result<String> {
        let session = session.to_string();
        self.0
            .locked(move |files| {
                let stamp = inbox_ring_stamp(at);
                let address_json = address_json(&addresses);
                let tx = files.begin()?;
                for id in &typed {
                    tx.exec(
                        "UPDATE inbox_items SET notified_at=CASE WHEN notified_at='' THEN ? ELSE notified_at END,read_at=?,read_by=?,held=? WHERE id=? AND address IN (SELECT value FROM json_each(?)) AND read_at=''",
                        params![stamp, stamp, session, held, id, address_json],
                    )
                    .doing(|| format!("read typed inbox item {id}"))?;
                }
                clear_pending_input(&tx, &session)?;
                let unread: bool = tx.value(
                    "SELECT EXISTS(SELECT 1 FROM inbox_items WHERE address IN (SELECT value FROM json_each(?)) AND read_at='')",
                    [&address_json],
                )?;
                if !unread {
                    acknowledge_read(&tx, &session, &addresses)?;
                } else if notified {
                    let opened = opened.map(|to| to.to_string()).unwrap_or_default();
                    let changed = tx.exec(
                        "UPDATE inbox_items SET attempts=attempts+CASE WHEN attempts<? AND (address<>? OR attempts=0) THEN 1 ELSE 0 END,attempted_at=?,notified_at=CASE WHEN notified_at='' THEN ? ELSE notified_at END WHERE address IN (SELECT value FROM json_each(?)) AND read_at=''",
                        params![MAX_ATTEMPTS as i64, opened, stamp, stamp, address_json],
                    )?;
                    if changed > 0 {
                        ring_doorbell(&tx, &session, &stamp)?;
                    }
                }
                files.append_home_facts(&facts(&stamp))?;
                tx.commit()?;
                Ok(stamp)
            })
            .await
    }

    /// Takes back a ring that did not reach the session.
    pub async fn return_inbox_ring(
        &self,
        session: &SessionID,
        addresses: Vec<Address>,
        typed: Vec<String>,
        notified: bool,
        stamp: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        let (session, stamp) = (session.to_string(), stamp.to_string());
        self.0
            .locked(move |files| {
                let address_json = address_json(&addresses);
                let tx = files.begin()?;
                for id in &typed {
                    tx.exec(
                        "UPDATE inbox_items SET read_at='',read_by='',held=0,notified_at=CASE WHEN notified_at=? THEN '' ELSE notified_at END WHERE id=? AND address IN (SELECT value FROM json_each(?)) AND read_at=?",
                        params![stamp, id, address_json, stamp],
                    )
                    .doing(|| format!("return typed inbox item {id}"))?;
                }
                if notified {
                    tx.exec(
                        "UPDATE inbox_items SET attempts=MAX(attempts-1,0),attempted_at='',notified_at=CASE WHEN notified_at=? THEN '' ELSE notified_at END WHERE address IN (SELECT value FROM json_each(?)) AND read_at='' AND attempted_at=?",
                        params![stamp, address_json, stamp],
                    )?;
                    tx.exec(
                        "UPDATE inbox_doorbells SET rung_at='' WHERE session_id=? AND rung_at=?",
                        [&session, &stamp],
                    )?;
                    tx.exec(
                        "DELETE FROM inbox_doorbells WHERE session_id=? AND rung_at='' AND pending_input=''",
                        [&session],
                    )?;
                }
                files.append_home_facts(&facts)?;
                Ok(tx.commit()?)
            })
            .await
    }

    pub async fn unread_inbox_addresses(&self) -> Result<Vec<Address>> {
        self.addresses("SELECT DISTINCT address FROM inbox_items WHERE read_at='' ORDER BY address")
            .await
    }

    pub async fn pending_seed_inbox_addresses(&self) -> Result<Vec<Address>> {
        self.addresses("SELECT address FROM inbox_items WHERE address >= 'seed:' AND address < 'seed;' AND read_at=''
		UNION SELECT address FROM inbox_delivery WHERE address >= 'seed:' AND address < 'seed;' AND outstanding_at<>'' ORDER BY address")
            .await
    }

    async fn addresses(&self, query: &'static str) -> Result<Vec<Address>> {
        self.0
            .read(move |files| {
                let texts: Vec<String> = files.home().column(query, [])?;
                texts.iter().map(|text| address_of(text)).collect()
            })
            .await
    }

    /// The item, and whether this read is the first.
    pub async fn read_inbox_item(
        &self,
        id: &str,
        read_by: &str,
        addresses: Vec<Address>,
        at: SystemTime,
        facts: impl FnOnce(&InboxItem) -> Vec<Event> + Send + 'static,
    ) -> Result<(InboxItem, bool)> {
        let (id, read_by) = (id.to_string(), read_by.to_string());
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let found = inbox_item_by_id(&tx, &id)?;
                let Some(mut item) = found.filter(|item| addresses.contains(&item.item.to)) else {
                    return Err(StoreError::new(format!(
                        "item {id} does not belong to this inbox"
                    )));
                };
                let read_now = item.read_at.is_empty();
                if read_now {
                    let stamp = golang::sortable(at);
                    tx.exec(
                        "UPDATE inbox_items SET notified_at=CASE WHEN notified_at='' THEN ? ELSE notified_at END,read_at=?,read_by=? WHERE id=?",
                        params![stamp, stamp, read_by, id],
                    )?;
                    if item.notified_at.is_empty() {
                        item.notified_at.clone_from(&stamp);
                    }
                    item.read_at = stamp;
                    item.read_by.clone_from(&read_by);
                    acknowledge_read(&tx, &read_by, std::slice::from_ref(&item.item.to))?;
                    files.append_home_facts(&facts(&item))?;
                }
                tx.commit()?;
                Ok((item, read_now))
            })
            .await
    }
}
