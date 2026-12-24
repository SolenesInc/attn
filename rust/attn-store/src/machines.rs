use attn_rt::golang::quote;

use crate::error::{Result, StoreError};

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
