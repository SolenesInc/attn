use std::collections::BTreeMap;
use std::collections::HashMap;
use std::sync::Arc;

use attn_protocol::{ChatRequest, ChatSlashCommand};
use attn_rt::gojson::Decoded;
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};

use super::{Row, Timeline};

/// One change to a timeline, on the wire a list that starts with a letter.
#[derive(Clone, Debug)]
pub enum Op {
    Delete(Vec<Step>),
    Set(Vec<Step>, Value),
    /// Adds to the end of a text.
    Append(Vec<Step>, String),
    /// Puts rows in the place of as many as it removes from that index on.
    Splice {
        from: usize,
        removed: usize,
        rows: Vec<Row>,
    },
}

/// A step on the way to what changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Step {
    Key(String),
    Index(usize),
}

impl From<&str> for Step {
    fn from(key: &str) -> Step {
        Step::Key(key.into())
    }
}

impl Serialize for Op {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        match self {
            Op::Delete(at) => ("d", at).serialize(to),
            Op::Set(at, value) => ("s", at, Decoded(value)).serialize(to),
            Op::Append(at, text) => ("a", at, text).serialize(to),
            Op::Splice {
                from,
                removed,
                rows,
            } => ("p", ["rows"], from, removed, rows).serialize(to),
        }
    }
}

/// The changes that make the timeline before into the one after, in the order they are made.
pub fn diff(before: &Timeline, after: &Timeline) -> Vec<Op> {
    let mut ops = Vec::new();
    let (old, now) = (&before.rows[..], &after.rows[..]);
    let same = |(held, next): &(&Row, &Row)| held.id == next.id;
    let head = old.iter().zip(now).take_while(same).count();
    let rest = old[head..].iter().rev().zip(now[head..].iter().rev());
    let tail = rest.take_while(same).count();
    let (mut old_end, mut now_end) = (old.len() - tail, now.len() - tail);
    for i in 0..tail {
        change(&mut ops, old_end + i, &old[old_end + i], &now[now_end + i]);
    }
    let pairs = matched(&old[head..old_end], &now[head..now_end]);
    for (place, column) in pairs.into_iter().rev() {
        let (place, column) = (head + place, head + column);
        splice(&mut ops, place + 1..old_end, &now[column + 1..now_end]);
        change(&mut ops, place, &old[place], &now[column]);
        (old_end, now_end) = (place, column);
    }
    splice(&mut ops, head..old_end, &now[head..now_end]);
    for i in (0..head).rev() {
        change(&mut ops, i, &old[i], &now[i]);
    }
    if before.before != after.before {
        let at = vec!["before".into()];
        ops.push(match after.before {
            0 => Op::Delete(at),
            seq => Op::Set(at, seq.into()),
        });
    }
    if let (Some(held), Some(next)) = (fields(&before.state), fields(&after.state)) {
        within(&mut ops, &["state".into()], held, next);
    }
    if !Arc::ptr_eq(&before.commands, &after.commands) {
        let (held, next) = (commands(before), commands(after));
        if held != next {
            let at = vec!["state".into(), "commands".into()];
            ops.push(match after.commands.is_empty() {
                true => Op::Delete(at),
                false => Op::Set(at, next),
            });
        }
    }
    if !Arc::ptr_eq(&before.requests, &after.requests) {
        diff_requests(&mut ops, &before.requests, &after.requests);
    }
    ops
}

fn diff_requests(
    ops: &mut Vec<Op>,
    before: &BTreeMap<String, ChatRequest>,
    after: &BTreeMap<String, ChatRequest>,
) {
    if before.is_empty() && after.is_empty() {
        return;
    }
    let at = vec!["state".into(), "requests".into()];
    if before.is_empty() {
        if let Ok(value) = serde_json::to_value(after) {
            ops.push(Op::Set(at, value));
        }
        return;
    }
    if after.is_empty() {
        ops.push(Op::Delete(at));
        return;
    }
    if let (Some(held), Some(next)) = (fields(before), fields(after)) {
        within(ops, &at, held, next);
    }
}

fn commands(of: &Timeline) -> Value {
    let named = |command: &ChatSlashCommand| serde_json::to_value(command).unwrap_or_default();
    of.commands.iter().map(named).collect()
}

fn splice(ops: &mut Vec<Op>, old: std::ops::Range<usize>, now: &[Row]) {
    if !(old.is_empty() && now.is_empty()) {
        ops.push(Op::Splice {
            from: old.start,
            removed: old.len(),
            rows: now.to_vec(),
        });
    }
}

/// A row that nests too deep to be looked into is put in place whole.
fn change(ops: &mut Vec<Op>, index: usize, held: &Row, next: &Row) {
    if held.json.get() == next.json.get() {
        return;
    }
    match (decode(held), decode(next)) {
        (Some(held), Some(next)) => {
            within(ops, &["rows".into(), Step::Index(index)], held, next);
        }
        _ => splice(ops, index..index + 1, std::slice::from_ref(next)),
    }
}

/// The places of the rows that both have and that stand in the same order.
fn matched(old: &[Row], now: &[Row]) -> Vec<(usize, usize)> {
    let placed = old.iter().enumerate().map(|(place, row)| (&row.id, place));
    let places: HashMap<&String, usize> = placed.collect();
    let mut pairs = Vec::new();
    let mut next = 0;
    for (column, row) in now.iter().enumerate() {
        if let Some(&place) = places.get(&row.id)
            && place >= next
        {
            pairs.push((place, column));
            next = place + 1;
        }
    }
    pairs
}

type Fields = Map<String, Value>;

fn within(ops: &mut Vec<Op>, path: &[Step], mut before: Fields, after: Fields) {
    let at = |key: &str| [path, &[key.into()]].concat();
    for key in before.keys() {
        if !after.contains_key(key) {
            ops.push(Op::Delete(at(key)));
        }
    }
    for (key, value) in after {
        let at = at(&key);
        match (before.remove(&key), value) {
            (Some(held), value) if held == value => {}
            (Some(Value::String(held)), Value::String(text))
                if !held.is_empty() && text.starts_with(&held) =>
            {
                ops.push(Op::Append(at, text[held.len()..].into()));
            }
            (Some(Value::Object(held)), Value::Object(fields)) => within(ops, &at, held, fields),
            (_, value) => ops.push(Op::Set(at, value)),
        }
    }
}

fn decode(row: &Row) -> Option<Fields> {
    serde_json::from_str(row.json.get()).ok()
}

fn fields(value: &impl Serialize) -> Option<Fields> {
    match serde_json::to_value(value) {
        Ok(Value::Object(fields)) => Some(fields),
        _ => None,
    }
}
