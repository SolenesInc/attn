//! The cases of one module data tree that the home applies changes to, as Go printed them, against the client's copy.

use attn_client::ModuleData;
use serde_json::Value;

const CASES: &str = include_str!("../../../../internal/modules/testdata/tree_apply.json");

fn parsed(text: &Value) -> Value {
    serde_json::from_str(text.as_str().expect("JSON text")).expect("JSON")
}

#[test]
fn the_client_holds_what_the_home_holds() {
    let cases: Value = serde_json::from_str(CASES).expect("the cases");
    for case in cases.as_array().expect("a list") {
        let mut held = ModuleData::default();
        for change in case["changes"].as_array().expect("changes") {
            let path: Vec<String> = serde_json::from_value(change["path"].clone()).expect("a path");
            held.change(&path, change.get("value").map(parsed));
            let home = ModuleData::of(parsed(&change["after"]));
            assert_eq!(held, home, "{}", case["name"]);
        }
    }
}
