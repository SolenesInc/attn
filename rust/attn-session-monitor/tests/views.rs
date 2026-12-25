//! The views that machines of both builds send each other, against what Go prints (`internal/rustvalues`).

use std::collections::BTreeMap;

use attn_rt::golang;
use attn_session_monitor::View;
use serde_json::Value;

const VIEWS: &str = include_str!("../testdata/views.json");

#[test]
fn a_view_is_the_same_json_as_in_go() {
    let printed: BTreeMap<String, Value> = serde_json::from_str(VIEWS).unwrap();
    let views: BTreeMap<String, View> = serde_json::from_str(VIEWS).unwrap();
    let written: Value = serde_json::from_str(&golang::json(&views).unwrap()).unwrap();

    assert_eq!(written["full"], printed["full"]);

    let empty: View = serde_json::from_value(written["empty"].clone()).unwrap();
    assert!(empty.epoch.is_empty() && empty.exit.is_none() && empty.last_seen.is_none());
}

#[test]
fn a_view_of_a_cause_that_this_build_does_not_know_is_still_read() {
    let mut views: BTreeMap<String, Value> = serde_json::from_str(VIEWS).unwrap();
    let mut view = views.remove("full").unwrap();
    view["State"]["V"]["Cause"] = "newer".into();

    let read: View = serde_json::from_value(view).unwrap();

    assert_eq!((read.state.cause, read.revision), ("", 7));
}
