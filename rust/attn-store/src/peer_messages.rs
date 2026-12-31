use std::time::SystemTime;

use attn_foundation::who::{Actor, Address};
use attn_garden::inbox::{Item, Message, PEER_MESSAGE, PeerGuardCounts, PeerRecord};
use attn_protocol::{PeerTurn, SessionID};
use attn_rt::golang;
use rusqlite::{Connection, params};

use crate::asks::no_time;
use crate::error::{Doing, Kind, Result, StoreError};
use crate::inbox::{acknowledge_read, address_json, items_json, put_inbox};
use crate::sql::{Row, Sql};
use crate::store::Store;

const RFC3339_NANO_LAYOUT: &str = "2006-01-02T15:04:05.999999999Z07:00";

fn not_found() -> StoreError {
    StoreError::of(Kind::PeerMessageNotFound, "peer message not found")
}

fn not_notified() -> StoreError {
    StoreError::of(
        Kind::PeerMessageNotNotified,
        "peer message has not been notified",
    )
}

fn scan_record(row: &Row) -> Result<PeerRecord> {
    let id: String = row.get(0)?;
    let sender: String = row.get(1)?;
    let sender = match sender.as_str() {
        "" => None,
        sender => Some(Actor::parse(sender).map_err(|err| {
            StoreError::new(format!(
                "sql: Scan error on column index 1, name \"sender\": {err}"
            ))
        })?),
    };
    let message = Message {
        id,
        sender,
        body: row.get(2)?,
        created_at: row.get(3)?,
        turn: attn_protocol::PeerTurn::from_wire(row.get::<String>(4)?),
        as_user: row.get(5)?,
    };
    let delivered_as = attn_protocol::PeerTurn::from_wire(row.get::<String>(6)?);
    let turn_lapse = row.get(7)?;
    let address: String = row.get(8)?;
    let (notified_at, read_at) = (row.get(9)?, row.get(10)?);
    let (read_by, held) = (row.scalar(11)?, row.get(12)?);
    Ok(PeerRecord {
        to: Address::parse(&address).map_err(StoreError::new)?,
        message,
        read_by,
        notified_at,
        read_at,
        delivered_as,
        turn_lapse,
        held,
    })
}

fn record_of(conn: &Connection, id: &str) -> Result<PeerRecord> {
    let read = || {
        let mut statement = conn.prepare_cached(
            "
		SELECT p.id, p.sender, p.body, p.created_at, p.turn, p.as_user, p.delivered_as, p.turn_lapse,
		       i.address, i.notified_at, i.read_at, i.read_by, i.held
		FROM peer_messages p
		JOIN inbox_items i ON i.kind = ? AND i.source_id = p.id
		WHERE p.id = ?
	",
        )?;
        let mut rows = statement.query([PEER_MESSAGE, id])?;
        let found = rows.next()?.map(|row| scan_record(&Row::of(row)));
        found.transpose()
    };
    read().doing(|| "read peer message")?.ok_or_else(not_found)
}

pub(crate) fn deliver_peer_as(conn: &Connection, items: &[String], turn: &PeerTurn) -> Result<()> {
    conn.exec(
        "UPDATE peer_messages SET delivered_as=? WHERE id IN (SELECT source_id FROM inbox_items WHERE kind=? AND id IN (SELECT value FROM json_each(?)))",
        [turn.as_str(), PEER_MESSAGE, &items_json(items)],
    )?;
    Ok(())
}

impl Store {
    pub async fn peer_message_record(&self, id: &str) -> Result<PeerRecord> {
        let id = id.to_string();
        self.0.read(move |files| record_of(files.home(), &id)).await
    }

