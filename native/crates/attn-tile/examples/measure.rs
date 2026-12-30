#![expect(
    clippy::print_stdout,
    reason = "benchmark example prints markdown tables to stdout"
)]

//! Measures attn-tile on a windowless runtime: script time a frame for each example module, an animated neighbor beside each hostile tile, 20 animated
//! tiles with and without their accounts, canvas operations, and a hidden tile's CPU.
//!
//!     cargo run --release -p attn-tile --example measure -- [frames|hostile|slow|twenty|desktop|ops|hidden|list|shipped|nested|surface|cards]... [--reps N]
//!
//! "update" is the drawing thread's CPU time for one `Runtime::frame`: poll, scripts, view,
//! commit, layout and paint lists, before any GPU work. It is fed back to the tiles' accounts as
//! the app does.
//!
//! `list` and `nested` time module code at 1,000 sessions and at 200 chats of 50 messages
//! (`attn_tile::timing`), each case at least `--reps` times (1,000 by default). `surface` times a
//! 4,000-node surface drawn by `ui.surface` beside a Luau screen that walks the same nodes.
//! `cards` scrolls a chat of 200 and of 1,000 entries, every tenth a card, with one script for
//! each card and with one script for every card.

#[path = "../tests/world/mod.rs"]
#[expect(
    dead_code,
    reason = "shared test harness module; measure only uses a subset"
)]
mod world;

#[path = "measure/surfaces.rs"]
mod surfaces;

#[path = "measure/cards.rs"]
mod cards;

use world::{FRAME, Window, example, hostile};

fn cpu_ms(f: impl FnOnce()) -> f64 {
    let mark = rune::thread_cpu_mark();
    f();
    mark.and_then(rune::thread_cpu_since)
        .map_or(f64::NAN, |ns| ns / 1e6)
}

fn frame(window: &mut Window) -> f64 {
    let ms = cpu_ms(|| {
        window.rt.frame(FRAME);
    });
    window.world_mut().update_ms = ms;
    ms
}

fn quantile(values: &[f64], q: f64) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted
        .get(((sorted.len() as f64 - 1.0) * q).round() as usize)
        .copied()
        .unwrap_or(f64::NAN)
}

fn drag_point(window: &Window, cell: (f32, f32)) -> Option<(f32, f32)> {
    (1..12)
        .flat_map(|i| (1..12).map(move |j| (cell.0 * i as f32 / 12.0, cell.1 * j as f32 / 12.0)))
        .find(|&(x, y)| {
            window
                .rt
                .element_at(x, y)
                .is_some_and(|p| attn_tile::drags(&p))
        })
}

const OPEN: (f32, f32) = (900.0, 600.0);
const FRAMES: usize = 600;

fn frames() {
    println!(
        "## Example modules, each open alone ({} x {}, {FRAMES} frames, a drag every second: on what it drags, else from its middle)\n",
        OPEN.0, OPEN.1
    );
    println!(
        "| Tile | Script a frame, ms | Worst entry, ms | Update p50 / p99, ms | Start, ms | Most memory, KB | Most nodes a frame | Skipped / strikes |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    for name in ["board", "motion", "game", "paint"] {
        let mut window = Window::sized(&[(name, &example(name))], OPEN);
        frame(&mut window);
        let grab = drag_point(&window, OPEN);
        let press = grab.unwrap_or((OPEN.0 / 2.0, OPEN.1 / 2.0));
        let before = window.stats(name).script_ms;
        let (mut updates, mut memory, mut nodes) = (Vec::new(), 0, 0);
        for i in 0..FRAMES {
            let (x, y) = press;
            match i % 60 {
                0 => window.rt.pointer_down(x, y),
                1..40 => window
                    .rt
                    .pointer_move(x + (i % 60) as f32 * 4.0, y + (i % 60) as f32 * 2.0),
                40 => window.rt.pointer_up(x + 160.0, y + 80.0),
                _ => {}
            }
            updates.push(frame(&mut window));
            let stats = window.stats(name);
            memory = memory.max(stats.memory);
            nodes = nodes.max(stats.nodes);
        }
        let stats = window.stats(name);
        println!(
            "| {name}{} | {:.2} | {:.2} | {:.1} / {:.1} | {:.1} | {} | {nodes} | {} / {} |",
            if grab.is_some() { " (dragged)" } else { "" },
            (stats.script_ms - before) / FRAMES as f64,
            stats.worst_entry_ms,
            quantile(&updates, 0.5),
            quantile(&updates, 0.99),
            stats.start_ms,
            memory / 1024,
            stats.skipped,
            stats.strikes,
        );
    }
}

