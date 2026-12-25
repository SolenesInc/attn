//! What Go printed in internal/daemon/machine_commands_values_test.go.

use std::collections::BTreeMap;

use attn_protocol::CopyRow;
use attn_rt::gojson;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::app_relay::Credentials;
use super::forward::ForwardRequest;
use super::outpost_recovery::Report;
use super::reverse_bridge::Header;

fn reread<T: DeserializeOwned + Serialize>(text: &str) -> Value {
    let read: T = gojson::parse(text.as_bytes()).unwrap();
    serde_json::to_value(read).unwrap()
}

#[test]
fn a_machine_of_the_go_build_and_this_one_read_each_others_messages() {
    const PRINTED: &str = include_str!("../../testdata/machine_messages.json");
    let printed: BTreeMap<String, [Value; 2]> = serde_json::from_str(PRINTED).unwrap();
    for (name, values) in printed {
        let again = match name.as_str() {
            "app relay" => reread::<Credentials>,
            "forward" => reread::<ForwardRequest>,
            "recover" => reread::<Report>,
            "reverse" => reread::<Header>,
            "copy" => reread::<Vec<CopyRow>>,
            _ => panic!("nothing here reads {name}"),
        };
        for (i, go) in values.iter().enumerate() {
            let rust = again(&go.to_string());
            match i {
                0 => assert_eq!(rust, again(&rust.to_string()), "{name}, empty"),
                _ => assert_eq!(&rust, go, "{name}"),
            }
        }
    }
}
