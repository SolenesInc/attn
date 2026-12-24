use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Map, Value};

/// The parts of a result that a change answers with, by the name of each field. An empty one keeps the whole.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Receipt(pub BTreeMap<String, Receipt>);

pub fn receipt_of(paths: &[impl AsRef<str>]) -> Receipt {
    let mut root = Receipt::default();
    for path in paths {
        let mut node = &mut root;
        for name in path.as_ref().split('.') {
            node = node.0.entry(name.to_string()).or_default();
        }
    }
    root
}

impl Receipt {
    pub fn names(&self) -> Vec<&str> {
        self.0.keys().map(String::as_str).collect()
    }

    pub fn whole(&self) -> bool {
        self.0.is_empty()
    }

    pub fn of(&self, mut result: Value) -> Value {
        let mut pending = vec![(&mut result, self)];
        while let Some((value, receipt)) = pending.pop() {
            if receipt.whole() {
                continue;
            }
            match value {
                Value::Object(object) => {
                    let mut kept = Map::new();
                    for name in receipt.0.keys() {
                        if let Some(value) = object.remove(name) {
                            kept.insert(name.clone(), value);
                        }
                    }
                    *object = kept;
                    let inner = object.iter_mut();
                    pending.extend(inner.map(|(name, value)| (value, &receipt.0[name])));
                }
                Value::Array(items) => {
                    pending.extend(items.iter_mut().map(|item| (item, receipt)));
                }
                _ => {}
            }
        }
        result
    }
}
