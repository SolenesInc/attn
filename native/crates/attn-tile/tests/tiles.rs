#[allow(dead_code)]
mod world;

use std::collections::HashSet;

use attn_tile::{Ask, Data, Report};
use world::{Window, inline, tile};

const NEIGHBOR: &str = "motion";

fn beside_motion(name: &str) -> Window {
    Window::new(vec![(name, tile(name)), (NEIGHBOR, tile("motion"))])
}

#[test]
fn every_hostile_tile_ends_stopped_with_its_reason_and_its_neighbor_runs_on() {
    let hostile = [
        ("hostile-loop", "(watchdog)"),
        ("hostile-slow", "(watchdog)"),
        ("hostile-nodes", "(node limit)"),
        ("hostile-ops", "(draw limit)"),
        ("hostile-canvases", "(draw limit)"),
        ("hostile-state", "(state limit)"),
        ("builtin-clone", ""),
        ("builtin-concat", ""),
        ("builtin-fill", ""),
        ("builtin-pattern", ""),
        ("builtin-rep", ""),
        ("builtin-reverse", ""),
        ("builtin-sort", ""),
        ("builtin-sortonly", ""),
    ];
    let mut wrong = Vec::new();
    for (name, fence) in hostile {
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
                    "(state limit)",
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
                "{name}: stopped {:?}, reported {reported}; neighbor {neighbor:?}",
                stats.stopped
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn honest_reference_tiles_run_their_frames_with_no_strike() {
    for name in ["board", "motion", "game", "paint"] {
        let mut window = Window::new(vec![(name, tile(name))]);
        window.update(|w| w.update_ms = 2.0);
        window.frames(120);
        window.rt.pointer_down(150.0, 100.0);
        for step in 0..30 {
            window
                .rt
                .pointer_move(150.0 + step as f32 * 3.0, 100.0 + step as f32);
            window.frames(1);
        }
        window.rt.pointer_up(240.0, 130.0);
        window.frames(60);
        let stats = window.stats(name);
        let reports = window.world_mut().scripts.reports();
        assert!(
            stats.strikes == 0
                && stats.stopped.is_none()
                && reports.iter().all(|r| r.runs && r.problem.is_none()),
            "{name}: {stats:?} {reports:?}"
        );
        assert!(stats.entries > 0, "{name} ran no entry: {stats:?}");
    }
}

/// 10,000 steps take at most 0.4 ms of CPU on ai-sandbox with 44 busy threads on its 22 cores,
/// 20 times under the watchdog's cut, and still dwarf a light tile's frame.
const HEAVY: &str = r#"
local ui = require("@rune/ui")
local tile = require("@attn/tile")
tile.animate(true)
return {
    frame = function() local x = 0 for i = 1, 10000 do x += i % 7 end end,
    render = function() return ui.col({}, {}) end,
}
"#;

const LIGHT: &str = r#"
local ui = require("@rune/ui")
local tile = require("@attn/tile")
tile.animate(true)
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
    let mut window = Window::new(vec![("heavy", inline(HEAVY)), ("light", inline(LIGHT))]);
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
    let mut tiles = vec![("motion", tile("motion"))];
    let still: Vec<String> = (0..19).map(|i| format!("board-{i}")).collect();
    tiles.extend(still.iter().map(|name| (name.as_str(), tile("board"))));
    let mut window = Window::new(tiles);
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
local tile = require("@attn/tile")
local cv = tile.canvas("c")
for i = 0, 40 do cv:circle(-400 + i * 40, -300 + i * 30, 120, "#ff0000") end
return {
    render = function()
        return ui.col({ grow = 1, w = "full", h = "full", pad = 50 }, { ui.canvas({ key = "ink", draw = "c", w = 100, h = 60 }) })
    end,
}
"##;

#[test]
fn nothing_a_canvas_draws_paints_outside_its_box() {
    let mut window = Window::new(vec![
        ("left", inline(LIGHT)),
        ("spill", inline(SPILL)),
        ("right", inline(LIGHT)),
    ]);
    window.frames(3);
    let [x0, y0, w0, h0] = window
        .rt
        .elements()
        .into_iter()
        .find(|e| e.path.ends_with("/ink"))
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
        })
    end,
}
"#;

