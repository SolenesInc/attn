//! The cases of one module data tree that the home and the app both apply changes to, as Go printed them.

use std::collections::BTreeMap;

use attn_tile::store::{Change, Store};
use rune_luau::Data;
use serde_json::Value;

const CASES: &str = include_str!("../../../../internal/modules/testdata/tree_apply.json");

fn data_of(value: &Value) -> Data {
    match value {
        Value::Null => Data::Nil,
        Value::Bool(b) => Data::Bool(*b),
        Value::Number(n) => match n.as_i64() {
            Some(i) => Data::Integer(i),
            None => Data::Number(n.as_f64().unwrap_or_default()),
        },
        Value::String(s) => Data::String(s.clone()),
        Value::Array(items) => Data::List(items.iter().map(data_of).collect()),
        Value::Object(fields) => Data::Map(
            fields
                .iter()
                .map(|(k, v)| (k.clone(), data_of(v)))
                .collect::<BTreeMap<_, _>>(),
        ),
    }
}

fn parsed(text: &Value) -> Value {
    serde_json::from_str(text.as_str().expect("JSON text")).expect("JSON")
}

/// Where the app answers otherwise than the home: it holds a number as an integer or a double, and the home as written.
const THE_APP_ANSWERS_OTHERWISE: &[&str] = &[
    "one number written two ways",
    "an exponent and a fraction",
    "integers past 64 bits",
];

#[test]
fn the_app_applies_changes_as_the_home_does() {
    let cases: Value = serde_json::from_str(CASES).expect("the cases");
    let mut otherwise = Vec::new();
    for case in cases.as_array().expect("a list") {
        let name = case["name"].as_str().expect("a name");
        let mut store = Store::default();
        for change in case["changes"].as_array().expect("changes") {
            let path: Vec<String> = serde_json::from_value(change["path"].clone()).expect("a path");
            let value = change.get("value").map(|value| data_of(&parsed(value)));
            let put = Change {
                path,
                value,
                withheld: false,
            };
            let moved = !store.apply([put]).paths.is_empty();
            let after = parsed(&change["after"]).get("cards").map(data_of);
            if (moved, store.get(&["cards"])) != (change["moved"] == true, after.as_ref()) {
                otherwise.push(name);
                break;
            }
        }
    }
    assert_eq!(otherwise, THE_APP_ANSWERS_OTHERWISE);
}
