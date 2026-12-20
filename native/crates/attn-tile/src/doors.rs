use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::rc::Rc;

use rune_luau::mlua;
use rune_luau::{Completer, Data, Host};

use crate::Ask;
use crate::canvas::{Canvas, List, Shared};
use crate::fences;

/// What one tile's script reaches through `require("@attn/tile")`.
#[derive(Default)]
pub(crate) struct Doors {
    pub(crate) values: BTreeMap<String, Data>,
    pub(crate) answers: BTreeMap<String, Data>,
    pub(crate) commands: Vec<String>,
    pub(crate) state: BTreeMap<String, Data>,
    pub(crate) state_bytes: usize,
    pub(crate) size: [f32; 2],
    pub(crate) dark: bool,
    pub(crate) user_event: bool,
    pub(crate) passive: bool,
    pub(crate) asks: Vec<Ask>,
    pub(crate) calls: Vec<Call>,
    pub(crate) focus: Option<(String, bool)>,
    pub(crate) menus: BTreeSet<String>,
    pub(crate) menus_were: BTreeSet<String>,
    pub(crate) texts: Vec<(String, String)>,
    pub(crate) root: Option<String>,
    pub(crate) canvases: BTreeMap<String, Shared>,
    pub(crate) drawn: Rc<Cell<usize>>,
    pub(crate) animate: bool,
    pub(crate) held: HashSet<String>,
    pub(crate) keys: Vec<crate::nodes::TileKeys>,
    pub(crate) popovers: Vec<rune::El>,
    /// Each `ui.drop` drawn since the screen started, by key, kept across renders as a list row
    /// a render reuses runs no node.
    pub(crate) drops: BTreeMap<String, String>,
    pub(crate) name: String,
    pub(crate) typed: BTreeMap<String, rune::TextEdit>,
    pub(crate) fence_hits: Vec<String>,
    pub(crate) error: Option<String>,
    pub(crate) spent_ms: f64,
}

pub(crate) type SharedDoors = Rc<RefCell<Doors>>;

/// An attn command a screen ran with `attn.run`, whose outcome resumes the handler that ran it.
pub(crate) struct Call {
    pub(crate) command: String,
    pub(crate) args: Data,
    pub(crate) done: Completer,
}

impl Doors {
    pub(crate) fn canvas(&mut self, name: &str) -> Option<Shared> {
        if !self.canvases.contains_key(name) && self.canvases.len() >= fences::CANVASES {
            return None;
        }
        let (dark, drawn) = (self.dark, self.drawn.clone());
        let list = self
            .canvases
            .entry(name.to_owned())
            .or_insert_with(|| Rc::new(RefCell::new(List::new(drawn))))
            .clone();
        list.borrow_mut().dark = dark;
        Some(list)
    }

    pub(crate) fn wipe_canvases(&self) {
        for list in self.canvases.values() {
            list.borrow_mut().clear();
        }
    }

    pub(crate) fn publish_canvases(&self) {
        for list in self.canvases.values() {
            list.borrow_mut().publish();
        }
    }

    pub(crate) fn restart(&mut self) {
        *self = Doors {
            values: std::mem::take(&mut self.values),
            answers: std::mem::take(&mut self.answers),
            commands: std::mem::take(&mut self.commands),
            size: self.size,
            dark: self.dark,
            name: std::mem::take(&mut self.name),
            ..Doors::default()
        };
    }
}