#[test]
fn a_host_can_ask_whether_a_point_is_on_something_the_tile_drags() {
    let mut window = Window::new(vec![("pad", inline(PAD))]);
    window.frames(2);
    let on = |x, y| {
        window
            .rt
            .element_at(x, y)
            .is_some_and(|p| attn_tile::drags(&p))
    };
    assert!(on(150.0, 50.0));
    assert!(!on(150.0, 150.0));
}

#[test]
fn the_names_a_script_can_use_change_only_on_purpose() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/names.txt");
    let held = std::fs::read_to_string(path).unwrap_or_default();
    let names = attn_tile::names().join("\n") + "\n";
    assert!(
        held == names,
        "the names a tile script can use changed. They are part of the view language: a name taken away \
         needs a new language version or the name kept. Write the new list to {path} on purpose.\n{names}"
    );
    let page = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../internal/viewlang/catalog/script.md"
    );
    let page = std::fs::read_to_string(page).unwrap_or_default();
    let unwritten: Vec<String> = attn_tile::names()
        .into_iter()
        .filter(|name| !page.contains(&format!("`{name}")))
        .collect();
    assert!(
        unwritten.is_empty(),
        "the script page of attn view guide does not say how to use {unwritten:?}"
    );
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
for name in store.read do
	table.insert(names, "Read." .. name)
end
for name in store.of("attn") do
	table.insert(names, "StoreOf." .. name)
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
            word.starts_with("List.") || word.starts_with("Read.") || word.starts_with("StoreOf.")
        })
        .collect();
    let missing: Vec<&&str> = (methods.iter())
        .filter(|name| !declared.iter().any(|d| d == **name))
        .collect();
    assert!(
        !methods.is_empty() && missing.is_empty(),
        "attn.d.luau declares none of {missing:?} (the runtime has {methods:?})"
    );
}

#[test]
fn one_slow_frame_costs_a_tile_no_more_than_a_turn() {
    let mut window = Window::new(vec![("light", inline(LIGHT))]);
    window.frames(2);
    window.update(|w| w.update_ms = 500.0);
    window.frames(1);
    window.update(|w| w.update_ms = 0.0);
    window.frames(60);
    let light = window.stats("light");
    assert!(light.skipped <= 1, "{light:?}");
}

const PRESS: &str = r#"
local ui = require("@rune/ui")
local tile = require("@attn/tile")
tile.canvas("c")
return {
    render = function()
        return ui.col({ grow = 1, w = "full", h = "full" }, {
            ui.canvas({ draw = "c", grow = 1, w = "full", onPointer = function()
                tile.run("go")
                tile.run("go")
            end }),
        })
    end,
}
"#;

fn runs(window: &Window) -> usize {
    window
        .world()
        .asked
        .iter()
        .filter(|a| matches!(a.ask, Ask::Run { .. }))
        .count()
}

#[test]
fn a_command_runs_once_from_a_press_and_never_from_hover() {
    let mut window = Window::new(vec![("pad", inline(PRESS))]);
    window.update(|w| w.given.commands = vec!["go".into()]);
    window.frames(2);
    for step in 0..10 {
        window.rt.pointer_move(100.0 + step as f32, 100.0);
        window.frames(1);
    }
    assert_eq!(runs(&window), 0, "hovering runs no command");
    window.rt.pointer_down(120.0, 100.0);
    window.rt.pointer_move(130.0, 100.0);
    window.frames(2);
    assert_eq!(runs(&window), 1, "a press runs one command");
}

