//! A module's VM as the measured cases run it: the order and row functions a script gives
//! `kept.use`, the `read` its functions get, and what each step costs.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use rune_luau::mlua::{self, Function, IntoLua, Lua, Table, Value};
use rune_luau::{Data, Script, ScriptOptions, Sources};

use crate::fences;
use crate::kept::{Kept, Path};
use crate::order::{Part, Position, Run};

const USE: &str = r#"
local current, read, register = ...
return function(lists)
	register(lists)
	return {
		render = function()
			local name, item = current()
			return lists[name].row(item, read)
		end,
	}
end
"#;

#[derive(Default)]
pub(crate) struct Reader {
    pub(crate) kept: RefCell<Kept>,
    reads: RefCell<Vec<Path>>,
    wake_at: RefCell<Option<String>>,
    now: RefCell<String>,
    now_s: Cell<i64>,
    current: RefCell<Option<(String, Path)>>,
    copied: Cell<Duration>,
    lists: RefCell<Option<Table>>,
    read: RefCell<Option<Table>>,
}

impl Reader {
    fn copy_in(&self, lua: &Lua, data: Option<&Data>) -> mlua::Result<Value> {
        let at = super::clock::now();
        let value = data.cloned().unwrap_or_default().into_lua(lua);
        self.copied.set(self.copied.get() + at.elapsed());
        value
    }

    fn item(&self, lua: &Lua, list: &str, key: &str) -> mlua::Result<Value> {
        let mut path: Path = list.split('.').map(str::to_owned).collect();
        path.push(key.to_owned());
        let value = self.copy_in(lua, self.kept.borrow().get(&path));
        self.reads.borrow_mut().push(path);
        value
    }

    fn value(&self, lua: &Lua, path: Path) -> mlua::Result<Value> {
        let value = self.copy_in(lua, self.kept.borrow().get(&path));
        self.reads.borrow_mut().push(path);
        value
    }

    fn passed(&self, at: &str) -> bool {
        if at <= self.now.borrow().as_str() {
            return true;
        }
        let mut wake = self.wake_at.borrow_mut();
        if wake.as_deref().is_none_or(|w| at < w) {
            *wake = Some(at.to_owned());
        }
        false
    }
}

/// Where the time of one step went, in milliseconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct Spent {
    pub copy: f64,
    pub order: f64,
    pub row: f64,
    pub native: f64,
}

impl std::ops::AddAssign for Spent {
    fn add_assign(&mut self, other: Spent) {
        self.copy += other.copy;
        self.order += other.order;
        self.row += other.row;
        self.native += other.native;
    }
}

pub(crate) struct Vm {
    pub(crate) script: Script,
    pub(crate) reader: Rc<Reader>,
}

impl Vm {
    pub(crate) fn new(name: &str, source: &str, now: &str) -> Vm {
        let reader = Rc::new(Reader::default());
        *reader.now.borrow_mut() = now.to_owned();
        reader.now_s.set(super::epoch(now));
        let bound = reader.clone();
        let file = format!("{name}.luau");
        let options = ScriptOptions::new()
            .time_limit(fences::ENTRY)
            .start_limit(fences::START)
            .node_limit(fences::NODES)
            .memory_limit(fences::MEMORY)
            .palette(crate::nodes::palette())
            .setup(move |host| {
                bind(host.lua(), &bound)
                    .and_then(|module| host.register_module("@attn/kept", module))
            });
        let script = Script::with_options(
            name,
            Sources::new().with(&file, source).entry(&file),
            options,
        );
        if let Some(error) = script.error() {
            panic!("{name}: {}", error.message);
        }
        script
            .with_lua(super::gc::observe)
            .expect("the VM runs")
            .expect("the GC observer installs");
        Vm { script, reader }
    }

    /// Runs the order function of `list` for the item at `path`.
    pub(crate) fn order(&self, list: &str, path: &[String]) -> (Run, Spent) {
        let reader = &self.reader;
        reader.reads.borrow_mut().clear();
        *reader.wake_at.borrow_mut() = None;
        reader.copied.set(Duration::ZERO);
        let (position, ran) = self
            .script
            .with_lua(|lua| -> mlua::Result<(Option<Position>, Duration)> {
                let order: Function = reader
                    .lists
                    .borrow()
                    .as_ref()
                    .expect("the script called kept.use")
                    .get::<Table>(list)?
                    .get("order")?;
                let read = reader.read.borrow().clone().expect("read is bound");
                let item = reader.copy_in(lua, reader.kept.borrow().get(path))?;
                let item_copy = reader.copied.get();
                let at = super::clock::now();
                let out: Value = order.call((item, read))?;
                let ran = at.elapsed().saturating_sub(reader.copied.get() - item_copy);
                Ok((position_of(&out), ran))
            })
            .expect("the VM runs")
            .unwrap_or_else(|e| panic!("order {list}: {e}"));
        let copy = reader.copied.get();
        let run = Run {
            position,
            reads: std::mem::take(&mut *reader.reads.borrow_mut()),
            wake_at: reader.wake_at.borrow_mut().take(),
        };
        let spent = Spent {
            copy: ms(copy),
            order: ms(ran),
            ..Spent::default()
        };
        (run, spent)
    }

