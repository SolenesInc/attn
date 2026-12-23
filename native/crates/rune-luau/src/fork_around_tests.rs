//! `ScriptOptions::around`: the host's hook hears the kind of event each handler runs for.

use std::cell::RefCell;
use std::rc::Rc;

use rune::{Cx, Env, Runtime};

use crate::{Data, Script, ScriptOptions, Sources};

const CHIP: &str = r#"
local ui = require("@rune/ui")
local host = require("@rune/host")
return {
    render = function()
        return ui.col({ w = 200, h = 200 }, {
            ui.box({ key = "chip", w = 40, h = 40, fill = "text",
                onPress = function(e) host.record(e.kind) end,
                onHover = function(e) host.record(e.kind) end }),
        })
    end,
}
"#;

#[test]
fn fork_the_around_hook_hears_the_kind_of_event_each_handler_runs_for() {
    let heard = Rc::new(RefCell::new(Vec::<String>::new()));
    let (hook, sink) = (heard.clone(), heard.clone());
    let options = ScriptOptions::new()
        .setup(move |host| {
            let sink = sink.clone();
            let record = host.lua().create_function(move |_, kind: Data| {
                sink.borrow_mut()
                    .push(format!("handler {}", kind.as_str().unwrap_or_default()));
                Ok(())
            })?;
            let module = host.lua().create_table()?;
            module.set("record", record)?;
            host.register_module("@rune/host", module)
        })
        .around(move |_, tx, kind, run| {
            hook.borrow_mut().push(format!("around {kind}"));
            run(tx);
        });
    let script = Script::with_options("chip", Sources::single(CHIP), options);
    assert!(script.error().is_none(), "start: {:?}", script.error());
    let mut rt = Runtime::new(
        script,
        |s: &Script, cx: &mut Cx<Script>| s.view(cx),
        (200.0, 200.0),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    let r = rt.presented("chip").expect("chip").0;
    let (x, y) = (r[0] + 5.0, r[1] + 5.0);
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(2.0 / 60.0);
    assert_eq!(
        heard.borrow().as_slice(),
        [
            "around hover",
            "handler hover",
            "around press",
            "handler press"
        ],
        "the hook hears each handler's kind before the handler runs"
    );
}
