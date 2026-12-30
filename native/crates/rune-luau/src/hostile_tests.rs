use std::time::Duration;

use rune::{Cx, Env, Runtime};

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

/// The budget of what these tests do not stop, so a busy machine does not stop it for them.
const AMPLE: Duration = Duration::from_secs(60);

fn hostile(name: &str, setup: &str, call: &str) -> Script {
    let src = format!(
        "{setup}\nreturn {{ run = function() {call} end, ping = function() return 1 end }}"
    );
    let options = ScriptOptions::new()
        .start_limit(AMPLE)
        .time_limit(Duration::from_micros(200));
    let script = Script::with_options(name, Sources::single(src.as_str()), options);
    assert!(
        script.error().is_none(),
        "{name} start: {:?}",
        script.error()
    );
    script
}

/// Holds that the VM still runs its script after a stop.
fn assert_still_answers(name: &str, script: &Script) {
    script.set_time_limit(AMPLE);
    let answer = script.query("ping", []);
    assert_eq!(
        answer.map(|d| d.as_i64()).map_err(|e| e.kind),
        Ok(Some(1)),
        "{name} leaves its VM usable"
    );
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
        assert_still_answers(name, &script);
    }
    assert!(
        ran_through.is_empty(),
        "built-ins that ran past the time limit: {ran_through:#?}"
    );
}

/// Each loop ends by itself, so one that catches every stop fails its case instead of hanging.
const CATCHING_LOOPS: &[(&str, &str)] = &[
    ("pcall", "for _ = 1, 20000 do pcall(spin) end"),
    (
        "nested pcall",
        "for _ = 1, 200 do pcall(function() for _ = 1, 200 do pcall(spin) end end) end",
    ),
    (
        "pcall of a sort",
        "for _ = 1, 20000 do pcall(table.sort, { 3, 2, 1 }, function(a, b) spin() return a < b end) end",
    ),
    (
        "xpcall",
        "for _ = 1, 20000 do xpcall(spin, function() spin() end) end",
    ),
    (
        "coroutine",
        "for _ = 1, 20000 do coroutine.resume(coroutine.create(spin)) end",
    ),
    ("task", "for _ = 1, 20000 do task.spawn(spin) end"),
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
        assert_still_answers(name, &script);
    }
}

#[test]
fn an_endless_loop_stops_at_the_time_limit() {
    let script = hostile("endless", "", "while true do end");
    assert_eq!(
        script.query("run", []).map_err(|e| e.kind),
        Err(ErrorKind::Timeout)
    );
    assert_still_answers("endless", &script);
}

/// Holds that the CPU time of another thread, which a busy machine takes from this one, is not
/// charged to the script that waits for it.
#[test]
fn a_script_that_waits_and_uses_little_cpu_runs_on() {
    const LIMIT: Duration = Duration::from_millis(5);
    let options = ScriptOptions::new().time_limit(LIMIT).setup(|host| {
        let wait = host.lua().create_function(|_, ()| {
            let work = || {
                let start = rune::thread_cpu_mark().expect("a CPU clock");
                let busy = (LIMIT * 40).as_nanos() as f64;
                while rune::thread_cpu_since(start).expect("a CPU clock") < busy {}
            };
            std::thread::spawn(work).join().expect("the other thread");
            Ok(())
        })?;
        let module = host.lua().create_table()?;
        module.set("wait", wait)?;
        host.register_module("@test/host", module)
    });
    let src = r#"
local wait = require("@test/host").wait
return { run = function()
    wait()
    local n = 0
    for i = 1, 1000 do n += 1 end
    return n
end }
"#;
    let script = Script::with_options("waits", Sources::single(src), options);
    let ran = script.query("run", []);
    assert_eq!(ran.map(|n| n.as_i64()).map_err(|e| e.kind), Ok(Some(1000)));
}

fn polled(name: &str, src: &str, options: ScriptOptions) -> Runtime<Script> {
    let options = options.time_limit(Duration::from_millis(5));
    let script = Script::with_options(name, Sources::single(src), options);
    assert!(script.error().is_none(), "start: {:?}", script.error());
    let mut rt = Runtime::new(
        script,
        |_: &Script, _: &mut Cx<Script>| rune::el(),
        (100.0, 100.0),
        Env::new(true, 1.0),
    );
    rt.poll = Some(|s, now, tx| s.poll(now, tx));
    rt.frame(0.0);
    rt.state.call("start", []).expect("start");
    for _ in 0..10 {
        rt.frame(0.15);
    }
    rt
}

#[test]
fn timers_due_beside_one_that_overruns_run_on_the_next_poll() {
    let src = r#"
local ticks = 0
return {
    start = function()
        task.delay(0.1, function() while true do end end)
        task.delay(0.1, function()
            while true do
                ticks += 1
                task.wait(0.1)
            end
        end)
    end,
    ticks = function() return ticks end,
}
"#;
    let rt = polled("timers", src, ScriptOptions::new());
    let ticks = rt.state.query("ticks", []).expect("ticks").as_i64();
    assert!(ticks >= Some(5), "the other timer ticks on: {ticks:?}");
}

#[test]
fn an_answer_that_arrives_beside_one_that_overruns_reaches_its_task() {
    let src = r#"
local ask = require("@test/host").ask
local answer = nil
return {
    start = function()
        task.spawn(function()
            ask(1)
            while true do end
        end)
        task.spawn(function() answer = ask(2) end)
    end,
    answer = function() return answer end,
}
"#;
    let options = ScriptOptions::new().setup(|host| {
        let ask = host.async_function("ask", |_, args, done| {
            done.complete(args.front().and_then(|v| v.as_i64()).unwrap_or_default());
            Ok(())
        })?;
        let module = host.lua().create_table()?;
        module.set("ask", ask)?;
        host.register_module("@test/host", module)
    });
    let rt = polled("answers", src, options);
    assert_eq!(
        rt.state.query("answer", []).expect("answer").as_i64(),
        Some(2)
    );
}

#[test]
fn a_script_that_keeps_most_of_its_heap_can_go_on_making_garbage() {
    let src = r#"
local kept = table.create(80)
for i = 1, 80 do
	kept[i] = table.create(2048, i)
end
return {
	turn = function()
		for i = 1, 8 do
			table.create(2048, i)
		end
		return #kept
	end,
}
"#;
    let options = ScriptOptions::new().memory_limit(4 << 20);
    let script = Script::with_options("turns", Sources::single(src), options);
    for turn in 0..100 {
        let answer = script.query("turn", []);
        assert_eq!(
            answer.map(|d| d.as_i64()).map_err(|e| e.message),
            Ok(Some(80)),
            "turn {turn}"
        );
    }
}
