//! `ScriptOptions::key_prefix`: a script's keys lead with its host's prefix on the elements.

use std::cell::RefCell;
use std::rc::Rc;

use rune::{Cx, Env, Runtime};

use crate::{Data, Script, ScriptOptions, Sources};

const CHIPS: &str = r#"
local ui = require("@rune/ui")
local host = require("@rune/host")
return {
    render = function()
        return ui.col({ w = 200, h = 200 }, {
            ui.col({ key = "page" }, {
                ui.box({ key = "chip", w = 40, h = 40, fill = "text", onPress = function(e) host.record(e) end }),
            }),
        })
    end,
}
"#;

fn drawn(prefix: &str) -> (Runtime<Script>, Rc<RefCell<Vec<Data>>>) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    let options = ScriptOptions::new().key_prefix(prefix).setup(move |host| {
        let sink = sink.clone();
        let record = host.lua().create_function(move |_, v: Data| {
            sink.borrow_mut().push(v);
            Ok(())
        })?;
        let module = host.lua().create_table()?;
        module.set("record", record)?;
        host.register_module("@rune/host", module)
    });
    let script = Script::with_options("chips", Sources::single(CHIPS), options);
    assert!(script.error().is_none(), "start: {:?}", script.error());
    let mut rt = Runtime::new(
        script,
        |s: &Script, cx: &mut Cx<Script>| s.view(cx),
        (200.0, 200.0),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    (rt, seen)
}

#[test]
fn fork_a_key_prefix_leads_every_key_the_script_gives() {
    let (rt, _) = drawn("one:");
    assert!(
        rt.presented("one:chip").is_some(),
        "the chip is keyed with the prefix"
    );
    assert!(rt.presented("chip").is_none(), "and not by its bare key");
    let at = rt.presented("one:chip").expect("chip").0;
    let picked = rt
        .element_at(at[0] + 5.0, at[1] + 5.0)
        .expect("an element under the chip");
    assert_eq!(picked.key(), Some("one:chip"));
    assert!(
        rt.presented("one:page").is_some(),
        "its parent is prefixed too"
    );
}

#[test]
fn fork_a_press_hears_the_key_the_script_wrote() {
    let (mut rt, seen) = drawn("one:");
    let r = rt.presented("one:chip").expect("chip").0;
    let (x, y) = (r[0] + 5.0, r[1] + 5.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    let events = seen.borrow();
    assert_eq!(events.len(), 1, "one press: {events:?}");
    assert_eq!(events[0].get("key").as_str(), Some("chip"));
}

#[test]
fn fork_without_a_key_prefix_keys_stay_as_written() {
    let (rt, _) = drawn("");
    assert!(rt.presented("chip").is_some());
}
