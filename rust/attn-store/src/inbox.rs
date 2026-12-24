use std::time::SystemTime;

use attn_foundation::who::Address;
use attn_garden::inbox::Item;
use attn_rt::golang;
use rusqlite::{Connection, params};

use crate::error::Result;
use crate::sql::Sql;

/// The items to one address that stand for the same thing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxKey {
    pub to: Address,
    pub kind: String,
    pub key: String,
}

/// Takes back what nobody has read.
pub(crate) fn withdraw_inbox(tx: &Connection, key: &InboxKey) -> Result<()> {
    tx.exec(
        "DELETE FROM inbox_items WHERE address=? AND kind=? AND coalesce_key=? AND read_at=''",
        params![key.to.to_string(), key.kind, key.key],
    )?;
    Ok(())
}

/// An item that is there already stays as it is. Another one replaces what nobody has read of the same key.
pub(crate) fn put_inbox(tx: &Connection, item: &Item, at: SystemTime) -> Result<()> {
    let address = item.to.to_string();
    Address::parse(&address)?;
    let exists: bool = tx.value(
        "SELECT EXISTS(SELECT 1 FROM inbox_items WHERE id=?)",
        [&item.id],
    )?;
    if exists {
        return Ok(());
    }
    if !item.key.is_empty() {
        let key = InboxKey {
            to: item.to.clone(),
            kind: item.kind.clone(),
            key: item.key.clone(),
        };
        withdraw_inbox(tx, &key)?;
    }
    let notice = item.notice.as_ref().map(golang::json).transpose()?;
    tx.exec(
        "INSERT INTO inbox_items(id,address,kind,source_id,coalesce_key,hint,text,notice,created_at) VALUES(?,?,?,?,?,?,?,?,?)",
        params![
            item.id,
            address,
            item.kind,
            item.source,
            item.key,
            item.hint,
            item.text,
            notice.unwrap_or_default(),
            golang::sortable(at)
        ],
    )?;
    Ok(())
}
