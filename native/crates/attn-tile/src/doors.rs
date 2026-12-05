use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use rune_luau::mlua;
use rune_luau::{Data, Host};

use crate::Ask;
use crate::canvas::{Canvas, Shared};

/// What one tile's script reaches through `require("@attn/tile")`.
#[derive(Default)]
pub(crate) struct Doors {
    pub(crate) values: BTreeMap<String, Data>,
    pub(crate) answers: BTreeMap<String, Data>,
    pub(crate) commands: Vec<String>,
    pub(crate) state: BTreeMap<String, Data>,
    pub(crate) size: [f32; 2],
    pub(crate) dark: bool,
    pub(crate) user_event: bool,
    pub(crate) asks: Vec<Ask>,
    pub(crate) canvases: BTreeMap<String, Shared>,
    pub(crate) animate: bool,
    pub(crate) held: HashSet<String>,
    pub(crate) fence_hits: Vec<String>,
    pub(crate) errors: Vec<String>,
}

pub(crate) type SharedDoors = Rc<RefCell<Doors>>;

impl Doors {
    pub(crate) fn canvas(&mut self, name: &str) -> Shared {
        let dark = self.dark;
        let list = self.canvases.entry(name.to_owned()).or_default().clone();
        list.borrow_mut().dark = dark;
        list
    }

    pub(crate) fn restart(&mut self) {
        self.asks.clear();
        self.canvases.clear();
        self.animate = false;
        self.held.clear();
        self.fence_hits.clear();
        self.errors.clear();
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
            d.borrow_mut().state.insert(key, value);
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
                    "tile.run(\"{command}\"): a command runs only from the user's own press or key"
                )));
            }
            if !d.commands.contains(&command) {
                return Err(mlua::Error::runtime(format!(
                    "tile.run: the view declares no command \"{command}\""
                )));
            }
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
            Ok(Canvas(
                d.borrow_mut().canvas(name.as_deref().unwrap_or("canvas")),
            ))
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
