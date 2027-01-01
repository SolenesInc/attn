//! Module-code timing at 1,000 sessions: the cases of the `measure` example's `list`, `shipped`
//! and `nested` sections and of the phone's timing screen. attn holds the data, a module orders
//! and draws it.

mod clock;
pub mod fixture;
mod gc;
pub(crate) mod luau;
mod whole;

use rune_luau::Data;

use crate::fences;
use crate::store::Change;
use luau::Vm;
use whole::{Whole, Worker};

/// Rows a sidebar shows at once: 1,100 points of 28-point rows on the Mac.
pub const VIEW: usize = 40;
/// Rows that come into view in one frame of brisk scrolling: about 80 points a frame.
pub const SCROLL_ROWS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    OneChanges,
    EveryItemReads,
    FirstLoad,
    Scrolling,
    Nested,
    FilterKey,
}

impl Case {
    pub const ALL: [Case; 6] = [
        Case::OneChanges,
        Case::EveryItemReads,
        Case::FirstLoad,
        Case::Scrolling,
        Case::Nested,
        Case::FilterKey,
    ];

    /// The cases a change touches every item in, which attn places a slice at a time.
    pub const SLICED: [Case; 3] = [Case::EveryItemReads, Case::FirstLoad, Case::FilterKey];

    pub fn title(self) -> &'static str {
        match self {
            Case::OneChanges => "1. One session changes",
            Case::EveryItemReads => "2. A value every item reads changes",
            Case::FirstLoad => "3. First load of 1,000",
            Case::Scrolling => "4. Scrolling, 3 rows a frame",
            Case::Nested => "5. Nested: one message arrives",
            Case::FilterKey => "6. One keystroke in the filter",
        }
    }
}

/// The Sessions list the session cases run over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sidebar {
    /// The timing child's own copy of the order rule, `sessions.luau`.
    Copy,
    /// The shipped Sessions sidebar screen, `internal/modules/builtin/sessions`, with every list it keeps.
    Shipped,
}

const SHIPPED: [(&str, &str); 6] = [
    (
        "sessions.luau",
        include_str!("../../../../../internal/modules/builtin/sessions/sessions.luau"),
    ),
    (
        "rules.luau",
        include_str!("../../../../../internal/modules/builtin/sessions/rules.luau"),
    ),
    (
        "desktops.luau",
        include_str!("../../../../../internal/modules/builtin/sessions/desktops.luau"),
    ),
    (
        "groups.luau",
        include_str!("../../../../../internal/modules/builtin/sessions/groups.luau"),
    ),
    (
        "tree.luau",
        include_str!("../../../../../internal/modules/builtin/sessions/tree.luau"),
    ),
    (
        "row.luau",
        include_str!("../../../../../internal/modules/builtin/sessions/row.luau"),
    ),
];

impl Sidebar {
    pub fn mechanism(self) -> &'static str {
        match self {
            Sidebar::Copy => "tracked order",
            Sidebar::Shipped => "shipped list",
        }
    }

    fn vm(self) -> Vm {
        match self {
            Sidebar::Copy => Vm::new("sessions", include_str!("sessions.luau"), fixture::NOW),
            Sidebar::Shipped => Vm::module("sessions", "sessions.luau", &SHIPPED, fixture::NOW),
        }
    }

    fn load(self) -> Vec<Change> {
        match self {
            Sidebar::Copy => fixture::sessions_load(),
            Sidebar::Shipped => fixture::shipped_load(),
        }
    }

    fn roots(self) -> &'static [&'static str] {
        match self {
            Sidebar::Copy => &["attn"],
            Sidebar::Shipped => &["attn", "sessions"],
        }
    }

    fn runs(self, case: Case) -> bool {
        match case {
            Case::Nested => false,
            Case::FilterKey => self == Sidebar::Shipped,
            _ => true,
        }
    }

    fn every_item_reads(self, rep: usize) -> Change {
        match self {
            Sidebar::Copy => fixture::every_item_reads(rep),
            Sidebar::Shipped => fixture::view_roles(rep),
        }
    }
}

