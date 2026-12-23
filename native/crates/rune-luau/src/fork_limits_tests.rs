use std::time::Duration;

use crate::{ErrorKind, Script, ScriptOptions, Sources};

const SPIN: &str = "local n = 0 for i = 1, 20000000 do n += i end";

fn spinning(options: ScriptOptions) -> Script {
    let src = format!("{SPIN}\nreturn {{ spin = function() {SPIN} return n end }}");
    Script::with_options("spin", Sources::single(src.as_str()), options)
}

#[test]
fn fork_a_start_runs_under_its_own_limit_and_entries_under_the_time_limit() {
    let options = ScriptOptions::new().time_limit(Duration::from_millis(1));
    let without = spinning(options.clone());
    assert_eq!(
        without.error().map(|e| e.kind),
        Some(ErrorKind::Timeout),
        "a start past the time limit stops without a start limit"
    );

    let with = spinning(options.start_limit(Duration::from_secs(30)));
    assert!(with.error().is_none(), "start: {:?}", with.error());
    assert_eq!(
        with.query("spin", []).map_err(|e| e.kind),
        Err(ErrorKind::Timeout)
    );
}

#[test]
fn fork_set_time_limit_budgets_each_later_entry() {
    let script = spinning(ScriptOptions::new().time_limit(Duration::from_secs(30)));
    assert!(script.error().is_none(), "start: {:?}", script.error());
    assert!(script.query("spin", []).is_ok());

    script.set_time_limit(Duration::from_millis(1));
    assert_eq!(
        script.query("spin", []).map_err(|e| e.kind),
        Err(ErrorKind::Timeout)
    );

    script.set_time_limit(Duration::from_secs(30));
    assert!(script.query("spin", []).is_ok());
}

const NODES: &str = r#"
local ui = require("@rune/ui")
local count, text = 0, false
return {
    set = function(n, t) count, text = n, t end,
    render = function()
        local children = {}
        for i = 1, count do
            children[i] = if text then tostring(i) else ui.box({ w = 1, h = 1 })
        end
        return ui.col({}, children)
    end,
}
"#;

fn renders_over_the_node_limit(script: &Script, count: i64, text: bool) -> bool {
    script
        .call("set", [count.into(), text.into()])
        .expect("set");
    let before = script.log().len();
    let _ = script.render_uncached::<()>("render", true);
    script.log()[before..]
        .iter()
        .any(|l| l.message.contains("node limit"))
}

#[test]
fn fork_a_render_past_the_node_limit_fails_and_begin_frame_starts_a_new_count() {
    let script = Script::with_options(
        "nodes",
        Sources::single(NODES),
        ScriptOptions::new().node_limit(100),
    );
    assert!(script.error().is_none(), "start: {:?}", script.error());

    assert!(!renders_over_the_node_limit(&script, 60, false));
    assert!(
        renders_over_the_node_limit(&script, 60, false),
        "two renders of 61 nodes without begin_frame pass 100"
    );
    assert!(script.built() > 100);

    script.begin_frame();
    assert_eq!(script.built(), 0);
    assert!(!renders_over_the_node_limit(&script, 60, false));

    script.begin_frame();
    assert!(renders_over_the_node_limit(&script, 150, false));
    script.begin_frame();
    assert!(
        renders_over_the_node_limit(&script, 150, true),
        "text children count as nodes"
    );
}
