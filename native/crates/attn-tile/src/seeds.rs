//! What a screen reads of the profile's garden with `read.seeds` and `read.seed`. The host looks for each
//! ask that the last render made, and puts what it found into the module data at [`GardenAsk::path`].

use std::cell::{Cell, RefCell};

use rune_luau::mlua::{self, Table, Value};

use crate::store::Path;

/// The most seeds one ask can have.
const MOST: i64 = 200;
const DEFAULT: i64 = 50;
const FIELDS: [&str; 9] = [
    "search",
    "closed",
    "worker_of",
    "bed",
    "plot",
    "tender",
    "ids",
    "first",
    "after",
];
/// The most notes the home reads of one seed at once. On 28 December 2026 two of 1,002 seeds had more: 11,009 and
/// 1,706. The newest 1,000 of the longest logs were 0.5 to 0.8 MB and took 0.3 to 0.8 s to read.
const MOST_NOTES: i64 = attn_protocol::go_values::DOC_MAX_LIMIT;
const DEFAULT_NOTES: i64 = 50;

/// What a call asks the garden for.
pub trait GardenAsk: Clone + PartialEq {
    /// Where the module data has the answer.
    fn path(&self) -> Path;

    /// Whether the answer to `former` may stand until this ask has its own.
    fn follows(&self, former: &Self) -> bool;
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SeedFilter {
    Id(String),
    None,
}

impl SeedFilter {
    pub fn split(filter: Option<&SeedFilter>) -> (Option<String>, Option<bool>) {
        match filter {
            Some(SeedFilter::Id(id)) => (Some(id.clone()), None),
            Some(SeedFilter::None) => (None, Some(true)),
            None => (None, None),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SeedsAsk {
    /// The words that each seed must hold, one space between them.
    pub search: String,
    pub closed: Option<bool>,
    pub worker_of: Option<String>,
    pub ids: Option<Vec<String>>,
    pub bed: Option<SeedFilter>,
    pub plot: Option<SeedFilter>,
    pub tender: Option<SeedFilter>,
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
                    "unknown field \"{name}\". Use only search, closed, worker_of, bed, plot, tender, ids, first, or after"
                )));
            }
        }
        let text = |name: &str| match ask.raw_get::<Value>(name)? {
            Value::Nil => Ok(None),
            Value::String(text) => Ok(Some(text.to_str()?.to_owned())),
            _ => Err(wrong(format!("{name} is not text"))),
        };
        let filter = |name: &str| match ask.raw_get::<Value>(name)? {
            Value::Nil => Ok(None),
            Value::Boolean(false) => Ok(Some(SeedFilter::None)),
            Value::String(text) => {
                let text = text.to_str()?;
                if text.trim().is_empty() {
                    return Err(wrong(format!("{name} is empty. Pass an id or false")));
                }
                Ok(Some(SeedFilter::Id(text.to_owned())))
            }
            _ => Err(wrong(format!("{name} is not an id or false"))),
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
            bed: filter("bed")?,
            plot: filter("plot")?,
            tender: filter("tender")?,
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
                &self.bed,
                &self.plot,
                &self.tender,
                self.first,
                &self.after
            )
        )
    }
}

impl GardenAsk for SeedsAsk {
    fn path(&self) -> Path {
        vec!["attn".into(), "found_seeds".into(), self.key()]
    }

    fn follows(&self, _: &SeedsAsk) -> bool {
        true
    }
}

/// One whole seed, with as many of its newest notes as `notes` says.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SeedAsk {
    pub id: String,
    pub notes: i64,
}

impl SeedAsk {
    pub(crate) fn of(id: Value, ask: Option<Table>) -> mlua::Result<SeedAsk> {
        let wrong = |why: String| mlua::Error::runtime(format!("read.seed: {why}"));
        let Value::String(id) = id else {
            return Err(wrong("pass the seed's id first".into()));
        };
        let mut notes = DEFAULT_NOTES;
        for pair in ask.iter().flat_map(Table::pairs::<Value, Value>) {
            let (name, value) = pair?;
            if name.as_string().is_none_or(|name| name != "notes") {
                let name = name.to_string()?;
                return Err(wrong(format!("unknown field \"{name}\". Use only notes")));
            }
            notes = match value {
                Value::Integer(notes) => notes,
                Value::Number(notes) if notes.fract() == 0.0 => notes as i64,
                _ => return Err(wrong("notes is not a whole number".into())),
            };
        }
        if !(0..=MOST_NOTES).contains(&notes) {
            return Err(wrong(format!(
                "notes must be from 0 to {MOST_NOTES}, got {notes}"
            )));
        }
        Ok(SeedAsk {
            id: id.to_str()?.to_owned(),
            notes,
        })
    }

    /// The part that names the ask in the module data.
    pub fn key(&self) -> String {
        format!("{} {}", self.notes, self.id)
    }
}

impl GardenAsk for SeedAsk {
    fn path(&self) -> Path {
        vec!["attn".into(), "whole_seeds".into(), self.key()]
    }

    fn follows(&self, former: &SeedAsk) -> bool {
        self.id == former.id
    }
}

/// One call of a read in a render, by its place among the calls of that read.
#[derive(Clone)]
struct Call<A> {
    ask: A,
    /// The ask whose answer the call last gave, which stands until its own is there.
    given: Option<A>,
}

/// The calls of one read of the garden in a screen's last render.
pub(crate) struct SeedReads<A> {
    calls: RefCell<Vec<Call<A>>>,
    made: Cell<usize>,
    rendering: Cell<bool>,
    asks_anew: Cell<bool>,
}

impl<A> Default for SeedReads<A> {
    fn default() -> Self {
        SeedReads {
            calls: RefCell::default(),
            made: Cell::default(),
            rendering: Cell::default(),
            asks_anew: Cell::default(),
        }
    }
}

/// What a screen's last render asked of the garden, and the asks whose answers it shows.
#[derive(Clone, Debug)]
pub struct Wanted<A> {
    pub asked: Vec<A>,
    pub given: Vec<A>,
}

impl<A: GardenAsk> SeedReads<A> {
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
    pub(crate) fn called(&self, ask: A, is_found: impl Fn(&A) -> bool) -> A {
        let at = self.made.replace(self.made.get() + 1);
        let mut calls = self.calls.borrow_mut();
        let former = calls.get(at).and_then(|call| call.given.clone());
        let former = former.filter(|former| ask.follows(former));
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

    pub(crate) fn wanted(&self) -> Wanted<A> {
        let calls = self.calls.borrow();
        Wanted {
            asked: calls.iter().map(|call| call.ask.clone()).collect(),
            given: calls.iter().filter_map(|call| call.given.clone()).collect(),
        }
    }
}
