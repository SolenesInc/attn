use attn_client::{Row, RowKind};
use serde_json::Value;

use super::failure::ends_on_card;

/// Whether `row` ends on the card of an agent that did not start.
pub(super) fn did_not_start(row: &Row) -> bool {
    ends_on_card(row) && row.value().get("notStarted").and_then(Value::as_bool) == Some(true)
}

pub(super) fn continued(row: &Row) -> bool {
    row.kind() == Some(RowKind::Notice)
        && row.value().get("event").and_then(Value::as_str) == Some("continued")
}