/// Where the time of one step went, in milliseconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct Spent {
    pub order: f64,
    pub render: f64,
    pub row: f64,
    pub native: f64,
}

impl std::ops::AddAssign for Spent {
    fn add_assign(&mut self, other: Spent) {
        self.order += other.order;
        self.render += other.render;
        self.row += other.row;
        self.native += other.native;
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Sample {
    total: f64,
    spent: Spent,
    gc: gc::Seen,
    worker: Option<(f64, f64, f64, gc::Seen)>,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub case: Case,
    pub mechanism: &'static str,
    pub reps: usize,
    pub median: f64,
    pub p99: f64,
    pub worst: f64,
    pub order: f64,
    pub render: f64,
    pub row: f64,
    pub native: f64,
    pub gc: f64,
    pub gc_worst_step: f64,
    pub worker: Option<WorkerLine>,
}

#[derive(Clone, Debug)]
pub struct WorkerLine {
    pub median: f64,
    pub p99: f64,
    pub worst: f64,
    pub taking_in: f64,
    pub latency_p99: f64,
    pub gc_worst_step: f64,
}

/// One sliced case: every turn of placing a change that touches every item, each turn placing
/// until it spent the tile's slice and building the rows in view that moved.
#[derive(Clone, Debug)]
pub struct Turns {
    pub case: Case,
    pub mechanism: &'static str,
    pub changes: usize,
    pub turns: usize,
    pub median: f64,
    pub p99: f64,
    pub worst: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub lines: Vec<Line>,
    pub turns: Vec<Turns>,
    pub memory: Vec<(String, usize)>,
    pub sections: Vec<(&'static str, Vec<(String, usize)>)>,
    pub seconds: f64,
}

pub fn run(cases: &[Case], reps: usize, progress: &mut dyn FnMut(&str)) -> Report {
    run_on(&[Sidebar::Copy], cases, reps, progress)
}

/// Runs `cases` over each sidebar in `sidebars`; the whole-list worker orders only the copy.
pub fn run_on(
    sidebars: &[Sidebar],
    cases: &[Case],
    reps: usize,
    progress: &mut dyn FnMut(&str),
) -> Report {
    let started = clock::now();
    let mut report = Report::default();
    let reps = reps.max(1);
    for &sidebar in sidebars {
        let session_cases: Vec<Case> = (cases.iter().copied())
            .filter(|case| sidebar.runs(*case))
            .collect();
        if session_cases.is_empty() {
            continue;
        }
        let mut s = Sessions::new(sidebar);
        let (stored, vm) = match sidebar {
            Sidebar::Copy => (
                "Module data of the 1,000 sessions, as JSON",
                "Order VM after first load",
            ),
            Sidebar::Shipped => (
                "Module data of the 1,000 sessions the shipped list reads, as JSON",
                "Shipped list VM after first load",
            ),
        };
        report
            .memory
            .push((stored.into(), json_len_all(&sidebar.load())));
        report.memory.push((vm.into(), s.vm.memory()));
        let names: Vec<String> = match sidebar {
            Sidebar::Copy => ["turns", "snoozed", "settled", "crew"]
                .map(String::from)
                .into(),
            Sidebar::Shipped => s.vm.screen.sections_of(0),
        };
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut sections = s.vm.screen.sections(0, &names);
        sections.push(("left out".into(), fixture::SESSIONS - s.vm.screen.len(0)));
        report.sections.push((sidebar.mechanism(), sections));
        for &case in &session_cases {
            progress(&format!("{}: {}", sidebar.mechanism(), case.title()));
            report
                .lines
                .push(line(case, sidebar.mechanism(), &s.tracked(case, reps)));
            if sidebar == Sidebar::Copy && case != Case::Scrolling {
                report
                    .lines
                    .push(line(case, "whole list in a worker", &s.whole(case, reps)));
            }
            if Case::SLICED.contains(&case) {
                report.turns.push(s.sliced(case, reps.div_ceil(10)));
            }
        }
        if sidebar == Sidebar::Copy {
            report.memory.push((
                "Worker VM holding the 1,000 sessions, after a full collection".into(),
                s.worker_memory,
            ));
        }
    }
    if cases.contains(&Case::Nested) {
        progress(Case::Nested.title());
        let mut n = Nested::new();
        report.memory.push((
            "Module data of 200 chats of 50 messages, as JSON".into(),
            json_len_all(&fixture::chats_load()),
        ));
        report
            .lines
            .push(line(Case::Nested, "tracked order", &n.tracked(reps)));
        report
            .lines
            .push(line(Case::Nested, "whole list in a worker", &n.whole(reps)));
    }
    report.seconds = started.elapsed().as_secs_f64();
    report
}

fn line(case: Case, mechanism: &'static str, samples: &[Sample]) -> Line {
    let totals: Vec<f64> = samples.iter().map(|s| s.total).collect();
    let sum = totals.iter().sum::<f64>().max(f64::MIN_POSITIVE);
    let share = |f: fn(&Sample) -> f64| 100.0 * samples.iter().map(f).sum::<f64>() / sum;
    let worker = samples.first().and_then(|s| s.worker).map(|_| {
        let w: Vec<(f64, f64, f64, gc::Seen)> = samples.iter().filter_map(|s| s.worker).collect();
        let cpu: Vec<f64> = w.iter().map(|w| w.0).collect();
        let latency: Vec<f64> = w.iter().map(|w| w.2).collect();
        WorkerLine {
            median: quantile(&cpu, 0.5),
            p99: quantile(&cpu, 0.99),
            worst: quantile(&cpu, 1.0),
            taking_in: 100.0 * w.iter().map(|w| w.1).sum::<f64>()
                / cpu.iter().sum::<f64>().max(f64::MIN_POSITIVE),
            latency_p99: quantile(&latency, 0.99),
            gc_worst_step: w.iter().map(|w| w.3.worst_ms).fold(0.0, f64::max),
        }
    });
    Line {
        case,
        mechanism,
        reps: samples.len(),
        median: quantile(&totals, 0.5),
        p99: quantile(&totals, 0.99),
        worst: quantile(&totals, 1.0),
        order: share(|s| s.spent.order),
        render: share(|s| s.spent.render),
        row: share(|s| s.spent.row),
        native: share(|s| s.spent.native),
        gc: share(|s| s.gc.total_ms),
        gc_worst_step: samples.iter().map(|s| s.gc.worst_ms).fold(0.0, f64::max),
        worker,
    }
}

fn quantile(values: &[f64], q: f64) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted
        .get(((sorted.len() as f64 - 1.0) * q).round() as usize)
        .copied()
        .unwrap_or(f64::NAN)
}

fn cpu_ms<T>(f: impl FnOnce() -> T) -> (T, f64) {
    let mark = rune::thread_cpu_mark();
    let out = f();
    (
        out,
        mark.and_then(rune::thread_cpu_since)
            .map_or(f64::NAN, |ns| ns / 1e6),
    )
}

pub use crate::screen::epoch;

fn json_len_all(changes: &[Change]) -> usize {
    changes
        .iter()
        .filter_map(|c| c.value.as_ref())
        .map(json_len)
        .sum()
}

fn json_len(data: &Data) -> usize {
    match data {
        Data::Nil => 4,
        Data::Bool(_) => 5,
        Data::Integer(i) => i.to_string().len(),
        Data::Number(n) => n.to_string().len(),
        Data::String(s) => s.len() + 2,
        Data::List(items) => 2 + items.iter().map(|d| json_len(d) + 1).sum::<usize>(),
        Data::Map(fields) => {
            2 + fields
                .iter()
                .map(|(k, v)| k.len() + 4 + json_len(v))
                .sum::<usize>()
        }
    }
}

/// The rows a list in view builds after a change: those in its first `VIEW` whose key or row
/// version is new, as memoized rows of a virtual list are.
fn fresh(now: &[(String, u64)], before: &[(String, u64)]) -> Vec<String> {
    now.iter()
        .filter(|row| !before.contains(row))
        .map(|(key, _)| key.clone())
        .collect()
}

fn in_view(vm: &Vm) -> Vec<Vec<(String, u64)>> {
    (0..vm.screen.lists())
        .map(|id| vm.screen.shown(id, VIEW))
        .collect()
}

fn build_fresh(vm: &Vm, before: &[Vec<(String, u64)>], spent: &mut Spent) {
    for (id, before) in before.iter().enumerate() {
        for key in fresh(&vm.screen.shown(id, VIEW), before) {
            let at = clock::now();
            vm.row(id, &key);
            spent.row += luau::ms(at.elapsed());
        }
    }
}

/// Applies `changes`, places every item they affect, draws the screen again when what it read
/// moved, and builds the rows in view that moved or changed: what one change costs the drawing
/// thread.
fn step(vm: &Vm, changes: Vec<Change>) -> Sample {
    gc::take();
    let before = in_view(vm);
    let mut spent = Spent::default();
    let ((), total) = cpu_ms(|| {
        let at = clock::now();
        vm.apply(changes);
        spent.native += luau::ms(at.elapsed());
        let at = clock::now();
        vm.place_all();
        spent.order += luau::ms(at.elapsed());
        let at = clock::now();
        vm.render();
        spent.render += luau::ms(at.elapsed());
        build_fresh(vm, &before, &mut spent);
        vm.gc_step();
    });
    Sample {
        total,
        spent,
        gc: gc::take(),
        worker: None,
    }
}

/// The turns that place `changes` as a tile's turns do, each within the tile's slice: the
/// drawing thread's time of each turn, with the render and the rows in view it moved.
fn turns(vm: &Vm, changes: Vec<Change>) -> Vec<f64> {
    vm.apply(changes);
    let mut turns = Vec::new();
    while vm.screen.waiting() {
        let before = in_view(vm);
        let ((), ms) = cpu_ms(|| {
            vm.screen.place(fences::PLACE_MS);
            vm.render();
            build_fresh(vm, &before, &mut Spent::default());
            vm.gc_step();
        });
        turns.push(ms);
    }
    turns
}

fn keys_of(keys: Vec<Data>) -> Vec<String> {
    keys.into_iter()
        .filter_map(|k| k.as_str().map(str::to_owned))
        .collect()
}

/// The tracked order and the whole-list order are two programs of one rule over one copy of the
/// data: if they differ, a number measures a wrong program.
fn same_order(tracked: &[String], whole: &[String], when: &str) {
    if tracked.len() != whole.len() || tracked.iter().zip(whole).any(|(a, b)| a != b) {
        let at = tracked.iter().zip(whole).position(|(a, b)| a != b);
        let i = at.unwrap_or(0);
        panic!(
            "the tracked and whole-list orders differ {when}: {} and {} items, first difference at {at:?}: {:?} against {:?}",
            tracked.len(),
            whole.len(),
            &tracked[i.saturating_sub(2)..(i + 3).min(tracked.len())],
            &whole[i.saturating_sub(2)..(i + 3).min(whole.len())]
        );
    }
}

struct Sessions {
    sidebar: Sidebar,
    vm: Vm,
    worker_memory: usize,
}

impl Sessions {
    fn new(sidebar: Sidebar) -> Sessions {
        let vm = sidebar.vm();
        step(&vm, sidebar.load());
        vm.script.collect_garbage();
        Sessions {
            sidebar,
            vm,
            worker_memory: 0,
        }
    }

    fn tracked(&mut self, case: Case, reps: usize) -> Vec<Sample> {
        let (vm, sidebar) = (&self.vm, self.sidebar);
        match case {
            Case::OneChanges => (0..reps)
                .map(|r| step(vm, vec![fixture::session_change(r).1]))
                .collect(),
            Case::EveryItemReads => (0..reps)
                .map(|r| step(vm, vec![sidebar.every_item_reads(r)]))
                .collect(),
            Case::FilterKey => (0..reps)
                .map(|r| step(vm, vec![fixture::filter_key(r)]))
                .collect(),
            Case::FirstLoad => (0..reps)
                .map(|_| {
                    vm.empty(sidebar.roots());
                    step(vm, sidebar.load())
                })
                .collect(),
            Case::Scrolling => {
                let keys: Vec<String> = (vm.screen.shown(0, usize::MAX).into_iter())
                    .map(|(key, _)| key)
                    .collect();
                (0..reps)
                    .map(|frame| {
                        gc::take();
                        let first = (VIEW + frame * SCROLL_ROWS) % (keys.len() - SCROLL_ROWS);
                        let mut spent = Spent::default();
                        let ((), total) = cpu_ms(|| {
                            for key in &keys[first..first + SCROLL_ROWS] {
                                let at = clock::now();
                                vm.row(0, key);
                                spent.row += luau::ms(at.elapsed());
                            }
                            vm.gc_step();
                        });
                        Sample {
                            total,
                            spent,
                            gc: gc::take(),
                            worker: None,
                        }
                    })
                    .collect()
            }
            Case::Nested => Vec::new(),
        }
    }

    fn sliced(&mut self, case: Case, changes: usize) -> Turns {
        let (vm, sidebar) = (&self.vm, self.sidebar);
        let mut all = Vec::new();
        for r in 0..changes {
            let change = match case {
                Case::FirstLoad => {
                    vm.empty(sidebar.roots());
                    sidebar.load()
                }
                Case::FilterKey => vec![fixture::filter_key(r)],
                _ => vec![sidebar.every_item_reads(r)],
            };
            all.extend(turns(vm, change));
        }
        Turns {
            case,
            mechanism: sidebar.mechanism(),
            changes,
            turns: all.len(),
            median: quantile(&all, 0.5),
            p99: quantile(&all, 0.99),
            worst: quantile(&all, 1.0),
        }
    }

    fn whole(&mut self, case: Case, reps: usize) -> Vec<Sample> {
        let worker = Worker::start(fixture::NOW);
        worker.send(fixture::sessions_load(), Whole::Sessions);
        let first = worker.answer();
        self.worker_memory = first.memory;
        let mut order: Vec<String> = keys_of(first.keys);
        let vm = &self.vm;
        vm.empty(&["attn"]);
        vm.apply(fixture::sessions_load());
        vm.place_all();
        same_order(&vm.keys(0), &order, "after first load");
        let samples = (0..reps)
            .map(|r| {
                let (changes, rows): (Vec<Change>, &PickSessionRows) = match case {
                    Case::OneChanges => (vec![fixture::session_change(r).1], &view_rows),
                    Case::EveryItemReads => {
                        (vec![fixture::every_item_reads(r)], &|now, before, _| {
                            now.iter()
                                .take(VIEW)
                                .enumerate()
                                .filter(|(i, k)| before.get(*i).is_none_or(|b| b != *k))
                                .map(|(_, k)| k.clone())
                                .collect()
                        })
                    }
                    _ => (fixture::sessions_load(), &|now, _, _| {
                        now.iter().take(VIEW).cloned().collect()
                    }),
                };
                if case == Case::FirstLoad {
                    vm.empty(&["attn"]);
                }
                let touched: Vec<String> = changes
                    .iter()
                    .filter_map(|c| c.path.last().cloned())
                    .collect();
                gc::take();
                let ((), send_ms) = cpu_ms(|| {
                    vm.apply(changes.clone());
                    worker.send(changes, Whole::Sessions);
                });
                let wall = clock::now();
                let answer = worker.answer();
                let latency = wall.elapsed().as_secs_f64() * 1e3;
                let mut spent = Spent::default();
                let ((), take_ms) = cpu_ms(|| {
                    let before = std::mem::replace(&mut order, keys_of(answer.keys));
                    for key in rows(&order, &before, &touched) {
                        let at = clock::now();
                        vm.row(0, &key);
                        spent.row += luau::ms(at.elapsed());
                    }
                    vm.gc_step();
                });
                spent.native += send_ms;
                Sample {
                    total: send_ms + take_ms,
                    spent,
                    gc: gc::take(),
                    worker: Some((answer.cpu_ms, answer.copy_ms, latency, answer.gc)),
                }
            })
            .collect();
        vm.place_all();
        same_order(&vm.keys(0), &order, case.title());
        samples
    }
}

type PickSessionRows = dyn Fn(&[String], &[String], &[String]) -> Vec<String>;

fn view_rows(now: &[String], before: &[String], touched: &[String]) -> Vec<String> {
    now.iter()
        .take(VIEW)
        .filter(|k| touched.contains(k) || !before.iter().take(VIEW).any(|b| b == *k))
        .cloned()
        .collect()
}

struct Nested {
    vm: Vm,
}

impl Nested {
    fn new() -> Nested {
        let vm = Vm::new("glance", include_str!("glance.luau"), fixture::NOW);
        step(&vm, fixture::chats_load());
        vm.script.collect_garbage();
        Nested { vm }
    }

    fn tracked(&mut self, reps: usize) -> Vec<Sample> {
        (0..reps)
            .map(|r| {
                let (_, _, changes) = fixture::message_arrives(r);
                step(&self.vm, changes)
            })
            .collect()
    }

    fn whole(&mut self, reps: usize) -> Vec<Sample> {
        let worker = Worker::start(fixture::NOW);
        let open = Whole::Chats {
            open: fixture::OPEN_CHAT,
        };
        worker.send(fixture::chats_load(), open);
        let vm = &self.vm;
        vm.empty(&["glance"]);
        vm.apply(fixture::chats_load());
        vm.place_all();
        let mut lists = worker.answer().keys.into_iter().map(|l| match l {
            Data::List(keys) => keys_of(keys),
            _ => Vec::new(),
        });
        let mut chat_order = lists.next().unwrap_or_default();
        let mut message_order = lists.next().unwrap_or_default();
        same_order(&vm.keys(0), &chat_order, "for chats after first load");
        same_order(&vm.keys(1), &message_order, "for messages after first load");
        (0..reps)
            .map(|r| {
                let (chat, message, changes) = fixture::message_arrives(r);
                gc::take();
                let ((), send_ms) = cpu_ms(|| {
                    vm.apply(changes.clone());
                    worker.send(changes, open);
                });
                let wall = clock::now();
                let answer = worker.answer();
                let latency = wall.elapsed().as_secs_f64() * 1e3;
                let mut spent = Spent::default();
                let ((), take_ms) = cpu_ms(|| {
                    let mut lists = answer.keys.into_iter().map(|l| match l {
                        Data::List(keys) => keys_of(keys),
                        _ => Vec::new(),
                    });
                    let chats = lists.next().unwrap_or_default();
                    let messages = lists.next().unwrap_or_default();
                    let chat_id = fixture::chat_path(chat).pop().unwrap_or_default();
                    for key in view_rows(&chats, &chat_order, &[chat_id]) {
                        let at = clock::now();
                        vm.row(0, &key);
                        spent.row += luau::ms(at.elapsed());
                    }
                    for key in view_rows(&messages, &message_order, std::slice::from_ref(&message))
                    {
                        let at = clock::now();
                        vm.row(1, &key);
                        spent.row += luau::ms(at.elapsed());
                    }
                    chat_order = chats;
                    message_order = messages;
                    vm.gc_step();
                });
                spent.native += send_ms;
                Sample {
                    total: send_ms + take_ms,
                    spent,
                    gc: gc::take(),
                    worker: Some((answer.cpu_ms, answer.copy_ms, latency, answer.gc)),
                }
            })
            .collect()
    }
}

impl Report {
    pub fn markdown(&self, machine: &str) -> String {
        let mut out = format!(
            "## Module code at 1,000 sessions, Luau interpreter\n\n{machine}. {} reps a case. {VIEW} rows in view, {SCROLL_ROWS} rows a scrolling frame. Each sample is the drawing thread's CPU time in ms, ending with the one collector step it takes at rest. Took {:.0} s.\n\n",
            self.lines.first().map_or(0, |l| l.reps),
            self.seconds
        );
        out.push_str(&format!(
            "Sessions in each section after first load: {}.\n\nPlacing (the order functions with the copies of what they read), render (the screen's render function), row fn and native (applying changes and finding affected items) are shares of the drawing thread's time, timed by the monotonic clock inside each sample. GC is the time inside collector steps, timed by the same clock from the VM's interrupt, which Luau calls as each step starts and ends; steps also run inside the copies and the functions as allocation assists, so GC overlaps them. The interrupt that times them is itself not measured.\n\n",
            self.sections
                .iter()
                .map(|(mechanism, counts)| format!(
                    "{mechanism}: {}",
                    counts.iter().map(|(n, c)| format!("{n} {c}")).collect::<Vec<_>>().join(", ")
                ))
                .collect::<Vec<_>>()
                .join("; ")
        ));
        out.push_str("| Case | Mechanism | Median | p99 | Worst | Placing | Render | Row fn | Native | GC | Worst GC step |\n|---|---|---|---|---|---|---|---|---|---|---|\n");
        for l in &self.lines {
            out.push_str(&format!(
                "| {} | {} | {:.3} | {:.3} | {:.3} | {:.0}% | {:.0}% | {:.0}% | {:.0}% | {:.0}% | {:.3} |\n",
                l.case.title(),
                l.mechanism,
                l.median,
                l.p99,
                l.worst,
                l.order,
                l.render,
                l.row,
                l.native,
                l.gc,
                l.gc_worst_step
            ));
        }
        if !self.turns.is_empty() {
            out.push_str(&format!("\n### Placed in turns, as a tile's turns place them\n\nEach turn places waiting items until it has spent {} ms, then draws the screen, builds the rows in view that moved and takes one collector step. A turn may not pass the tile's slice of {} ms.\n\n| Case | Mechanism | Changes | Turns | Median turn | p99 turn | Worst turn |\n|---|---|---|---|---|---|---|\n", fences::PLACE_MS, fences::TILE_SLICE_MS));
            for t in &self.turns {
                out.push_str(&format!(
                    "| {} | {} | {} | {} | {:.3} | {:.3} | {:.3} |\n",
                    t.case.title(),
                    t.mechanism,
                    t.changes,
                    t.turns,
                    t.median,
                    t.p99,
                    t.worst
                ));
            }
        }
        out.push_str("\n### Whole list in a worker: the worker's side\n\n| Case | Worker median | p99 | Worst | Taking changes in | Change to order p99 (wall) | Worst GC step |\n|---|---|---|---|---|---|---|\n");
        for l in &self.lines {
            if let Some(w) = &l.worker {
                out.push_str(&format!(
                    "| {} | {:.3} | {:.3} | {:.3} | {:.0}% | {:.3} | {:.3} |\n",
                    l.case.title(),
                    w.median,
                    w.p99,
                    w.worst,
                    w.taking_in,
                    w.latency_p99,
                    w.gc_worst_step
                ));
            }
        }
        out.push_str("\n### Memory\n\n| What | KB |\n|---|---|\n");
        for (what, bytes) in &self.memory {
            out.push_str(&format!("| {what} | {} |\n", bytes / 1024));
        }
        out
    }
}
