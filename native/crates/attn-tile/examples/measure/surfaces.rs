//! The surface renderer timed: a 4,000-node board drawn by the Rust walk (`ui.surface`) and
//! by a Luau screen that walks the same stored nodes itself, each change applied and drawn in one
//! frame, as the app applies module data on its drawing thread.

use std::rc::Rc;
use std::time::Duration;

use attn_tile::Data;
use attn_tile::store::Change;
use rune::{App, AppSpec, Cx, El, Env, Runtime, col};
use rune_luau::{Script, ScriptOptions, Sources};

use super::world::{FRAME, Window};
use super::{cpu_ms, quantile};

/// 4,000 nodes: the `NODES` fence in `attn-tile/src/fences.rs`.
const COLUMNS: usize = 8;
const CARDS: usize = 798;
const SIZE: (f32, f32) = (1600.0, 1000.0);
/// Cards a change picks from: the first six of each column, in view in a window 1,000 points
/// tall, so the change is drawn and laid out.
const IN_VIEW: usize = COLUMNS * 6;

const RUST: &str = r#"
local ui = require("@rune/ui")
return {
	render = function()
		return ui.col({ grow = 1 }, { ui.surface({ from = "board" }) })
	end,
}
"#;

/// The other way to draw a surface: a Luau module that keeps its own copy of the nodes, takes
/// each change, and builds the tree itself, a memo per node and the rows of a list column as they
/// come into view.
const LUAU: &str = r#"
local ui = require("@rune/ui")

local nodes = {}
local members = {}
local kids = {}
local versions = {}
local generation = 0

local function touch(id)
	while id ~= nil and id ~= "" do
		versions[id] = generation
		local node = nodes[id]
		id = node and node.parent
	end
	versions[""] = generation
end

local function place(id, parent)
	local set = members[parent]
	if set == nil then
		set = {}
		members[parent] = set
	end
	set[id] = true
	kids[parent] = nil
end

local function unplace(id, parent)
	local set = members[parent]
	if set ~= nil then
		set[id] = nil
	end
	kids[parent] = nil
end

