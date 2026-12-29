//! What a screen reads of the profile's garden with `read.seeds`. The host looks for each ask that the
//! last render made, and puts what it found into the module data at [`SeedsAsk::path`].

use std::cell::{Cell, RefCell};

use rune_luau::mlua::{self, Table, Value};

use crate::store::Path;

/// The most seeds one ask can have.
const MOST: i64 = 200;
const DEFAULT: i64 = 50;
const FIELDS: [&str; 6] = ["search", "closed", "worker_of", "ids", "first", "after"];

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SeedsAsk {
    /// The words that each seed must hold, one space between them.
    pub search: String,
    pub closed: Option<bool>,
    pub worker_of: Option<String>,
    pub ids: Option<Vec<String>>,
    pub first: i64,
    /// The id of the seed that the ones to read come after.
    pub after: Option<String>,
}

impl SeedsAsk {
    pub(crate) fn of(ask: Option<Table>) -> mlua::Result<SeedsAsk> {
        let wrong = |why: String| mlua::Error::runtime(format!("read.seeds: {why}"));
        let ask = ask.ok_or_else(|| wrong("pass a table, such as { closed = true }".into()))?;
        for pair in ask.pairs::<Value, Value>() {
            let (name, _) = pair?;
            let known = name.as_string().and_then(|name| name.to_str().ok());
            if !known.is_some_and(|name| FIELDS.contains(&&*name)) {
                let name = name.to_string()?;
                return Err(wrong(format!(
                    "unknown field \"{name}\". Use only search, closed, worker_of, ids, first, or after"
                )));
            }
        }
        let text = |name: &str| match ask.raw_get::<Value>(name)? {
            Value::Nil => Ok(None),
            Value::String(text) => Ok(Some(text.to_str()?.to_owned())),
            _ => Err(wrong(format!("{name} is not text"))),
        };
        let closed = match ask.raw_get::<Value>("closed")? {
            Value::Nil => None,
            Value::Boolean(closed) => Some(closed),
            _ => return Err(wrong("closed is not true or false".into())),
        };
        let ids = match ask.raw_get::<Value>("ids")? {
            Value::Nil => None,
            Value::Table(ids) => {
                let ids: mlua::Result<Vec<String>> = ids.sequence_values().collect();
                Some(ids.map_err(|_| wrong("ids is not a list of text".into()))?)
            }
            _ => return Err(wrong("ids is not a list of text".into())),
        };
        let first = match ask.raw_get::<Value>("first")? {
            Value::Nil => DEFAULT,
            Value::Integer(first) => first,
            Value::Number(first) if first.fract() == 0.0 => first as i64,
            _ => return Err(wrong("first is not a whole number".into())),
        };
        if !(1..=MOST).contains(&first) {
            return Err(wrong(format!(
                "first must be from 1 to {MOST}, got {first}"
            )));
        }
        let search = text("search")?.unwrap_or_default();
        Ok(SeedsAsk {
            search: search.split_whitespace().collect::<Vec<_>>().join(" "),
            closed,
            worker_of: text("worker_of")?,
            ids,
            first,
            after: text("after")?,
        })
    }

    /// The part that names the ask in the module data.
    pub fn key(&self) -> String {
        format!(
            "{:?}",
            (
                &self.search,
                self.closed,
                &self.worker_of,
                &self.ids,
                self.first,
                &self.after
            )
        )
    }

    pub fn path(&self) -> Path {
        vec!["attn".into(), "found_seeds".into(), self.key()]
    }
}

/// One call of `read.seeds` in a render, by its place among the calls.
#[derive(Clone)]
struct Call {
    ask: SeedsAsk,
    /// The ask whose answer the call last gave, which stands until its own is there.
    given: Option<SeedsAsk>,
}

/// The calls of `read.seeds` in a screen's last render.
#[derive(Default)]
pub(crate) struct SeedReads {
    calls: RefCell<Vec<Call>>,
    made: Cell<usize>,
    rendering: Cell<bool>,
    asks_anew: Cell<bool>,
}

/// What a screen's last render asked of the garden, and the asks whose answers it shows.
#[derive(Clone, Debug, Default)]
pub struct SeedsWanted {
    pub asked: Vec<SeedsAsk>,
    pub given: Vec<SeedsAsk>,
}

impl SeedReads {
    pub(crate) fn rendering(&self) {
        self.made.set(0);
        self.rendering.set(true);
    }

    pub(crate) fn rendered(&self) {
        let mut calls = self.calls.borrow_mut();
        if calls.len() > self.made.get() {
            calls.truncate(self.made.get());
            self.asks_anew.set(true);
        }
        self.rendering.set(false);
    }

    /// Whether a render since the last call of this asked something else than the one before it.
    pub(crate) fn take_asks_anew(&self) -> bool {
        self.asks_anew.take()
    }

    pub(crate) fn in_a_render(&self) -> bool {
        self.rendering.get()
    }

    /// Notes the call, and says whose answer it gives.
    pub(crate) fn called(&self, ask: SeedsAsk, is_found: impl Fn(&SeedsAsk) -> bool) -> SeedsAsk {
        let at = self.made.replace(self.made.get() + 1);
        let mut calls = self.calls.borrow_mut();
        let former = calls.get(at).and_then(|call| call.given.clone());
        let found = is_found(&ask).then(|| ask.clone());
        let given = found.or(former);
        let gives = given.clone().unwrap_or_else(|| ask.clone());
        let call = Call { ask, given };
        if calls.get(at).is_none_or(|was| was.ask != call.ask) {
            self.asks_anew.set(true);
        }
        match calls.get_mut(at) {
            Some(was) => *was = call,
            None => calls.push(call),
        }
        gives
    }

    pub(crate) fn wanted(&self) -> SeedsWanted {
        let calls = self.calls.borrow();
        SeedsWanted {
            asked: calls.iter().map(|call| call.ask.clone()).collect(),
            given: calls.iter().filter_map(|call| call.given.clone()).collect(),
        }
    }
}