    /// The message, and whether this read is the first.
    pub async fn read_peer_message(
        &self,
        id: &str,
        read_by: &SessionID,
        addresses: Vec<Address>,
        at: SystemTime,
    ) -> Result<(PeerRecord, bool)> {
        let (id, read_by) = (id.to_string(), read_by.to_string());
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let mut record = record_of(&tx, &id)?;
                if !addresses.contains(&record.to) {
                    return Err(not_found());
                }
                if record.notified_at.is_empty() {
                    return Err(not_notified());
                }
                if !record.read_at.is_empty() {
                    tx.commit()?;
                    return Ok((record, false));
                }
                let stamp = golang::sortable(at);
                let changed = tx
                    .exec(
                        "
		UPDATE inbox_items SET read_at = ?, read_by = ?
		WHERE id = ? AND kind = ? AND notified_at != '' AND read_at = ''
	",
                        params![stamp, read_by, id, PEER_MESSAGE],
                    )
                    .doing(|| "read peer message")?;
                if changed == 0 {
                    return Err(not_notified());
                }
                acknowledge_read(&tx, &read_by, std::slice::from_ref(&record.to))?;
                record.read_at = stamp;
                record.read_by = attn_protocol::SessionID::new(read_by);
                tx.commit()?;
                Ok((record, true))
            })
            .await
    }

    pub async fn peer_message_guard_counts(
        &self,
        sender: &Actor,
        to: &Address,
        body: &str,
        dedupe_since: SystemTime,
        rate_since: SystemTime,
    ) -> Result<PeerGuardCounts> {
        let (sender, recipient) = (sender.clone(), to.to_string());
        let body = body.to_string();
        self.0
            .read(move |files| {
                let counts = files.home().one(
                    "
		SELECT
			EXISTS (
				SELECT 1 FROM peer_messages p
				JOIN inbox_items i ON i.kind = ? AND i.source_id = p.id
				WHERE p.sender = ? AND i.address = ?
					AND p.body = ? AND p.created_at >= ?
			),
			(
				SELECT COUNT(*) FROM peer_messages p
				JOIN inbox_items i ON i.kind = ? AND i.source_id = p.id
				WHERE p.sender = ? AND i.address = ? AND p.created_at >= ?
			),
			(
				SELECT COUNT(*) FROM inbox_items
				WHERE address = ? AND kind = ? AND read_at = ''
			)
	",
                    params![
                        PEER_MESSAGE,
                        sender,
                        recipient,
                        body,
                        golang::sortable(dedupe_since),
                        PEER_MESSAGE,
                        sender,
                        recipient,
                        golang::sortable(rate_since),
                        recipient,
                        PEER_MESSAGE,
                    ],
                    |row| {
                        Ok(PeerGuardCounts {
                            duplicate_from_sender: row.get(0)?,
                            from_sender_in_window: row.get::<i64>(1)? as usize,
                            unread_for_recipient: row.get::<i64>(2)? as usize,
                        })
                    },
                );
                counts.doing(|| "read peer message guard counts")
            })
            .await
    }

    pub async fn put_peer_message(&self, message: Message, to: &Address) -> Result<()> {
        let to = to.clone();
        self.0
            .locked(move |files| {
                let created_at = &message.created_at;
                let at = golang::parse_rfc3339(created_at)
                    .ok_or_else(|| no_time(created_at, RFC3339_NANO_LAYOUT))?;
                let tx = files.begin()?;
                let sender = message.sender.as_ref().ok_or_else(|| {
                    StoreError::new(
                        "sql: converting argument $2 type: who: an empty value is never stored",
                    )
                })?;
                tx.exec(
                    "INSERT INTO peer_messages(id,sender,body,created_at,turn,as_user) VALUES(?,?,?,?,?,?)",
                    params![message.id, sender, message.body, golang::sortable(at), message.turn.as_str(), message.as_user],
                )?;
                let item = Item {
                    id: message.id.clone(),
                    to,
                    kind: PEER_MESSAGE.into(),
                    source: message.id.clone(),
                    text: String::new(),
                    hint: String::new(),
                    key: String::new(),
                    notice: None,
                };
                put_inbox(&tx, &item, at)?;
                Ok(tx.commit()?)
            })
            .await
    }

    pub async fn drop_peer_turn(&self, items: Vec<String>, lapse: &str) -> Result<()> {
        let lapse = lapse.to_string();
        self.0
            .locked(move |files| {
                files.home().exec(
                    "UPDATE peer_messages SET turn='', turn_lapse=?, delivered_as='' WHERE id IN (SELECT source_id FROM inbox_items WHERE kind=? AND id IN (SELECT value FROM json_each(?)))",
                    [&lapse, PEER_MESSAGE, &items_json(&items)],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn deliver_peer_as(&self, items: Vec<String>, turn: &PeerTurn) -> Result<()> {
        let turn = turn.clone();
        self.0
            .locked(move |files| deliver_peer_as(files.home(), &items, &turn))
            .await
    }

    pub async fn place_held_ring(
        &self,
        addresses: Vec<Address>,
        items: Vec<String>,
        stamp: &str,
        taken_as: Option<PeerTurn>,
    ) -> Result<()> {
        let stamp = stamp.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                if let Some(turn) = &taken_as {
                    deliver_peer_as(&tx, &items, turn)?;
                }
                tx.exec(
                    "UPDATE inbox_items SET held=0 WHERE address IN (SELECT value FROM json_each(?)) AND read_at=? AND id IN (SELECT value FROM json_each(?))",
                    [&address_json(&addresses), &stamp, &items_json(&items)],
                )?;
                Ok(tx.commit()?)
            })
            .await
    }
}