    /// Builds the row of the item at `path` in `list`, as the list does for a row in view.
    pub(crate) fn row(&self, list: &str, path: Path) -> Spent {
        self.reader.reads.borrow_mut().clear();
        self.reader.copied.set(Duration::ZERO);
        *self.reader.current.borrow_mut() = Some((list.to_owned(), path));
        self.script.begin_frame();
        let at = super::clock::now();
        let el = self.script.render_uncached::<()>("render", true);
        let took = at.elapsed();
        drop(el);
        if let Some(error) = self.script.error() {
            panic!("row {list}: {}", error.message);
        }
        let copy = self.reader.copied.get();
        Spent {
            copy: ms(copy),
            row: ms(took.saturating_sub(copy)),
            ..Spent::default()
        }
    }

    /// The mean cost of copying each kept session into the VM, in microseconds: the Rust clone
    /// alone, and the clone with the push into the VM.
    pub(crate) fn copy_probe(&self, list: &[String]) -> (f64, f64) {
        let kept = self.kept_items(list);
        let n = kept.len().max(1) as f64;
        let at = super::clock::now();
        for item in &kept {
            std::hint::black_box(item.clone());
        }
        let clone = at.elapsed().as_secs_f64() * 1e6 / n;
        let pushed = self
            .script
            .with_lua(|lua| {
                let at = super::clock::now();
                for item in &kept {
                    std::hint::black_box(item.clone().into_lua(lua).ok());
                }
                at.elapsed().as_secs_f64() * 1e6 / n
            })
            .unwrap_or(f64::NAN);
        (clone, pushed)
    }

    fn kept_items(&self, list: &[String]) -> Vec<Data> {
        match self.reader.kept.borrow().get(list) {
            Some(Data::Map(items)) => items.values().cloned().collect(),
            _ => Vec::new(),
        }
    }

    pub(crate) fn gc_step(&self) {
        self.script.with_lua(|lua| lua.gc_step().ok());
    }

    pub(crate) fn memory(&self) -> usize {
        self.script.memory()
    }
}

pub(crate) fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn position_of(out: &Value) -> Option<Position> {
    let Value::Table(t) = out else { return None };
    Some(
        t.sequence_values::<Value>()
            .filter_map(Result::ok)
            .map(|v| match v {
                Value::Boolean(b) => Part::Bool(b),
                Value::Integer(i) => Part::Number(i as f64),
                Value::Number(n) => Part::Number(n),
                Value::String(s) => Part::Text(s.to_string_lossy()),
                _ => Part::Text(String::new()),
            })
            .collect(),
    )
}

pub(crate) fn bind(lua: &Lua, reader: &Rc<Reader>) -> mlua::Result<Table> {
    let read = lua.create_table()?;
    let r = reader.clone();
    read.raw_set(
        "item",
        lua.create_function(move |lua, (list, key): (String, String)| r.item(lua, &list, &key))?,
    )?;
    let r = reader.clone();
    read.raw_set(
        "value",
        lua.create_function(move |lua, path: mlua::Variadic<String>| {
            r.value(lua, path.into_iter().collect())
        })?,
    )?;
    let r = reader.clone();
    read.raw_set(
        "passed",
        lua.create_function(move |_, at: String| Ok(r.passed(&at)))?,
    )?;
    let r = reader.clone();
    read.raw_set(
        "since",
        lua.create_function(move |_, at: String| Ok((r.now_s.get() - super::epoch(&at)) as f64))?,
    )?;
    let r = reader.clone();
    let current = lua.create_function(move |lua, ()| {
        let (list, path) = r.current.borrow().clone().expect("a row is being built");
        let item = r.copy_in(lua, r.kept.borrow().get(&path))?;
        Ok((list, item))
    })?;
    let r = reader.clone();
    let register = lua.create_function(move |_, lists: Table| {
        *r.lists.borrow_mut() = Some(lists);
        Ok(())
    })?;
    *reader.read.borrow_mut() = Some(read.clone());
    let use_: Function =
        lua.load(USE)
            .set_name("=kept.use")
            .call((current, read.clone(), register))?;
    let module = lua.create_table()?;
    module.raw_set("use", use_)?;
    module.raw_set("read", read)?;
    Ok(module)
}