const HOSTILE: [&str; 14] = [
    "hostile-loop",
    "hostile-pcall",
    "hostile-slow",
    "hostile-nodes",
    "hostile-ops",
    "hostile-canvases",
    "builtin-clone",
    "builtin-concat",
    "builtin-fill",
    "builtin-pattern",
    "builtin-rep",
    "builtin-reverse",
    "builtin-sort",
    "builtin-sortonly",
];

fn beside_hostile() {
    println!("\n## Each hostile tile beside an animated Motion tile (240 frames)\n");
    println!(
        "| Hostile tile | Stopped at frame | Why | Its worst entry, ms | Neighbor's worst update, ms | Neighbor's turns of 240 / skipped |"
    );
    println!("|---|---|---|---|---|---|");
    for name in HOSTILE {
        let mut window = Window::new(&[(name, &hostile(name)), ("motion", &example("motion"))]);
        let (mut worst, mut stopped_at) = (0.0f64, None);
        frame(&mut window);
        let turns = window.stats("motion").turns;
        for i in 0..240 {
            worst = worst.max(frame(&mut window));
            if stopped_at.is_none() && window.stats(name).stopped.is_some() {
                stopped_at = Some(i + 1);
            }
        }
        let (stats, neighbor) = (window.stats(name), window.stats("motion"));
        println!(
            "| {name} | {} | {} | {:.1} | {worst:.1} | {} / {} |",
            stopped_at.map_or("never".into(), |i| i.to_string()),
            stats.stopped.unwrap_or_default().replace('|', "/"),
            stats.worst_entry_ms,
            neighbor.turns - turns,
            neighbor.skipped,
        );
    }
}

/// A tile that animates and takes `steps` loop turns to render.
fn slow_render(steps: usize) -> String {
    format!(
        r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local n = 0
attn.everyFrame(true)
return {{
    frame = function() n += 1 return true end,
    render = function()
        local x = 0
        for i = 1, {steps} do x += i % 7 end
        return ui.text(`{{n}} {{x}}`)
    end,
}}
"#
    )
}

fn steps_a_ms() -> f64 {
    const STEPS: usize = 200_000;
    let mut window = Window::new(&[("slow", &slow_render(STEPS))]);
    frame(&mut window);
    let costs: Vec<f64> = (0..60)
        .map(|_| {
            let before = window.stats("slow").script_ms;
            frame(&mut window);
            window.world_mut().update_ms = 0.0;
            window.stats("slow").script_ms - before
        })
        .collect();
    STEPS as f64 / quantile(&costs, 0.5)
}