pub(crate) fn bind(host: &Host<'_>, doors: SharedDoors) -> mlua::Result<()> {
    let lua = host.lua();
    let m = lua.create_table()?;

    let d = doors.clone();
    m.set(
        "value",
        lua.create_function(move |_, name: String| {
            Ok(d.borrow().values.get(&name).cloned().unwrap_or_default())
        })?,
    )?;
    m.set("changed", host.signal("changed")?)?;

    let d = doors.clone();
    m.set(
        "answer",
        lua.create_function(move |_, (name, value): (String, Data)| {
            let mut d = d.borrow_mut();
            d.answers.insert(name.clone(), value.clone());
            d.asks
                .retain(|ask| !matches!(ask, Ask::Answer { name: had, .. } if *had == name));
            d.asks.push(Ask::Answer { name, value });
            Ok(())
        })?,
    )?;
    let d = doors.clone();
    m.set(
        "answers",
        lua.create_function(move |_, ()| Ok(Data::Map(d.borrow().answers.clone())))?,
    )?;

    let d = doors.clone();
    m.set(
        "state",
        lua.create_function(move |_, key: String| {
            Ok(d.borrow().state.get(&key).cloned().unwrap_or_default())
        })?,
    )?;
    let d = doors.clone();
    m.set(
        "setState",
        lua.create_function(move |_, (key, value): (String, Data)| {
            let mut d = d.borrow_mut();
            let had = d.state.get(&key).map_or(0, |v| key.len() + weight(v));
            let bytes = d.state_bytes - had + key.len() + weight(&value);
            if bytes > fences::STATE_BYTES {
                return Err(mlua::Error::runtime(format!(
                    "tile.setState: a tile keeps at most {} KB of state (state limit)",
                    fences::STATE_BYTES >> 10
                )));
            }
            d.state_bytes = bytes;
            d.state.insert(key, value);
            Ok(())
        })?,
    )?;

    let d = doors.clone();
    m.set(
        "box",
        lua.create_function(move |lua, ()| {
            let [w, h] = d.borrow().size;
            let t = lua.create_table()?;
            t.set("w", w)?;
            t.set("h", h)?;
            Ok(t)
        })?,
    )?;

    let d = doors.clone();
    m.set(
        "run",
        lua.create_function(move |_, (command, args): (String, Option<Data>)| {
            let mut d = d.borrow_mut();
            if !d.user_event {
                return Err(mlua::Error::runtime(format!(
                    "tile.run(\"{command}\"): a command runs once, from the user's own press or key"
                )));
            }
            if !d.commands.contains(&command) {
                return Err(mlua::Error::runtime(format!(
                    "tile.run: the view declares no command \"{command}\""
                )));
            }
            d.user_event = false;
            d.asks.push(Ask::Run {
                command,
                args: args.unwrap_or_default(),
            });
            Ok(())
        })?,
    )?;

    let d = doors.clone();
    m.set(
        "canvas",
        lua.create_function(move |_, name: Option<String>| {
            let list = d.borrow_mut().canvas(name.as_deref().unwrap_or("canvas"));
            list.map(Canvas).ok_or_else(|| {
                crate::canvas::limit(&format!(
                    "a tile draws on at most {} canvases",
                    fences::CANVASES
                ))
            })
        })?,
    )?;
    let d = doors.clone();
    m.set(
        "animate",
        lua.create_function(move |_, on: bool| {
            d.borrow_mut().animate = on;
            Ok(())
        })?,
    )?;
    let d = doors;
    m.set(
        "key",
        lua.create_function(move |_, name: String| {
            Ok(d.borrow().held.contains(&name.to_lowercase()))
        })?,
    )?;

    host.register_module("@attn/tile", m)
}

/// Binds `@attn/attn`: `attn.run(command, args)` runs one of attn's own commands from the person's
/// press or key, and returns its outcome once attn carried it out; `attn.now()` is the time `now`
/// gives; `attn.focus(key)` hands the keyboard to the screen's part keyed `key` once the
/// handler's change is drawn; `attn.setText(key, text)` puts `text` in the screen's `ui.field`
/// keyed `key`, all of it selected, so typing replaces it.
pub(crate) fn bind_attn(
    host: &Host<'_>,
    doors: SharedDoors,
    now: impl Fn() -> String + 'static,
) -> mlua::Result<()> {
    let m = host.lua().create_table()?;
    m.raw_set("now", host.lua().create_function(move |_, ()| Ok(now()))?)?;
    let d = doors.clone();
    m.raw_set(
        "focus",
        host.lua().create_function(move |_, key: String| {
            d.borrow_mut().focus = Some((key, false));
            Ok(())
        })?,
    )?;
    let d = doors.clone();
    m.raw_set(
        "setText",
        host.lua()
            .create_function(move |_, (key, text): (String, String)| {
                d.borrow_mut().texts.push((key, text));
                Ok(())
            })?,
    )?;
    let run = host.async_function("attn.run", move |lua, args, done| {
        let mut args = args.into_iter();
        let command = match args.next() {
            Some(mlua::Value::String(name)) => name.to_string_lossy(),
            _ => {
                return Err(mlua::Error::runtime(
                    "attn.run(command, args): command is a name",
                ));
            }
        };
        let args = match args.next() {
            Some(table @ mlua::Value::Table(_)) => mlua::FromLua::from_lua(table, lua)?,
            _ => Data::Nil,
        };
        let mut d = doors.borrow_mut();
        if !d.user_event {
            return Err(mlua::Error::runtime(format!(
                "attn.run(\"{command}\"): a command runs once, from the person's own press or key"
            )));
        }
        d.user_event = false;
        d.calls.push(Call {
            command,
            args,
            done,
        });
        Ok(())
    })?;
    m.raw_set("run", run)?;
    m.set_readonly(true);
    host.register_module("@attn/attn", m)
}

fn weight(value: &Data) -> usize {
    match value {
        Data::String(s) => 16 + s.len(),
        Data::List(items) => 16 + items.iter().map(weight).sum::<usize>(),
        Data::Map(fields) => {
            16 + fields
                .iter()
                .map(|(k, v)| 16 + k.len() + weight(v))
                .sum::<usize>()
        }
        _ => 16,
    }
}