local function put(path, value)
	generation += 1
	local id = path[4]
	if id == nil then
		nodes, members, kids, versions = {}, {}, {}, {}
		versions[""] = generation
		return
	end
	local before = nodes[id]
	local was = before and before.parent
	if was ~= nil then
		touch(was)
	end
	if #path == 4 then
		nodes[id] = value
	else
		local t = nodes[id]
		for i = 5, #path - 1 do
			t = t[path[i]]
		end
		t[path[#path]] = value
	end
	local after = nodes[id]
	if after == nil then
		unplace(id, was)
		versions[id] = nil
		return
	end
	if was ~= after.parent then
		if was ~= nil then
			unplace(id, was)
		end
		place(id, after.parent)
	elseif path[5] == "at" then
		kids[after.parent] = nil
	end
	touch(id)
end

local function children(id)
	local list = kids[id]
	if list ~= nil then
		return list
	end
	list = {}
	for child in members[id] or {} do
		table.insert(list, child)
	end
	table.sort(list, function(a, b)
		local x, y = nodes[a].at or "", nodes[b].at or ""
		if x ~= y then
			return x < y
		end
		return a < b
	end)
	kids[id] = list
	return list
end

local build

function build(view, id)
	return view:Memo(id, versions[id] or 0, function()
		local n = nodes[id]
		local p = n.p or {}
		if n.k == "col" and p.list then
			local ids = children(id)
			local rowVersions = {}
			for i, child in ids do
				rowVersions[i] = versions[child] or 0
			end
			return ui.col({ key = id, gap = 8 }, {
				ui.text(p.head or "", { size = 12, color = "text-2" }),
				ui.virtualList({
					key = id .. "/rows",
					count = #ids,
					estimatedRowHeight = 98.5,
					version = versions[id] or 0,
					rowVersions = rowVersions,
					rowKey = function(i) return ids[i] end,
					renderRow = function(i) return build(view, ids[i]) end,
					scrollY = false,
					gap = 8,
				}),
			})
		end
		local inner = {}
		for _, child in children(id) do
			table.insert(inner, build(view, child))
		end
		if n.k == "row" then
			return ui.row({ key = id, gap = 8 }, inner)
		elseif n.k == "col" then
			table.insert(inner, 1, ui.text(p.head or "", { size = 12, color = "text-2" }))
			return ui.col({ key = id, gap = 8 }, inner)
		elseif n.k == "card" then
			return ui.col({ key = id, gap = 6, pad = 10, fill = "elevated", border = "border", radius = 8 }, inner)
		elseif n.k == "text" then
			return ui.text(p.text or "", { key = id })
		elseif n.k == "badge" then
			return ui.text(p.text or "", { key = id, size = 12, px = 6, fill = "selected", radius = 99, color = "accent" })
		elseif n.k == "date" then
			return ui.text(p.value or "", { key = id, size = 12, color = "text-3" })
		elseif n.k == "check" then
			return ui.row({ key = id, gap = 6 }, { ui.text(if p.checked then "x" else "o", {}), ui.text(p.label or "", {}) })
		elseif n.k == "md" then
			return ui.text(p.text or "", { key = id })
		end
		return ui.text("", { key = id })
	end)
end

return {
	put = put,
	render = function(view)
		local roots = {}
		for _, id in children("") do
			table.insert(roots, build(view, id))
		end
		return ui.col({ grow = 1, scrollY = true }, roots)
	end,
}
"#;

/// A VM of its own may hold the whole surface, unlike a tile's (4 MB, 4,000 nodes a frame): the
/// modules timing's worker limits in `attn_tile::timing`'s whole-list mechanism.
const LUAU_ENTRY: Duration = Duration::from_secs(10);
const LUAU_MEMORY: usize = 512 << 20;
const LUAU_NODES: usize = 1 << 20;

struct Walked {
    script: Rc<Script>,
}

impl Walked {
    fn unused() -> Walked {
        unreachable!("the Luau walk's state comes from luau()")
    }
}

fn walked(walked: &Walked, cx: &mut Cx<Walked>) -> El {
    col()
        .key("luau")
        .grow(1.0)
        .child(walked.script.surface(cx, "render"))
}

/// Where a walk draws: a module screen with `ui.surface`, or the Luau walk's own VM.
enum Drawn {
    Tile(Box<Window>),
    Luau(Box<Runtime<Walked>>, Rc<Script>),
}

impl Drawn {
    fn rust() -> Drawn {
        Drawn::Tile(Box::new(Window::screens(
            &[("kanban", RUST)],
            SIZE,
            |world| world.scripts.show_surfaces(true),
        )))
    }

    fn luau() -> Drawn {
        let options = ScriptOptions::new()
            .time_limit(LUAU_ENTRY)
            .memory_limit(LUAU_MEMORY)
            .node_limit(LUAU_NODES);
        let script = Rc::new(Script::with_options(
            "walk",
            Sources::new().with("walk.luau", LUAU).entry("walk.luau"),
            options,
        ));
        if let Some(error) = script.error() {
            panic!("walk.luau: {}", error.message);
        }
        let state = Walked {
            script: script.clone(),
        };
        let spec = AppSpec::new("walk", SIZE, Walked::unused, walked);
        let rt = App::new(spec)
            .init(move || state)
            .headless_runtime(SIZE, Env::new(true, 1.0));
        Drawn::Luau(Box::new(rt), script)
    }

    fn apply(&mut self, changes: Vec<Change>) {
        match self {
            Drawn::Tile(window) => window.update(|world| world.scripts.apply(changes)),
            Drawn::Luau(rt, script) => {
                for change in changes {
                    let path = Data::List(change.path.into_iter().map(Data::String).collect());
                    script
                        .query("put", [path, change.value.unwrap_or_default()])
                        .unwrap_or_else(|e| panic!("put: {}", e.message));
                }
                rt.update(|_, _| {});
            }
        }
    }

    fn frame(&mut self) {
        match self {
            Drawn::Tile(window) => {
                window.rt.frame(FRAME);
            }
            Drawn::Luau(rt, script) => {
                script.begin_frame();
                rt.frame(FRAME);
            }
        }
    }

    /// The script time spent so far, in ms.
    fn script_ms(&self) -> f64 {
        match self {
            Drawn::Tile(window) => window.stats("kanban").script_ms,
            Drawn::Luau(_, script) => script.metrics().vm_time.as_secs_f64() * 1e3,
        }
    }

    fn stopped(&mut self) -> Option<String> {
        match self {
            Drawn::Tile(window) => {
                let mut problem = window.stats("kanban").stopped;
                window.update(|world| {
                    let reports = world.scripts.reports();
                    problem = problem
                        .take()
                        .or_else(|| reports.into_iter().find_map(|r| r.problem));
                });
                problem
            }
            Drawn::Luau(_, script) => script.error().map(|e| e.message).or_else(|| {
                let log = script.log();
                log.iter()
                    .rev()
                    .find(|line| line.level == rune_luau::LogLevel::Error)
                    .map(|line| line.message.clone())
            }),
        }
    }

    fn shown(&self) -> String {
        match self {
            Drawn::Tile(window) => window.rt.accessibility_json().to_string(),
            Drawn::Luau(rt, _) => rt.accessibility_json().to_string(),
        }
    }

    fn layout_nodes(&self) -> usize {
        match self {
            Drawn::Tile(window) => window.rt.stats.layout_nodes,
            Drawn::Luau(rt, _) => rt.stats.layout_nodes,
        }
    }
}

fn map(fields: &[(&str, Data)]) -> Data {
    Data::Map(
        fields
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect(),
    )
}

fn path(id: &str, rest: &[&str]) -> Vec<String> {
    ["kanban", "board", "nodes", id]
        .iter()
        .chain(rest)
        .map(|s| (*s).to_owned())
        .collect()
}

fn node(id: &str, kind: &str, parent: &str, at: &str, props: Data) -> Change {
    Change::put(
        path(id, &[]),
        map(&[
            ("k", Data::from(kind)),
            ("p", props),
            ("parent", Data::from(parent)),
            ("at", Data::from(at)),
        ]),
    )
}

fn column_of(card: usize) -> String {
    format!("col{}", card % COLUMNS)
}

fn board() -> Vec<Change> {
    let mut changes = vec![node("main", "row", "", "a", map(&[]))];
    for c in 0..COLUMNS {
        changes.push(node(
            &format!("col{c}"),
            "col",
            "main",
            &format!("a{c}"),
            map(&[
                ("head", Data::from(format!("Column {c}"))),
                ("drop", Data::from("move")),
                ("list", Data::Bool(true)),
            ]),
        ));
    }
    for n in 0..CARDS {
        let id = format!("c{n}");
        changes.push(node(
            &id,
            "card",
            &column_of(n),
            &format!("{n:05}"),
            map(&[
                ("drag", Data::Bool(true)),
                ("actions", map(&[("press", Data::from("open"))])),
            ]),
        ));
        changes.push(node(
            &format!("{id}.done"),
            "check",
            &id,
            "a",
            map(&[("actions", map(&[("change", Data::from("done"))]))]),
        ));
        changes.push(node(
            &format!("{id}.t"),
            "text",
            &id,
            "b",
            map(&[("text", Data::from(format!("Card {n}")))]),
        ));
        changes.push(node(
            &format!("{id}.tag"),
            "badge",
            &id,
            "c",
            map(&[("text", Data::from(format!("tag{}", n % 5)))]),
        ));
        changes.push(node(
            &format!("{id}.due"),
            "date",
            &id,
            "d",
            map(&[("value", Data::from("2027-03-01"))]),
        ));
    }
    changes.push(node(
        "log",
        "md",
        "main",
        "0",
        map(&[("text", Data::from("# Log"))]),
    ));
    changes
}

fn log(lines: usize) -> String {
    let mut text = String::from("# Log\n");
    for i in 0..lines {
        text.push_str(&format!("- step {i}: **built** the `thing` and moved on\n"));
    }
    text
}

/// One change applied and drawn: the walk's time (applying the change and the walk's script
/// entries, which the 1 ms limit for one changed node of a 4,000-node surface applies to) and
/// the whole frame's.
fn step(drawn: &mut Drawn, changes: Vec<Change>) -> (f64, f64) {
    let before = drawn.script_ms();
    let mut apply = 0.0;
    let frame = cpu_ms(|| {
        apply = cpu_ms(|| drawn.apply(changes));
        drawn.frame();
    });
    (apply + drawn.script_ms() - before, frame)
}

fn settle(drawn: &mut Drawn) {
    for _ in 0..600 {
        drawn.frame();
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Case {
    OneChanges,
    FirstLoad,
    CardMoves,
    MdGrows,
}

impl Case {
    const ALL: [Case; 4] = [
        Case::OneChanges,
        Case::FirstLoad,
        Case::CardMoves,
        Case::MdGrows,
    ];

    fn title(self) -> &'static str {
        match self {
            Case::OneChanges => "1. One node of 4,000 changes",
            Case::FirstLoad => "2. First load of 4,000 nodes",
            Case::CardMoves => "3. A card moves between two columns",
            Case::MdGrows => "4. An md node grows a line",
        }
    }
}

fn changes(case: Case, rep: usize, columns: &mut [usize]) -> Vec<Change> {
    match case {
        Case::OneChanges => {
            let n = rep % IN_VIEW;
            vec![Change::put(
                path(&format!("c{n}.t"), &["p", "text"]),
                Data::from(format!("Card {n} edited {rep}")),
            )]
        }
        Case::FirstLoad => board(),
        Case::CardMoves => {
            let n = rep % IN_VIEW;
            columns[n] = (columns[n] + 1) % COLUMNS;
            vec![
                Change::put(
                    path(&format!("c{n}"), &["parent"]),
                    Data::from(format!("col{}", columns[n])),
                ),
                Change::put(
                    path(&format!("c{n}"), &["at"]),
                    Data::from(format!("{:05}", (n * 7919) % CARDS)),
                ),
            ]
        }
        Case::MdGrows => vec![Change::put(
            path("log", &["p", "text"]),
            Data::from(log(rep + 1)),
        )],
    }
}

struct Line {
    case: Case,
    walk: &'static str,
    walks: Vec<f64>,
    frames: Vec<f64>,
    mounted: usize,
    stopped: Option<String>,
}

fn run(walk: &'static str, open: fn() -> Drawn, case: Case, reps: usize) -> Line {
    let mut drawn = open();
    settle(&mut drawn);
    drawn.apply(board());
    settle(&mut drawn);
    let mut columns: Vec<usize> = (0..CARDS).map(|n| n % COLUMNS).collect();
    let (mut walks, mut frames) = (Vec::with_capacity(reps), Vec::with_capacity(reps));
    for rep in 0..reps {
        if drawn.stopped().is_some() {
            break;
        }
        if case == Case::FirstLoad {
            drawn.apply(vec![Change::remove(vec!["kanban".into()])]);
            settle(&mut drawn);
        }
        let changes = changes(case, rep, &mut columns);
        let (walk, frame) = step(&mut drawn, changes);
        walks.push(walk);
        frames.push(frame);
        if case == Case::FirstLoad {
            settle(&mut drawn);
        }
    }
    let shown = drawn.shown();
    let expected = match case {
        Case::OneChanges => format!("edited {}", reps - 1),
        Case::MdGrows => format!("step {}", reps - 1),
        _ => "Column 0".to_owned(),
    };
    let stopped = drawn.stopped();
    if stopped.is_none() && frames.len() == reps {
        assert!(
            shown.contains(&expected),
            "{walk}, {}: the last change is not drawn",
            case.title()
        );
    }
    Line {
        case,
        walk,
        walks,
        frames,
        mounted: drawn.layout_nodes(),
        stopped,
    }
}

pub fn surfaces(reps: usize) {
    let machine = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
    println!(
        "\n## A surface of 4,000 nodes, drawn\n\n{machine}. {reps} reps a case. A board of {COLUMNS} columns marked `list` and {CARDS} cards, each a card, a check, a text, a badge and a date, and one md node, in a {} x {} window. Each sample is CPU time of the drawing thread in ms. Walk: applying the change to module data plus the screen's script entries, which hold the walk (what the 1 ms limit for one changed node of a 4,000-node surface applies to). Frame: the whole step, the walk with Rune's commit, layout and paint lists of the rows in view. Layout nodes: what the last frame laid out.\n",
        SIZE.0, SIZE.1
    );
    println!(
        "| Case | Walk | Walk p50 | Walk p99 | Frame p50 | Frame p99 | Frame worst | Layout nodes | Samples | Stopped |\n|---|---|---|---|---|---|---|---|---|---|"
    );
    for case in Case::ALL {
        for (walk, open) in [
            ("Rust (ui.surface)", Drawn::rust as fn() -> Drawn),
            ("Luau, own VM", Drawn::luau),
        ] {
            eprintln!("surface {} {walk}", case.title());
            let line = run(walk, open, case, reps);
            println!(
                "| {} | {} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {} | {} | {} |",
                line.case.title(),
                line.walk,
                quantile(&line.walks, 0.5),
                quantile(&line.walks, 0.99),
                quantile(&line.frames, 0.5),
                quantile(&line.frames, 0.99),
                quantile(&line.frames, 1.0),
                line.mounted,
                line.frames.len(),
                line.stopped
                    .unwrap_or_else(|| "no".into())
                    .replace('|', "/"),
            );
        }
    }
}
