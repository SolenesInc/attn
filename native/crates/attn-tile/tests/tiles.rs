#[expect(
    dead_code,
    reason = "shared test harness module; each integration test uses a subset"
)]
mod world;

use std::collections::HashSet;
use std::time::Duration;

use attn_tile::store::Change;
use attn_tile::{Called, Data, Report};
use world::{FRAME, Window, example, files, hostile};

const NEIGHBOR: &str = "motion";

fn beside_motion(name: &str) -> Window {
    Window::new(&[(name, &hostile(name)), (NEIGHBOR, &example(NEIGHBOR))])
}

/// What a script is charged for each reading of its clock, about what the watchdog's checks inside a
/// long built-in are apart: a loop that never ends reaches its limit after 10,000 of them.
const STEP: Duration = Duration::from_micros(10);

#[test]
fn every_hostile_tile_ends_stopped_with_its_reason_and_its_neighbor_runs_on() {
    let screens = [
        ("hostile-loop", "(watchdog)"),
        ("hostile-pcall", "(watchdog)"),
        ("hostile-slow", "(watchdog)"),
        ("hostile-nodes", "(node limit)"),
        ("hostile-ops", "(draw limit)"),
        ("hostile-canvases", "(draw limit)"),
        ("builtin-clone", ""),
        ("builtin-concat", ""),
        ("builtin-fill", ""),
        ("builtin-pattern", ""),
        ("builtin-rep", ""),
        ("builtin-reverse", ""),
        ("builtin-sort", ""),
        ("builtin-sortonly", ""),
    ];
    rune_luau::clock::count_time(STEP);
    let mut wrong = Vec::new();
    for (name, fence) in screens {
        let mut window = beside_motion(name);
        window.frames(30);
        let stats = window.stats(name);
        let neighbor = window.stats(NEIGHBOR);
        let reports = window.world_mut().scripts.reports();
        let reported = reports.iter().any(|r| {
            r.tile == name
                && r.problem
                    .as_deref()
                    .is_some_and(|p| p.contains("attn stopped the tile"))
        });
        let named = stats.stopped.as_deref().is_some_and(|why| {
            why.contains(fence)
                && [
                    "(watchdog)",
                    "(node limit)",
                    "(draw limit)",
                    "not enough memory",
                ]
                .iter()
                .any(|f| why.contains(f))
        });
        if !named
            || !reported
            || neighbor.strikes > 0
            || neighbor.stopped.is_some()
            || neighbor.turns < 25
        {
            wrong.push(format!(
                "{name}: {stats:?}, reported {reported}; neighbor {neighbor:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_render_cut_at_the_node_limit_strikes_once_however_long_it_took() {
    rune_luau::clock::count_time(STEP);
    let source = r#"
local ui = require("@rune/ui")
local words = table.create(4001, "word")
return { render = function()
    local x = 0
    for i = 1, 500000 do x += i % 7 end
    return ui.col({}, words)
end }
"#;
    let mut window = Window::new(&[("words", source)]);
    let mut strikes = Vec::new();
    for _ in 0..30 {
        window.frames(1);
        strikes.push(window.stats("words").strikes);
    }
    strikes.dedup();
    assert_eq!(strikes, [0, 1, 2, 3]);
    let stopped = window.stats("words").stopped.unwrap_or_default();
    assert!(stopped.contains("(node limit)"), "{stopped}");
}

/// Its `work` takes 20 ms of the clock that [`STEP`] counts: past what strikes, under what stops an entry.
const SLOW: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local done = 0
local function work()
    local x = 0
    for i = 1, 500000 do x += i % 7 end
    done += 1
end
local function nothing() end
local at = { render = nothing, frame = nothing, timer = nothing, handler = nothing, order = nothing, row = nothing, head = nothing }
at.KIND = work
attn.everyFrame(at.render == work or at.frame == work)
local items = store.of("t").list("items", {
    order = function(it) at.order() return { "shown", it.rank, it.id } end,
    head = function(section, read) at.head() return ui.text("head " .. read.count(section)) end,
    row = function(it) at.row() return ui.text("row " .. it.rank) end,
})
if at.timer == work then
    task.spawn(function() while true do task.wait(0.05) at.timer() end end)
end
return {
    frame = function() at.frame() return true end,
    render = function()
        at.render()
        return ui.col({ grow = 1 }, {
            ui.text("done " .. done),
            ui.button({ key = "press", label = "Press", onPress = function() at.handler() end }),
            ui.list({ key = "items", from = items }),
        })
    end,
}
"#;

#[test]
fn a_list_whose_rows_never_end_costs_no_more_than_three_cut_entries() {
    rune_luau::clock::count_time(STEP);
    let lists = [
        r#"ui.list({ key = "rows", from = items })"#,
        r#"ui.virtualList({ key = "rows", grow = 1, count = 20, estimatedRowHeight = 20, renderRow = loop })"#,
    ];
    for list in lists {
        let source = format!(
            r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local function loop() while true do end end
local items = store.of("t").list("items", {{
    order = function(it) return {{ "shown", it.rank, it.id }} end,
    row = loop,
}})
return {{ render = function() return ui.col({{ grow = 1 }}, {{ {list} }}) end }}
"#
        );
        let mut window = Window::new(&[("rows", &source)]);
        let item = |rank: i64| {
            let id = format!("item-{rank}");
            let at = vec!["t".into(), "items".into(), id.clone()];
            let item = [
                ("id".to_owned(), Data::from(id)),
                ("rank".to_owned(), Data::Integer(rank)),
            ];
            Change::put(at, Data::Map(item.into()))
        };
        window.update(|world| world.scripts.apply((0..20).map(item).collect()));
        window.frames(30);
        let stats = window.stats("rows");
        assert!(stats.stopped.is_some(), "{list}: {stats:?}");
        assert_eq!(stats.strikes, 3, "{list}: {stats:?}");
    }
}

#[test]
fn an_entry_of_any_kind_that_is_slow_each_time_is_kept_and_stops_the_tile_at_the_third() {
    rune_luau::clock::count_time(STEP);
    let kinds = [
        ("render", "render()"),
        ("frame", "frame()"),
        ("timer", "a timer or task"),
        ("handler", "a handler"),
        ("order", "a list's order function"),
        ("row", "a list's row function"),
        ("head", "a list's head function"),
    ];
    let mut wrong = Vec::new();
    for (kind, named) in kinds {
        let mut window = Window::new(&[("slow", &SLOW.replace("KIND", kind))]);
        if kind == "handler" {
            window.frames(1);
        }
        let mut seen = vec![(0, false)];
        for step in 0..60 {
            window.update(|world| {
                let item = [
                    ("id".to_owned(), Data::from("a")),
                    ("rank".to_owned(), Data::Integer(step)),
                ];
                let at = vec!["t".into(), "items".into(), "a".to_owned()];
                if step % 6 == 0 {
                    world
                        .scripts
                        .apply(vec![Change::put(at, Data::Map(item.into()))]);
                }
            });
            if kind == "handler" && step % 6 == 0 && window.stats("slow").stopped.is_none() {
                window.rt.click(&attn_tile::part_key("slow", "press"));
            }
            window.frames(1);
            let stats = window.stats("slow");
            let state = (stats.strikes, stats.stopped.is_some());
            if seen.last() != Some(&state) {
                seen.push(state);
            }
        }
        let stopped = window.stats("slow").stopped.unwrap_or_default();
        let last = format!("Last: {named} took 20 ms (limit 12 ms)");
        if seen != [(0, false), (1, false), (2, false), (3, true)] || !stopped.ends_with(&last) {
            wrong.push(format!("{kind}: {seen:?} {stopped}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// 10,000 steps take at most 0.4 ms of CPU on ai-sandbox with 44 busy threads on its 22 cores,
/// 30 times under what strikes, and still dwarf a light tile's frame.
const HEAVY: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
attn.everyFrame(true)
return {
    frame = function() local x = 0 for i = 1, 10000 do x += i % 7 end end,
    render = function() return ui.col({}, {}) end,
}
"#;

const LIGHT: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
attn.everyFrame(true)
local frames = 0
return {
    frame = function() frames += 1 end,
    render = function() return ui.col({}, {}) end,
}
"#;

/// Past a tile's share of the slice, so the heavy tile falls into debt, and under what a light
/// tile's account absorbs of its share: the light tile spends 0.1 of the 0.4 ms of CPU a pair of
/// turns takes (ai-sandbox, 44 busy threads on 22 cores), so it pays up to a third of each charge.
const HEAVY_TURN_MS: f64 = 10.0;
const LIGHT_TURN_MS: f64 = 1.0;

#[test]
fn a_tile_over_its_account_skips_turns_while_its_neighbor_keeps_its_own() {
    let mut window = Window::new(&[("heavy", HEAVY), ("light", LIGHT)]);
    window.frames(1);
    let mut turns = (0, 0);
    for _ in 0..240 {
        let (heavy, light) = (window.stats("heavy").turns, window.stats("light").turns);
        let caused_ms =
            HEAVY_TURN_MS * (heavy - turns.0) as f64 + LIGHT_TURN_MS * (light - turns.1) as f64;
        turns = (heavy, light);
        window.update(|w| w.update_ms = caused_ms);
        window.frames(1);
    }
    let (heavy, light) = (window.stats("heavy"), window.stats("light"));
    assert!(heavy.skipped > 100, "the heavy tile skips turns: {heavy:?}");
    assert_eq!(light.skipped, 0, "its neighbor keeps its own: {light:?}");
    assert!(heavy.strikes == 0 && light.strikes == 0);
}

/// Under the slice a lone animated tile earns a frame, and far over the share it would earn if
/// its 19 still neighbors counted as taking turns.
const MOTION_TURN_MS: f64 = 7.0;

#[test]
fn an_animated_tile_beside_still_tiles_keeps_its_turns() {
    let (motion, board) = (example("motion"), example("board"));
    let still: Vec<String> = (0..19).map(|i| format!("board-{i}")).collect();
    let mut screens = vec![("motion", motion.as_str())];
    screens.extend(still.iter().map(|name| (name.as_str(), board.as_str())));
    let mut window = Window::new(&screens);
    window.frames(60);
    let before = window.stats("motion");
    let mut turns = before.turns;
    for _ in 0..240 {
        let now = window.stats("motion").turns;
        window.update(|w| w.update_ms = MOTION_TURN_MS * (now - turns) as f64);
        turns = now;
        window.frames(1);
    }
    let motion = window.stats("motion");
    assert_eq!(
        (motion.turns - before.turns, motion.skipped - before.skipped),
        (240, 0),
        "{motion:?}"
    );
}

const SPILL: &str = r##"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local cv = attn.canvas("c")
for i = 0, 40 do cv:circle(-400 + i * 40, -300 + i * 30, 120, "#ff0000") end
return {
    render = function()
        return ui.col({ grow = 1, w = "full", h = "full", pad = 50 }, { ui.canvas({ key = "c", w = 100, h = 60 }) })
    end,
}
"##;

#[test]
fn nothing_a_canvas_draws_paints_outside_its_box() {
    let mut window = Window::new(&[("left", LIGHT), ("spill", SPILL), ("right", LIGHT)]);
    window.frames(3);
    let [x0, y0, w0, h0] = window
        .rt
        .elements()
        .into_iter()
        .find(|e| e.path.ends_with(&attn_tile::part_key("spill", "c")))
        .expect("the canvas")
        .rect;
    let pixels = window.rt.capture_subtree_pixels("root").expect("capture");
    let (w, h) = pixels.size();
    let rgba = pixels.rgba();
    let scale = w as f32 / (3.0 * world::CELL.0);
    let on_canvas = |x: u32, y: u32| {
        let (x, y) = (x as f32 / scale, y as f32 / scale);
        (x0 - 1.0..x0 + w0 + 1.0).contains(&x) && (y0 - 1.0..y0 + h0 + 1.0).contains(&y)
    };
    let mut red_on_canvas = 0;
    for y in 0..h {
        for x in 0..w {
            let at = 4 * (y * w + x) as usize;
            let [r, g, b, a] = [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]];
            let red = r > 200 && g < 60 && b < 60 && a > 200;
            assert!(
                !red || on_canvas(x, y),
                "red at {x},{y}, outside the canvas at {:?}",
                [x0, y0, w0, h0]
            );
            red_on_canvas += usize::from(red);
        }
    }
    assert!(
        red_on_canvas as f32 > 0.5 * w0 * h0 * scale * scale,
        "the canvas painted inside its box: {red_on_canvas} red pixels"
    );
}

const PAD: &str = r#"
local ui = require("@rune/ui")
return {
    render = function()
        return ui.col({ grow = 1, w = "full" }, {
            ui.drag({ h = 100, w = "full", onDrag = function() end }, { ui.box({ h = 100, w = "full", fill = "accent" }) }),
            ui.box({ h = 100, w = "full", fill = "panel" }),
            ui.slider({ key = "volume", label = "Volume", value = 0.5 }),
            ui.slider({ key = "off", label = "Off", value = 0.5, disabled = true }),
        })
    end,
}
"#;

#[test]
fn a_host_can_ask_whether_a_point_is_on_something_the_tile_drags() {
    let mut window = Window::sized(&[("pad", PAD)], (300.0, 260.0));
    window.frames(2);
    let on = |x, y| {
        window
            .rt
            .element_at(x, y)
            .is_some_and(|p| attn_tile::drags(&p))
    };
    assert!(on(150.0, 50.0));
    assert!(!on(150.0, 150.0));
    let middle = |key| window.rt.find(&attn_tile::part_key("pad", key)).unwrap();
    let ((x, volume), (_, off)) = (middle("volume"), middle("off"));
    assert!(on(x, volume));
    assert!(!on(x, off));
}

/// The names each `declare <library>: { ... }` of a Luau type file gives, as `<library>.<name>`,
/// and the fields of `export type List`, as `List.<name>`.
fn declared(types: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut within: Option<&str> = None;
    for line in types.lines() {
        let opened = (line.strip_prefix("declare "))
            .or_else(|| line.strip_prefix("export type "))
            .and_then(|rest| rest.split_once(':').or_else(|| rest.split_once(" =")))
            .map(|(name, _)| name.trim());
        match (within, opened) {
            (None, Some(library)) if line.trim_end().ends_with('{') => within = Some(library),
            (Some(_), _) if line.starts_with('}') => within = None,
            (Some(library), _) => {
                let field = (line.strip_prefix('\t'))
                    .filter(|field| !field.starts_with(['\t', '-', ' ']))
                    .and_then(|field| field.split_once(':'));
                if let Some((name, _)) = field {
                    names.push(format!("{library}.{}", name.trim()));
                }
            }
            (None, _) => {}
        }
    }
    names
}

#[test]
fn attn_d_luau_declares_every_name_a_module_screen_can_use() {
    let types = include_str!("../../../../internal/modules/attn.d.luau");
    let declared = declared(types);
    let undeclared: Vec<String> = attn_tile::screen_names()
        .into_iter()
        .filter(|name| !declared.contains(name))
        .collect();
    assert!(
        undeclared.is_empty(),
        "internal/modules/attn.d.luau, which module_guide types prints, declares none of {undeclared:?}"
    );
    let mut list = Window::screen(
        "list",
        r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local list = store.list("items", { order = function() return nil end })
local names = {}
for name in getmetatable(list).__index do
	if string.sub(name, 1, 2) ~= "__" then table.insert(names, "List." .. name) end
end
for name in store.of("attn").read do
	table.insert(names, "AttnRead." .. name)
end
for name in store.of("attn") do
	table.insert(names, "StoreOf." .. name)
end
for name in require("@attn/attn").barSteps do
	table.insert(names, "BarSteps." .. name)
end
table.sort(names)
return { render = function() return ui.text(table.concat(names, " "), {}) end }
"#,
    );
    list.frames(3);
    let text = list.rt.accessibility_json().to_string();
    let methods: Vec<&str> = text
        .split(|c: char| !(c.is_alphanumeric() || c == '.'))
        .filter(|word| {
            ["List.", "AttnRead.", "StoreOf.", "BarSteps."]
                .iter()
                .any(|library| word.starts_with(library))
        })
        .collect();
    let extends = "export type AttnRead = Read & {";
    assert!(types.contains(extends), "attn.d.luau has no {extends:?}");
    let is_declared = |name: &str| declared.iter().any(|declared| declared == name);
    let missing: Vec<&&str> = (methods.iter())
        .filter(|name| {
            let of_read = name.strip_prefix("Attn").unwrap_or(name);
            !is_declared(name) && !is_declared(of_read)
        })
        .collect();
    assert!(
        !methods.is_empty() && missing.is_empty(),
        "attn.d.luau declares none of {missing:?} (the runtime has {methods:?})"
    );
}

#[test]
fn one_slow_frame_costs_a_tile_no_more_than_a_turn() {
    let mut window = Window::new(&[("light", LIGHT)]);
    window.frames(2);
    window.update(|w| w.update_ms = 500.0);
    window.frames(1);
    window.update(|w| w.update_ms = 0.0);
    window.frames(60);
    let light = window.stats("light");
    assert!(light.skipped <= 1, "{light:?}");
}

#[test]
fn a_problem_found_while_drawing_wakes_a_host_that_draws_on_demand() {
    let mut window = Window::new(&[("breaks", BREAKS_ON_PRESS)]);
    window.frames(3);
    window.world_mut().scripts.reports();
    let woken = |window: &Window| {
        window
            .world()
            .wakes
            .load(std::sync::atomic::Ordering::SeqCst)
    };
    let before = woken(&window);
    window.rt.pointer_down(150.0, 100.0);
    window.frames(2);
    assert!(
        woken(&window) > before,
        "the tile broke while drawing and nothing woke its host to report it"
    );
    let reports = window.world_mut().scripts.reports();
    assert!(
        reports
            .iter()
            .any(|r| r.problem.as_deref().is_some_and(|p| p.contains("broke"))),
        "{reports:?}"
    );
}

const BREAKS_ON_PRESS: &str = r#"
local ui = require("@rune/ui")
local broken = false
return {
    render = function()
        if broken then error("broke") end
        return ui.drag({ w = "full", h = "full", onDrag = function() broken = true end }, {
            ui.box({ w = "full", h = "full" }),
        })
    end,
}
"#;

#[test]
fn a_forgotten_tile_is_reported_as_running_no_more() {
    let mut window = Window::new(&[("broken", "error('nope')")]);
    window.frames(2);
    let reports = window.world_mut().scripts.reports();
    assert!(
        reports
            .iter()
            .any(|r| r.tile == "broken" && r.problem.is_some()),
        "{reports:?}"
    );
    window.update(|w| {
        w.shown.clear();
        w.screens.clear();
        w.scripts.forget(&HashSet::new());
    });
    assert_eq!(
        window.world_mut().scripts.reports(),
        vec![Report {
            tile: "broken".into(),
            runs: false,
            problem: None,
            line: None,
            warnings: vec![],
        }]
    );
}

/// Saves again on the frame after each answer, and also on every timer.
const SAVES_ON: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local waits = false
attn.everyFrame(true)
task.spawn(function()
    while true do
        task.wait(0.05)
        store.put("ticks", "a", 1)
    end
end)
return {
    render = function() return ui.text("saves") end,
    frame = function()
        if not waits then
            waits = true
            task.spawn(function()
                store.put("items", "a", 1)
                waits = false
            end)
        end
    end,
}
"#;

fn saving(window: &mut Window) -> Vec<Called> {
    std::mem::take(&mut window.world_mut().called)
}

#[test]
fn a_hidden_screen_goes_on_saving_as_its_changes_are_saved_for_ten_seconds_at_most() {
    let mut window = Window::new(&[("saves", SAVES_ON)]);
    window.frames(2);
    window.update(|w| w.shown.clear());
    let mut hidden_s = 0.0;
    let mut last_saved_at = 0.0;
    while hidden_s < 15.0 {
        for call in saving(&mut window) {
            last_saved_at = hidden_s;
            window.update(|_| call.outcome.ok());
        }
        window.frames(1);
        hidden_s += FRAME;
    }
    assert!((9.0..=10.5).contains(&last_saved_at), "{last_saved_at}");
}

#[test]
fn a_hidden_screen_whose_changes_are_not_answered_runs_neither_its_frames_nor_its_timers() {
    let mut window = Window::new(&[("saves", SAVES_ON)]);
    window.frames(2);
    window.update(|w| w.shown.clear());
    window.frames(2);
    let unanswered = saving(&mut window);
    assert!(!unanswered.is_empty());
    let turns = window.stats("saves").turns;
    window.frames(120);
    assert_eq!(window.stats("saves").turns, turns);
    assert!(saving(&mut window).is_empty());
}

const STILL: &str = r#"
local ui = require("@rune/ui")
return {
    render = function()
        return ui.text("still")
    end,
}
"#;

#[test]
fn a_script_that_fails_reports_its_line_whether_it_does_not_parse_or_errs_when_it_runs() {
    let mut window = Window::new(&[
        (
            "unparsed",
            "local ui = require(\"@rune/ui\")\nreturn { render = function() return ui.text(\"x\" end }\n",
        ),
        (
            "erring",
            "local ui = require(\"@rune/ui\")\nlocal card = nil\nlocal title = card.title\nreturn { render = function() return ui.text(title) end }\n",
        ),
    ]);
    window.frames(2);
    let mut reports = window.world_mut().scripts.reports();
    reports.sort_by(|a, b| a.tile.cmp(&b.tile));
    let said: Vec<(&str, Option<u32>, bool)> = (reports.iter())
        .map(|r| {
            let at = format!("{}:{}:", world::SCREEN, r.line.unwrap_or_default());
            (
                r.tile.as_str(),
                r.line,
                r.problem.as_deref().is_some_and(|p| p.contains(&at)),
            )
        })
        .collect();
    assert_eq!(
        said,
        [("erring", Some(3), true), ("unparsed", Some(2), true)],
        "{reports:?}"
    );
}

const PRESS_FAILS: &str = r#"
local ui = require("@rune/ui")
local missing = nil
return {
    render = function()
        return ui.col({}, { ui.button({ label = "Count", onPress = function() return missing.count end }) })
    end,
}
"#;

const PRESS_COUNTS: &str = r#"
local ui = require("@rune/ui")
local count = 0
return {
    render = function()
        return ui.col({}, { ui.button({ label = "Count " .. count, onPress = function() count += 1 end }) })
    end,
}
"#;

fn press_the_button(window: &mut Window) {
    let [x, y, w, h] = window
        .rt
        .elements()
        .into_iter()
        .rfind(|e| e.rect[2] > 0.0 && e.rect[3] > 0.0)
        .expect("the button")
        .rect;
    window.rt.pointer_down(x + w / 2.0, y + h / 2.0);
    window.rt.pointer_up(x + w / 2.0, y + h / 2.0);
    window.frames(2);
}

fn repair(window: &mut Window, source: &str) -> Vec<Report> {
    window.update(|w| w.screens[0].2 = files(source));
    window.frames(2);
    window.world_mut().scripts.reports()
}

#[test]
fn an_error_in_a_callback_is_reported_while_the_tile_draws_on_and_clears_once_repaired() {
    let mut window = Window::new(&[("press", PRESS_FAILS)]);
    window.frames(2);
    let started = window.world_mut().scripts.reports();
    assert!(
        started.iter().all(|r| r.runs && r.problem.is_none()),
        "{started:?}"
    );

    press_the_button(&mut window);
    let said = window.rt.accessibility_json().to_string();
    assert!(said.contains("Count"), "the tile draws on: {said}");
    let reports = window.world_mut().scripts.reports();
    assert!(
        matches!(
            reports.as_slice(),
            [Report { tile, runs: true, problem: Some(problem), line: Some(6), .. }]
                if tile == "press" && problem.contains("attempt to index nil")
        ),
        "{reports:?}"
    );

    assert_eq!(
        repair(&mut window, PRESS_COUNTS),
        vec![Report {
            tile: "press".into(),
            runs: true,
            problem: None,
            line: None,
            warnings: vec![],
        }]
    );
    press_the_button(&mut window);
    assert_eq!(window.world_mut().scripts.reports(), vec![]);
}

#[test]
fn a_module_with_no_render_function_is_reported_and_clears_once_repaired() {
    let mut window = Window::new(&[("bare", "return { frame = function() end }")]);
    window.frames(2);
    let reports = window.world_mut().scripts.reports();
    assert!(
        matches!(
            reports.as_slice(),
            [Report { tile, problem: Some(problem), .. }]
                if tile == "bare" && problem.contains("render")
        ),
        "{reports:?}"
    );

    assert_eq!(
        repair(&mut window, STILL),
        vec![Report {
            tile: "bare".into(),
            runs: true,
            problem: None,
            line: None,
            warnings: vec![],
        }]
    );
}

fn label(text: &str) -> String {
    format!(
        r#"local ui = require("@rune/ui")
return {{ render = function() return ui.text("{text}") end }}"#
    )
}

fn shows(window: &Window, text: &str) -> bool {
    window.rt.accessibility_json().to_string().contains(text)
}

#[test]
fn each_edit_of_a_script_draws_the_edited_script() {
    let mut window = Window::new(&[("edited", &label("revision A"))]);
    window.frames(2);
    for revision in ["revision B", "revision C"] {
        window.update(|w| w.screens[0].2 = files(&label(revision)));
        window.frames(1);
        assert!(
            shows(&window, revision),
            "{}",
            window.rt.accessibility_json()
        );
    }
}

const STILL_TREE: &str = r##"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local cv = attn.canvas("c")
local at = ui.live(0, 0)
local x, renders = 0, 0
attn.everyFrame(true)
return {
    frame = function()
        x += 4
        at:set(x, 0)
        cv:clear()
        cv:circle(x + 10, 50, 8, "#ff0000")
        return x >= 40
    end,
    render = function()
        renders += 1
        return ui.col({ w = "full", h = "full" }, {
            ui.text(`renders {renders}`),
            ui.box({ key = "chip", w = 10, h = 10, fill = "#00ff00", offset = at }),
            ui.canvas({ key = "c", w = 200, h = 80 }),
        })
    end,
}
"##;

fn leftmost(window: &mut Window, colour: impl Fn([u8; 3]) -> bool) -> u32 {
    let pixels = window.rt.capture_subtree_pixels("root").expect("capture");
    let (w, h) = pixels.size();
    let rgba = pixels.rgba();
    (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let at = 4 * (y * w + x) as usize;
            colour([rgba[at], rgba[at + 1], rgba[at + 2]])
        })
        .map(|(x, _)| x)
        .min()
        .expect("the colour is on screen")
}

#[test]
fn a_frame_that_says_its_tree_is_unchanged_moves_live_values_and_canvases_without_a_render() {
    let green = |[r, g, b]: [u8; 3]| g > 200 && r < 60 && b < 60;
    let red = |[r, g, b]: [u8; 3]| r > 200 && g < 60 && b < 60;
    let said = |window: &Window| {
        let said = window.rt.accessibility_json().to_string();
        let at = said.find("renders ").expect("the render count");
        said[at..].split('"').next().unwrap_or_default().to_owned()
    };
    let mut window = Window::new(&[("still", STILL_TREE)]);
    window.frames(4);
    let (chip, ink) = (leftmost(&mut window, green), leftmost(&mut window, red));
    let (commits, text) = (window.rt.stats.commits, said(&window));
    window.frames(3);
    assert_eq!(
        window.rt.stats.commits, commits,
        "no frame committed a view"
    );
    window.update(|_| {});
    window.frames(1);
    assert_eq!(said(&window), text, "the tile did not render");
    assert!(leftmost(&mut window, green) > chip, "the chip moved");
    assert!(leftmost(&mut window, red) > ink, "the canvas drew again");
    window.frames(4);
    assert_ne!(said(&window), text, "a frame that returns true renders");
}
