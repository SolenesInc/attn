//! `ui.live`: a script moves what binds a live value with no render and no commit.

use rune::{Cx, Env, Runtime};

use crate::{Data, Script, Sources};

const CHIP: &str = r#"
local ui = require("@rune/ui")
local at, turn, fade, grow = ui.live(0, 0), ui.live(0), ui.live(1), ui.live(1)
return {
    move = function(x, y) at:set(x, y) end,
    spin = function(deg) turn:set(deg) end,
    where = function() local x, y = at:get() return { x = x, y = y, turn = turn:get() } end,
    render = function()
        return ui.box({ w = 200, h = 200 }, {
            ui.box({ key = "chip", w = 20, h = 20, fill = "text", offset = at, rotate = turn, opacity = fade, scale = grow, onPress = function() end }),
        })
    end,
}
"#;

fn picked(rt: &Runtime<Script>, x: f32, y: f32) -> bool {
    rt.element_at(x, y).is_some_and(|p| p.key() == Some("chip"))
}

#[test]
fn fork_a_live_offset_moves_the_widget_without_a_commit() {
    let script = Script::new("chip", Sources::single(CHIP));
    assert!(script.error().is_none(), "start: {:?}", script.error());
    let mut rt = Runtime::new(
        script,
        |s: &Script, cx: &mut Cx<Script>| s.view(cx),
        (200.0, 200.0),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    assert!(rt.state.log().is_empty(), "logs: {:?}", rt.state.log());
    assert!(picked(&rt, 10.0, 10.0));
    let commits = rt.stats.commits;

    rt.state
        .call("move", [Data::Number(100.0), Data::Number(60.0)])
        .expect("move");
    rt.state.call("spin", [Data::Number(90.0)]).expect("spin");
    rt.frame(1.0 / 60.0);

    assert_eq!(rt.stats.commits, commits, "no render, no commit");
    assert!(picked(&rt, 110.0, 70.0), "the chip is hit where it moved");
    assert!(!picked(&rt, 10.0, 10.0), "and no longer where it was");
    let at = rt.state.query("where", []).expect("where");
    assert_eq!(
        (
            at.get("x").as_i64(),
            at.get("y").as_i64(),
            at.get("turn").as_i64()
        ),
        (Some(100), Some(60), Some(90))
    );
}

#[test]
fn fork_a_live_value_of_the_wrong_shape_is_an_error_that_names_the_prop() {
    let src = r#"
local ui = require("@rune/ui")
local one, two = ui.live(1), ui.live(1, 2)
return {
    bad = function(kind) if kind == "args" then ui.live("x") elseif kind == "set" then two:set(1) else one:set(1, 2) end end,
    render = function() return ui.col({}, { ui.box({ offset = one }), ui.box({ scale = two }) }) end,
}
"#;
    let script = Script::new("bad", Sources::single(src));
    let errors: Vec<String> = ["args", "set", "one"]
        .into_iter()
        .map(|kind| {
            script
                .query("bad", [Data::from(kind)])
                .expect_err(kind)
                .message
        })
        .collect();
    assert!(
        errors[0].contains("ui.live needs a number"),
        "{}",
        errors[0]
    );
    assert!(errors[1].contains("takes x and y"), "{}", errors[1]);
    assert!(errors[2].contains("takes one number"), "{}", errors[2]);

    let _ = script.render_uncached::<()>("render", false);
    let log: Vec<String> = script.log().into_iter().map(|l| l.message).collect();
    assert!(
        log.iter()
            .any(|l| l.contains("offset takes a ui.live(x, y)")),
        "{log:?}"
    );
}