/// What a slow tile costs the window: a frame that takes longer than a display's holds up the next
/// ones, so the clock goes on by the display frames each one takes.
fn slow() {
    let rate = steps_a_ms();
    println!(
        "\n## A tile that animates, by what its render takes, beside Motion ({FRAMES} frames)\n"
    );
    println!(
        "| Render, ms | Frame p50 / p90 / worst, ms | Frames a second | Time in frames over 16.7 ms | Its draws a second | Motion's turns a second | Its CPU until stopped, ms | Stopped |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    let kinds = [2.0, 6.0, 20.0, 40.0]
        .map(|ms| (format!("{ms}"), slow_render((ms * rate) as usize)))
        .into_iter()
        .chain(
            ["hostile-loop", "hostile-pcall"]
                .map(|name| (format!("never ({name})"), hostile(name))),
        );
    for (name, script) in kinds {
        let mut window = Window::new(&[("slow", &script), ("motion", &example("motion"))]);
        let (mut frames, mut late_s, mut clock) = (Vec::new(), 0.0, 0.0);
        let mut dt = FRAME;
        for _ in 0..FRAMES {
            let ms = cpu_ms(|| {
                window.rt.frame(dt);
            });
            window.world_mut().update_ms = ms;
            dt = (ms / 1e3 / FRAME).ceil().max(1.0) * FRAME;
            clock += dt;
            if dt > FRAME * 1.5 {
                late_s += dt;
            }
            frames.push(ms);
        }
        let (stats, motion) = (window.stats("slow"), window.stats("motion"));
        println!(
            "| {name} | {:.1} / {:.1} / {:.1} | {:.0} | {:.0}% | {:.1} | {:.0} | {} | {} |",
            quantile(&frames, 0.5),
            quantile(&frames, 0.9),
            quantile(&frames, 1.0),
            FRAMES as f64 / clock,
            100.0 * late_s / clock,
            stats.turns as f64 / clock,
            motion.turns as f64 / clock,
            stats
                .stopped
                .as_ref()
                .map_or("-".into(), |_| format!("{:.0}", stats.script_ms)),
            stats.stopped.as_ref().map_or("no", |_| "yes"),
        );
    }
}

fn twenty() {
    println!("\n## 20 animated tiles (300 x 200 each, 600 frames after 60)\n");
    println!(
        "| Tiles | Accounts | Update p50 / p99 / mean, ms | Turns a second per tile, mean / least |"
    );
    println!("|---|---|---|---|");
    for (kind, script) in [
        ("Motion", example("motion")),
        ("Swarm of 4,000 circles", circles(4_000)),
    ] {
        for charged in [false, true] {
            let names: Vec<String> = (0..20).map(|i| format!("tile-{i}")).collect();
            let screens: Vec<_> = (names.iter())
                .map(|n| (n.as_str(), script.as_str()))
                .collect();
            let mut window = Window::new(&screens);
            let run = |window: &mut Window| {
                let ms = cpu_ms(|| {
                    window.rt.frame(FRAME);
                });
                window.world_mut().update_ms = if charged { ms } else { 0.0 };
                ms
            };
            for _ in 0..60 {
                run(&mut window);
            }
            let before: Vec<u64> = names.iter().map(|n| window.stats(n).turns).collect();
            let updates: Vec<f64> = (0..FRAMES).map(|_| run(&mut window)).collect();
            let rates: Vec<f64> = names
                .iter()
                .zip(before)
                .map(|(n, b)| (window.stats(n).turns - b) as f64 / (FRAMES as f64 * FRAME))
                .collect();
            println!(
                "| {kind} | {} | {:.1} / {:.1} / {:.1} | {:.0} / {:.0} |",
                if charged {
                    "charged the measured update"
                } else {
                    "not charged (update fed as 0)"
                },
                quantile(&updates, 0.5),
                quantile(&updates, 0.99),
                updates.iter().sum::<f64>() / updates.len() as f64,
                rates.iter().sum::<f64>() / rates.len() as f64,
                rates.iter().copied().fold(f64::INFINITY, f64::min),
            );
        }
    }
}

const DESKTOPS: [(&str, usize, usize); 5] = [
    ("Motion", 1, 0),
    ("Motion", 5, 0),
    ("Motion", 20, 0),
    ("Motion", 1, 19),
    ("Swarm of 4,000 circles", 20, 0),
];

fn desktop() {
    println!(
        "\n## Animated tiles on one desktop, beside idle Board tiles (300 x 200 each, {FRAMES} frames after 60)\n"
    );
    println!(
        "| Animated | Idle boards | Update p50 / p99 / mean, ms, not charged | Scripts / renders / Rune, ms a frame | Commits a frame | Update p50 / p99 / mean, ms, charged | Turns a second per animated tile, charged, mean / least |"
    );
    println!("|---|---|---|---|---|---|---|");
    for (kind, animated, idle) in DESKTOPS {
        let script = if kind == "Motion" {
            example("motion")
        } else {
            circles(4_000)
        };
        let board = example("board");
        let moving: Vec<String> = (0..animated).map(|i| format!("tile-{i}")).collect();
        let still: Vec<String> = (0..idle).map(|i| format!("idle-{i}")).collect();
        let screens: Vec<_> = (moving.iter().map(|n| (n.as_str(), script.as_str())))
            .chain(still.iter().map(|n| (n.as_str(), board.as_str())))
            .collect();
        let mut cells = Vec::new();
        let mut rates = Vec::new();
        for charged in [false, true] {
            let mut window = Window::new(&screens);
            let run = |window: &mut Window| {
                let ms = cpu_ms(|| {
                    window.rt.frame(FRAME);
                });
                window.world_mut().update_ms = if charged { ms } else { 0.0 };
                ms
            };
            for _ in 0..60 {
                run(&mut window);
            }
            let before: Vec<u64> = moving.iter().map(|n| window.stats(n).turns).collect();
            let (poll, view, commits) = (
                window.world().poll_ms.get(),
                window.world().view_ms.get(),
                window.rt.stats.commits,
            );
            let updates: Vec<f64> = (0..FRAMES).map(|_| run(&mut window)).collect();
            let n = FRAMES as f64;
            let mean = updates.iter().sum::<f64>() / n;
            cells.push(format!(
                "{:.2} / {:.2} / {mean:.2}",
                quantile(&updates, 0.5),
                quantile(&updates, 0.99),
            ));
            if !charged {
                let poll = (window.world().poll_ms.get() - poll) / n;
                let view = (window.world().view_ms.get() - view) / n;
                cells.push(format!("{poll:.2} / {view:.2} / {:.2}", mean - poll - view));
                cells.push(format!(
                    "{:.2}",
                    (window.rt.stats.commits - commits) as f64 / n
                ));
            }
            rates = moving
                .iter()
                .zip(before)
                .map(|(n, b)| (window.stats(n).turns - b) as f64 / (FRAMES as f64 * FRAME))
                .collect();
        }
        println!(
            "| {animated} {kind} | {idle} | {} | {:.0} / {:.0} |",
            cells.join(" | "),
            rates.iter().sum::<f64>() / rates.len() as f64,
            rates.iter().copied().fold(f64::INFINITY, f64::min),
        );
    }
}

fn circles(n: usize) -> String {
    format!(
        r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local cv = attn.canvas("c")
local N = {n}
local buf = buffer.create(N * 16)
local t = 0
attn.everyFrame(true)
return {{
    frame = function(dt)
        t += dt
        for i = 0, N - 1 do
            buffer.writef32(buf, i * 16, (i * 7 + t * 60) % 900)
            buffer.writef32(buf, i * 16 + 4, (i * 13) % 600)
            buffer.writef32(buf, i * 16 + 8, 2)
            buffer.writeu32(buf, i * 16 + 12, 0x33ccffff)
        end
        cv:clear()
        cv:circles(buf, N)
        return false
    end,
    render = function() return ui.col({{ grow = 1, w = "full", h = "full" }}, {{ ui.canvas({{ key = "c", grow = 1, w = "full" }}) }}) end,
}}
"#
    )
}

fn ops() {
    println!(
        "\n## Moving circles on one canvas ({} x {}, 300 frames)\n",
        OPEN.0, OPEN.1
    );
    println!("| Circles | Script a frame, ms | Update p50 / p99, ms | Most memory, KB | Stopped |");
    println!("|---|---|---|---|---|");
    for n in [4_000, 20_000, 48_000, 50_001] {
        let mut window = Window::sized(&[("swarm", &circles(n))], OPEN);
        frame(&mut window);
        let before = window.stats("swarm").script_ms;
        let mut memory = 0;
        let updates: Vec<f64> = (0..300)
            .map(|_| {
                let ms = frame(&mut window);
                memory = memory.max(window.stats("swarm").memory);
                ms
            })
            .collect();
        let stats = window.stats("swarm");
        println!(
            "| {n} | {:.2} | {:.1} / {:.1} | {} | {} |",
            (stats.script_ms - before) / 300.0,
            quantile(&updates, 0.5),
            quantile(&updates, 0.99),
            memory / 1024,
            stats
                .stopped
                .unwrap_or_else(|| "no".into())
                .replace('|', "/"),
        );
    }
}

fn sixty_seconds(window: &mut Window) -> (usize, f64) {
    let start = window.rt.wake_deadline().unwrap_or(0.0);
    let (mut clock, mut frames) = (start, 0);
    let ms = cpu_ms(|| {
        while let Some(at) = window.rt.wake_deadline().filter(|at| *at < start + 60.0) {
            let dt = (at - clock).max(FRAME);
            window.rt.frame(dt);
            clock += dt;
            frames += 1;
        }
    });
    (frames, ms)
}

fn hidden() {
    println!("\n## The tile that draws every frame, over 60 s of the app's clock\n");
    println!("| Tile | Frames the app drew | Drawing thread CPU, ms | Tile entries |");
    println!("|---|---|---|---|");
    for shown in [true, false] {
        let mut window = Window::new(&[("hidden", &hostile("hidden"))]);
        window.frames(120);
        if !shown {
            window.update(|w| w.shown.clear());
            window.frames(1);
        }
        let entries = window.stats("hidden").entries;
        let (frames, ms) = sixty_seconds(&mut window);
        println!(
            "| {} | {frames} | {ms:.1} | {} |",
            if shown { "shown" } else { "hidden" },
            window.stats("hidden").entries - entries
        );
    }
}

fn modules(
    sidebars: &[attn_tile::timing::Sidebar],
    cases: &[attn_tile::timing::Case],
    reps: usize,
) {
    let report = attn_tile::timing::run_on(sidebars, cases, reps, &mut |case| {
        eprintln!("timing {case}")
    });
    let machine = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
    println!("\n{}", report.markdown(&machine));
}

fn main() {
    let mut asked: Vec<String> = std::env::args().skip(1).collect();
    let reps = match asked.iter().position(|a| a == "--reps") {
        Some(at) => {
            let n = asked
                .get(at + 1)
                .and_then(|n| n.parse().ok())
                .unwrap_or(1_000);
            asked.drain(at..(at + 2).min(asked.len()));
            n
        }
        None => 1_000,
    };
    let all = asked.is_empty();
    let run = |name: &str| all || asked.iter().any(|a| a == name);
    if asked.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "measure [frames|hostile|slow|twenty|desktop|ops|hidden|list|shipped|nested|surface|cards]... [--reps N]: prints markdown tables; no section runs all"
        );
        return;
    }
    if run("frames") {
        frames();
    }
    if run("hostile") {
        beside_hostile();
    }
    if run("slow") {
        slow();
    }
    if run("twenty") {
        twenty();
    }
    if run("desktop") {
        desktop();
    }
    if run("ops") {
        ops();
    }
    if run("hidden") {
        hidden();
    }
    if run("surface") {
        surfaces::surfaces(reps);
    }
    if run("cards") {
        cards::cards();
    }
    use attn_tile::timing::{Case, Sidebar};
    let sidebars: Vec<Sidebar> = [(Sidebar::Copy, "list"), (Sidebar::Shipped, "shipped")]
        .into_iter()
        .filter(|(_, name)| run(name))
        .map(|(sidebar, _)| sidebar)
        .collect();
    let cases: Vec<Case> = Case::ALL
        .into_iter()
        .filter(|c| match c {
            Case::Nested => run("nested"),
            _ => !sidebars.is_empty(),
        })
        .collect();
    if !cases.is_empty() {
        modules(&sidebars, &cases, reps);
    }
}
