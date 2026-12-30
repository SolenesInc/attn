use attn_markdown::json::{Map, Value};
use attn_markdown::nested::deep;
use attn_rt::golang::filepath;

pub const ATTN_TAG: &str = "attn";
pub const PATH_FIELD: &str = "path";
pub const MACHINE_FIELD: &str = "machine";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AttnKind {
    File,
    Folder,
}

impl AttnKind {
    pub fn text(self) -> &'static str {
        match self {
            AttnKind::File => "file",
            AttnKind::Folder => "folder",
        }
    }

    pub fn named(word: &str) -> Option<AttnKind> {
        match word {
            "file" => Some(AttnKind::File),
            "folder" => Some(AttnKind::Folder),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocatedValue {
    pub kind: AttnKind,
    pub path: String,
    pub machine: String,
}

impl LocatedValue {
    pub fn new(kind: AttnKind, path: &str, machine: &str) -> LocatedValue {
        LocatedValue {
            kind,
            path: filepath::clean(path),
            machine: machine.to_owned(),
        }
    }

    pub fn to_value(&self) -> Value {
        let mut fields = Map::new();
        fields.insert(ATTN_TAG.into(), Value::String(self.kind.text().into()));
        if !self.machine.is_empty() {
            fields.insert(MACHINE_FIELD.into(), Value::String(self.machine.clone()));
        }
        fields.insert(PATH_FIELD.into(), Value::String(self.path.clone()));
        Value::Object(fields)
    }

    pub fn to_serde_value(&self) -> serde_json::Value {
        let mut fields = serde_json::Map::new();
        fields.insert(
            ATTN_TAG.into(),
            serde_json::Value::String(self.kind.text().into()),
        );
        if !self.machine.is_empty() {
            fields.insert(
                MACHINE_FIELD.into(),
                serde_json::Value::String(self.machine.clone()),
            );
        }
        fields.insert(
            PATH_FIELD.into(),
            serde_json::Value::String(self.path.clone()),
        );
        serde_json::Value::Object(fields)
    }

    pub fn is_resolved(&self) -> bool {
        !self.machine.is_empty() && filepath::is_abs(&self.path)
    }
}

pub fn read_tagged(value: &Value) -> Option<LocatedValue> {
    let Value::Object(fields) = value else {
        return None;
    };
    let mut kind = None;
    let mut path = None;
    let mut machine = "";
    for (key, field) in fields.iter() {
        match (key.as_str(), field) {
            (ATTN_TAG, Value::String(text)) => kind = AttnKind::named(text),
            (PATH_FIELD, Value::String(text)) if filepath::is_abs(text) => {
                path = Some(text.as_str())
            }
            (MACHINE_FIELD, Value::String(text)) => machine = text.as_str(),
            _ => return None,
        }
    }
    Some(LocatedValue {
        kind: kind?,
        path: filepath::clean(path?),
        machine: machine.to_owned(),
    })
}

pub fn read_resolved_tagged(value: &Value) -> Option<LocatedValue> {
    read_tagged(value).filter(LocatedValue::is_resolved)
}

pub fn read_tagged_json(value: &serde_json::Value) -> Option<LocatedValue> {
    let serde_json::Value::Object(fields) = value else {
        return None;
    };
    let mut kind = None;
    let mut path = None;
    let mut machine = "";
    for (key, field) in fields.iter() {
        match (key.as_str(), field) {
            (ATTN_TAG, serde_json::Value::String(text)) => kind = AttnKind::named(text),
            (PATH_FIELD, serde_json::Value::String(text)) if filepath::is_abs(text) => {
                path = Some(text.as_str())
            }
            (MACHINE_FIELD, serde_json::Value::String(text)) => machine = text.as_str(),
            _ => return None,
        }
    }
    Some(LocatedValue {
        kind: kind?,
        path: filepath::clean(path?),
        machine: machine.to_owned(),
    })
}

pub fn stamp_untyped(value: &mut Value, machine: &str) -> bool {
    if machine.is_empty() {
        return false;
    }
    deep(|| match value {
        Value::Array(items) => {
            let mut changed = false;
            for item in items.iter_mut() {
                changed |= stamp_untyped(item, machine);
            }
            changed
        }
        Value::Object(fields) => {
            if let Some(tagged) = read_tagged(&Value::Object(fields.clone())) {
                if tagged.machine.is_empty() {
                    let stamped = LocatedValue::new(tagged.kind, &tagged.path, machine);
                    *value = stamped.to_value();
                    return true;
                }
                return false;
            }
            let mut changed = false;
            for item in fields.values_mut() {
                changed |= stamp_untyped(item, machine);
            }
            changed
        }
        _ => false,
    })
}

pub fn located_values(at: &str, value: &Value) -> Vec<(String, LocatedValue)> {
    let mut out = Vec::new();
    collect_located(at, value, &mut out);
    out
}

fn collect_located(at: &str, value: &Value, out: &mut Vec<(String, LocatedValue)>) {
    deep(|| match value {
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                collect_located(&format!("{at}[{i}]"), item, out);
            }
        }
        Value::Object(fields) => {
            if let Some(tagged) = read_resolved_tagged(value) {
                out.push((at.to_owned(), tagged));
                return;
            }
            for (key, item) in fields.iter() {
                collect_located(&format!("{at}.{key}"), item, out);
            }
        }
        _ => {}
    });
}

pub fn located_machines(value: &Value) -> Vec<String> {
    let mut machines = Vec::new();
    for (_, located) in located_values("", value) {
        if !machines.contains(&located.machine) {
            machines.push(located.machine);
        }
    }
    machines
}

pub fn rekey_located(value: &mut Value, old_machine: &str, new_machine: &str) -> bool {
    if old_machine.is_empty() || old_machine == new_machine {
        return false;
    }
    deep(|| match value {
        Value::Array(items) => {
            let mut changed = false;
            for item in items.iter_mut() {
                changed |= rekey_located(item, old_machine, new_machine);
            }
            changed
        }
        Value::Object(fields) => {
            if let Some(tagged) = read_resolved_tagged(&Value::Object(fields.clone())) {
                if tagged.machine == old_machine {
                    fields.insert(MACHINE_FIELD.into(), Value::String(new_machine.into()));
                    return true;
                }
                return false;
            }
            let mut changed = false;
            for item in fields.values_mut() {
                changed |= rekey_located(item, old_machine, new_machine);
            }
            changed
        }
        _ => false,
    })
}
