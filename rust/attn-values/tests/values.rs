//! What a field gives for what a person types, and why it refuses it. The phone reads the same cases.
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use attn_values::{Bound, Options, Value};

fn cases(list: &str) -> Vec<serde_json::Value> {
    let all: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/values.json")).unwrap();
    all[list].as_array().unwrap().clone()
}

fn bound(value: &serde_json::Value) -> Option<Bound<'_>> {
    match value.as_str() {
        Some(text) => Some(Bound::Text(text)),
        None => value.as_f64().map(Bound::Number),
    }
}

fn options(case: &serde_json::Value) -> Options<'_> {
    Options {
        of: case["type"].as_str(),
        required: case["required"] == true,
        min: bound(&case["min"]),
        max: bound(&case["max"]),
        value: case["value"].as_str(),
    }
}

#[test]
fn a_typed_value_is_read_as_its_type_or_refused_with_the_reason() {
    for case in cases("reads") {
        let wanted = options(&case).wanted().unwrap();
        let read = match wanted.read(case["typed"].as_str().unwrap()) {
            Ok(Value::Empty) => serde_json::json!({ "gives": "" }),
            Ok(Value::Text(text)) => serde_json::json!({ "gives": text }),
            Ok(Value::Number(number)) => serde_json::json!({ "gives": number }),
            Err(misfit) => serde_json::json!({ "refuses": wanted.why(misfit) }),
        };
        match case["gives"].as_f64() {
            Some(number) => assert_eq!(read["gives"].as_f64(), Some(number), "{case}"),
            None => {
                assert_eq!(read["gives"], case["gives"], "{case}");
                assert_eq!(read["refuses"], case["refuses"], "{case}");
            }
        }
    }
}

#[test]
fn a_field_that_makes_no_sense_is_refused_by_the_name_of_the_wrong_option() {
    for case in cases("wrong") {
        let refused = options(&case).wanted().unwrap_err();
        assert_eq!(refused, case["says"].as_str().unwrap(), "{case}");
    }
}
