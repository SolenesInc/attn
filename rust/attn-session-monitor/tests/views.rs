//! The views that machines of both builds send each other, against recorded ones.

use std::collections::BTreeMap;

use attn_rt::golang;
use attn_session_monitor::View;
use serde_json::Value;

const VIEWS: &str = include_str!("../testdata/views.json");

#[test]
fn a_view_round_trips_without_go_wrappers() {
    let printed: BTreeMap<String, Value> = serde_json::from_str(VIEWS).unwrap();
    let views: BTreeMap<String, View> = serde_json::from_str(VIEWS).unwrap();
    let written: Value = serde_json::from_str(&golang::json(&views).unwrap()).unwrap();

    assert_eq!(written["full"], printed["full"]);
    assert_eq!(written["empty"], printed["empty"]);

    let empty: View = serde_json::from_value(written["empty"].clone()).unwrap();
    assert!(
        empty.record.core.epoch.is_empty()
            && empty.record.exit.is_none()
            && empty.record.core.last_seen.is_none()
    );
}

#[test]
fn a_view_of_a_cause_that_this_build_does_not_know_is_still_read() {
    let mut views: BTreeMap<String, Value> = serde_json::from_str(VIEWS).unwrap();
    let mut view = views.remove("full").unwrap();
    view["state_cause"] = "newer".into();

    let read: View = serde_json::from_value(view).unwrap();

    assert_eq!((read.state_cause, read.record.core.revision), ("", 7));
}
