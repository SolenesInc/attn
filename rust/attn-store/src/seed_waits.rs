use std::time::SystemTime;

use attn_foundation::who::{Address, Party};
use attn_garden::garden::{Moment, WAIT_END_NEW_TENDER, WAIT_WAKE_KEY, WaitEnd};
use attn_garden::inbox::NOTICE;
use attn_rt::golang;
use rusqlite::{Connection, params};

use crate::error::Result;
use crate::inbox::{InboxKey, withdraw_inbox};
use crate::sql::Sql;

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
