use std::time::Duration;

use crate::{ErrorKind, Script, ScriptOptions, Sources};

const LONG_BUILTINS: &[(&str, &str, &str)] = &[
    (
        "table.sort",
        "local t = {} for i = 1, 250000 do t[i] = math.random() end X = t",
        "table.sort(X)",
    ),
    (
        "table.concat",
        "local t = {} for i = 1, 500000 do t[i] = \"ab\" end X = t",
        "table.concat(X)",
    ),
    (
        "table.move",
        "local t = {} for i = 1, 1000000 do t[i] = i end X = t",
        "table.move(X, 1, #X, 1, {})",
    ),
    (
        "table.insert",
        "local t = {} for i = 1, 2000000 do t[i] = i end X = t",
        "table.insert(X, 1, 0)",
    ),
    (
        "table.remove",
        "local t = {} for i = 1, 2000000 do t[i] = i end X = t",
        "table.remove(X, 1)",
    ),
    ("table.create", "X = 1000000", "table.create(X, true)"),
    (
        "table.find",
        "local t = {} for i = 1, 1000000 do t[i] = i end X = t",
        "table.find(X, -1)",
    ),
    (
        "table.clone",
        "local t = {} for i = 1, 1000000 do t[i] = i end X = t",
        "table.clone(X)",
    ),
    (
        "table.maxn",
        "local t = {} for i = 1, 2000000 do t[i] = i end X = t",
        "table.maxn(X)",
    ),
    (
        "string.reverse",
        "X = string.rep(\"aB\", 4000000)",
        "string.reverse(X)",
    ),
    (
        "string.upper",
        "X = string.rep(\"aB\", 4000000)",
        "string.upper(X)",
    ),
    (
        "string.lower",
        "X = string.rep(\"aB\", 4000000)",
        "string.lower(X)",
    ),
    ("string.rep", "X = 16000000", "string.rep(\"x\", X)"),
    (
        "string.split",
        "X = string.rep(\"a,\", 500000)",
        "string.split(X, \",\")",
    ),
    ("utf8.len", "X = string.rep(\"aB\", 4000000)", "utf8.len(X)"),
    (
        "utf8.offset",
        "X = string.rep(\"aB\", 4000000)",
        "utf8.offset(X, 7900000)",
    ),
    (
        "buffer.fill",
        "X = buffer.create(40000000)",
        "buffer.fill(X, 0, 7)",
    ),
    (
        "buffer.copy",
        "X = buffer.create(24000000) Y = buffer.create(24000000)",
        "buffer.copy(X, 0, Y)",
    ),
];

fn hostile(name: &str, setup: &str, call: &str) -> Script {
    let src = format!(
        "{setup}\nreturn {{ run = function() {call} end, ping = function() return 1 end }}"
    );
    let options = ScriptOptions::new()
        .start_limit(Duration::from_secs(60))
        .time_limit(Duration::from_micros(200));
    let script = Script::with_options(name, Sources::single(src.as_str()), options);
    assert!(
        script.error().is_none(),
        "{name} start: {:?}",
        script.error()
    );
    script
}

#[test]
fn each_long_builtin_stops_at_the_time_limit() {
    let mut ran_through = Vec::new();
    for (name, setup, call) in LONG_BUILTINS {
        let script = hostile(name, setup, call);
        match script.query("run", []) {
            Err(e) if e.kind == ErrorKind::Timeout => {}
            other => ran_through.push(format!("{name}: {other:?}")),
        }
        script.collect_garbage();
        assert_eq!(
            script.query("ping", []).ok().and_then(|d| d.as_i64()),
            Some(1),
            "{name} leaves its VM usable"
        );
    }
    assert!(
        ran_through.is_empty(),
        "built-ins that ran past the time limit: {ran_through:#?}"
    );
}

const CATCHING_LOOPS: &[(&str, &str)] = &[
    ("pcall", "while true do pcall(spin) end"),
    (
        "nested pcall",
        "while true do pcall(function() while true do pcall(spin) end end) end",
    ),
    (
        "pcall of a sort",
        "while true do pcall(table.sort, { 3, 2, 1 }, function(a, b) spin() return a < b end) end",
    ),
    (
        "xpcall",
        "while true do xpcall(spin, function() spin() end) end",
    ),
    (
        "coroutine",
        "while true do coroutine.resume(coroutine.create(spin)) end",
    ),
    ("task", "while true do task.spawn(spin) end"),
];

#[test]
fn a_loop_that_catches_the_time_limit_stops_all_the_same() {
    for (name, call) in CATCHING_LOOPS {
        let script = hostile(name, "local function spin() while true do end end", call);
        assert_eq!(
            script.query("run", []).map_err(|e| e.kind),
            Err(ErrorKind::Timeout),
            "{name}"
        );
        assert_eq!(
            script.query("ping", []).ok().and_then(|d| d.as_i64()),
            Some(1),
            "{name} leaves its VM usable"
        );
    }
}

#[test]
fn an_endless_loop_stops_at_the_time_limit() {
    let script = hostile("endless", "", "while true do end");
    assert_eq!(
        script.query("run", []).map_err(|e| e.kind),
        Err(ErrorKind::Timeout)
    );
    assert_eq!(
        script.query("ping", []).ok().and_then(|d| d.as_i64()),
        Some(1)
    );
}
