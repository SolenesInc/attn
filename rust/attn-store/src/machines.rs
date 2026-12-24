use attn_rt::golang::quote;

use crate::error::{Result, StoreError};
use crate::store::Shared;

pub const TRANSPORT_REVERSE: &str = "reverse";

/// Go's outpostWriteResult.
pub(crate) fn outpost_write_result(id: &str, changed: rusqlite::Result<usize>) -> Result<()> {
    match changed? {
        0 => Err(StoreError::new(format!(
            "outpost {} does not exist",
            quote(id)
        ))),
        _ => Ok(()),
    }
}

impl Shared {
    /// Go's StoredHost: a session that names no machine runs on this one.
    pub(crate) fn stored_host(&self, host: Option<&str>) -> String {
        match host {
            None | Some("") => self.machine_id.clone(),
            Some(host) => host.into(),
        }
    }
}