#[test]
fn a_problem_found_while_drawing_wakes_a_host_that_draws_on_demand() {
    let mut window = Window::new(vec![("breaks", inline(BREAKS_ON_PRESS))]);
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
return function()
    if broken then error("broke") end
    return ui.drag({ w = "full", h = "full", onDrag = function() broken = true end }, {
        ui.box({ w = "full", h = "full" }),
    })
end
"#;

#[test]
fn a_forgotten_tile_is_reported_as_running_no_more() {
    let mut window = Window::new(vec![("broken", inline("error('nope')"))]);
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
        w.tiles.clear();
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

const STILL: &str = r#"
local ui = require("@rune/ui")
return {
    render = function(view)
        return ui.text(if view.reducedMotion then "motion reduced" else "motion full")
    end,
}
"#;

#[test]
fn a_tile_renders_with_the_windows_reduced_motion() {
    let mut window = Window::new(vec![("still", inline(STILL))]);
    window.frames(2);
    let said = window.rt.accessibility_json().to_string();
    assert!(said.contains("motion full"), "{said}");
    window.update(|w| w.given.reduced_motion = true);
    window.frames(2);
    let said = window.rt.accessibility_json().to_string();
    assert!(said.contains("motion reduced"), "{said}");
}

const ANIMATED: &str = r#"
local ui = require("@rune/ui")
local tile = require("@attn/tile")
local frames = 0
tile.animate(true)
return {
	frame = function() frames += 1 end,
	render = function() return ui.text(`{frames} frames`) end,
}
"#;

#[test]
fn a_tile_drawn_every_frame_takes_what_the_view_gives_only_when_it_changes() {
    let mut window = Window::new(vec![("spin", inline(ANIMATED))]);
    window.frames(30);
    assert_eq!(
        window.world().givens_taken.get(),
        1,
        "taken while unchanged"
    );
    window.update(|w| w.given.commands = vec!["go".into()]);
    window.frames(2);
    assert_eq!(
        window.world().givens_taken.get(),
        2,
        "not taken once changed"
    );
}

#[test]
fn a_script_that_fails_reports_its_line_whether_it_does_not_parse_or_errs_when_it_runs() {
    let mut window = Window::new(vec![
        (
            "unparsed",
            inline(
                "local ui = require(\"@rune/ui\")\nreturn function() return ui.text(\"x\" end\n",
            ),
        ),
        (
            "erring",
            inline(
                "local ui = require(\"@rune/ui\")\nlocal card = nil\nlocal title = card.title\nreturn function() return ui.text(title) end\n",
            ),
        ),
    ]);
    window.frames(2);
    let mut reports = window.world_mut().scripts.reports();
    reports.sort_by(|a, b| a.tile.cmp(&b.tile));
    let said: Vec<(&str, Option<u32>, bool)> = (reports.iter())
        .map(|r| {
            let at = format!("tile.luau:{}:", r.line.unwrap_or_default());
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
    window.update(|w| w.tiles[0].1 = inline(source));
    window.frames(2);
    window.world_mut().scripts.reports()
}

#[test]
fn an_error_in_a_callback_is_reported_while_the_tile_draws_on_and_clears_once_repaired() {
    let mut window = Window::new(vec![("press", inline(PRESS_FAILS))]);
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
    let mut window = Window::new(vec![("bare", inline("return { frame = function() end }"))]);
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

fn label(text: &str) -> attn_protocol::ViewPartScript {
    inline(&format!(
        r#"local ui = require("@rune/ui")
return {{ render = function() return ui.text("{text}") end }}"#
    ))
}

fn shows(window: &Window, text: &str) -> bool {
    window.rt.accessibility_json().to_string().contains(text)
}

#[test]
fn each_edit_of_a_script_draws_the_edited_script() {
    let mut window = Window::new(vec![("edited", label("revision A"))]);
    window.frames(2);
    for revision in ["revision B", "revision C"] {
        window.update(|w| w.tiles[0].1 = label(revision));
        window.frames(1);
        assert!(
            shows(&window, revision),
            "{}",
            window.rt.accessibility_json()
        );
    }
}

const SAVES_THEN_FAILS: &str = r#"
local tile = require("@attn/tile")
tile.setState("mode", "unfinished draft mode")
error("ordinary initialization error")
"#;

const READS_STATE: &str = r#"
local tile = require("@attn/tile")
local ui = require("@rune/ui")
local mode = tile.state("mode") or "default mode"
return { render = function() return ui.text(mode) end }
"#;

#[test]
fn a_restarted_script_starts_with_none_of_the_tile_state_a_failed_start_left() {
    let mut window = Window::new(vec![("state", inline(SAVES_THEN_FAILS))]);
    window.frames(2);
    let reports = window.world_mut().scripts.reports();
    assert!(
        reports.iter().any(|r| r
            .problem
            .as_deref()
            .is_some_and(|p| p.contains("ordinary initialization error"))),
        "{reports:?}"
    );
    window.update(|w| w.tiles[0].1 = inline(READS_STATE));
    window.frames(2);
    assert!(
        shows(&window, "default mode"),
        "{}",
        window.rt.accessibility_json()
    );
}

fn reads_at_start(caption: &str) -> attn_protocol::ViewPartScript {
    inline(&format!(
        r#"
local tile = require("@attn/tile")
local ui = require("@rune/ui")
local value = tile.value("label")
local answer = tile.answers().choice or "no answer"
return {{ render = function() return ui.text("{caption} " .. value .. " " .. answer) end }}
"#
    ))
}

#[test]
fn a_script_starts_with_what_the_view_gives_in_the_same_draw() {
    let mut window = Window::new(vec![]);
    window.update(|w| {
        w.given
            .values
            .insert("label".into(), Data::from("first value"));
        w.given
            .answers
            .insert("choice".into(), Data::from("first answer"));
        w.tiles.push(("inputs".into(), reads_at_start("fresh")));
        w.shown.insert("inputs".into());
    });
    window.frames(2);
    assert!(
        shows(&window, "fresh first value first answer"),
        "{}",
        window.rt.accessibility_json()
    );

    window.update(|w| {
        w.given
            .values
            .insert("label".into(), Data::from("second value"));
        w.given
            .answers
            .insert("choice".into(), Data::from("second answer"));
        w.tiles[0].1 = reads_at_start("edited");
    });
    window.frames(2);
    assert!(
        shows(&window, "edited second value second answer"),
        "{}",
        window.rt.accessibility_json()
    );
}

const STILL_TREE: &str = r##"
local ui = require("@rune/ui")
local tile = require("@attn/tile")
local cv = tile.canvas("c")
local at = ui.live(0, 0)
local x, renders = 0, 0
tile.animate(true)
return {
    frame = function()
        x += 4
        at:set(x, 0)
        cv:clear()
        cv:circle(x + 10, 50, 8, "#ff0000")
        if x < 40 then return false end
        return nil
    end,
    render = function()
        renders += 1
        return ui.col({ w = "full", h = "full" }, {
            ui.text(`renders {renders}`),
            ui.box({ key = "chip", w = 10, h = 10, fill = "#00ff00", offset = at }),
            ui.canvas({ key = "ink", draw = "c", w = 200, h = 80 }),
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
    let mut window = Window::new(vec![("still", inline(STILL_TREE))]);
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
    assert_ne!(
        said(&window),
        text,
        "a frame that returns anything else renders"
    );
}

#[test]
fn a_views_script_still_sets_the_look_of_attns_button_and_switch() {
    let mut window = Window::new(vec![(
        "styled",
        inline(
            r#"
local ui = require("@rune/ui")
return {
    render = function()
        return ui.col({}, {
            ui.button({ label = "Go", px = 24, opacity = 0.5 }),
            ui.switch({ label = "On", on = true, opacity = 0.5 }),
        })
    end,
}
"#,
        ),
    )]);
    window.frames(2);
    let reports = window.world_mut().scripts.reports();
    assert!(
        matches!(
            reports.as_slice(),
            [Report {
                runs: true,
                problem: None,
                ..
            }]
        ),
        "{reports:?}"
    );
}
