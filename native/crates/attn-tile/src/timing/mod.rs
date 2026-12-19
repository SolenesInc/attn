//! Module-code timing at 1,000 sessions: the cases of the `measure` example's `list` and `nested`
//! sections and of the phone's timing screen. attn holds the data, a module orders and draws it.

mod clock;
pub mod fixture;
mod gc;
pub(crate) mod luau;
mod whole;

use std::collections::BTreeSet;

use rune_luau::Data;

use crate::kept::{Change, Path};
use crate::order::Ordered;
use luau::{Spent, Vm};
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
}

impl Case {
    pub const ALL: [Case; 5] = [
        Case::OneChanges,
        Case::EveryItemReads,
        Case::FirstLoad,
        Case::Scrolling,
        Case::Nested,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Case::OneChanges => "1. One session changes",
            Case::EveryItemReads => "2. A value every item reads changes",
            Case::FirstLoad => "3. First load of 1,000",
            Case::Scrolling => "4. Scrolling, 3 rows a frame",
            Case::Nested => "5. Nested: one message arrives",
        }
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
    pub copy: f64,
    pub order: f64,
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

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub lines: Vec<Line>,
    pub memory: Vec<(String, usize)>,
    pub sections: Vec<(String, usize)>,
    pub copy_probe: Option<(f64, f64)>,
    pub seconds: f64,
}

pub fn run(cases: &[Case], reps: usize, progress: &mut dyn FnMut(&str)) -> Report {
    let started = clock::now();
    let mut report = Report::default();
    let reps = reps.max(1);
    let session_cases: Vec<Case> = cases
        .iter()
        .copied()
        .filter(|c| *c != Case::Nested)
        .collect();
    if !session_cases.is_empty() {
        let mut s = Sessions::new();
        report.memory.push((
            "Kept data of the 1,000 sessions, as JSON".into(),
            json_len_all(&fixture::sessions_load()),
        ));
        report
            .memory
            .push(("Order VM after first load".into(), s.vm.memory()));
        report.sections = ["turns", "snoozed", "settled", "crew"]
            .map(|n| (n.to_owned(), s.ordered.count(n)))
            .to_vec();
        report
            .sections
            .push(("left out".into(), fixture::SESSIONS - s.ordered.len()));
        report.copy_probe = Some(s.vm.copy_probe(&fixture::sessions_list()));
        for case in session_cases {
            progress(case.title());
            report
                .lines
                .push(line(case, "tracked order", &s.tracked(case, reps)));
            if case != Case::Scrolling {
                report
                    .lines
                    .push(line(case, "whole list in a worker", &s.whole(case, reps)));
            }
        }
        report.memory.push((
            "Worker VM holding the 1,000 sessions, after a full collection".into(),
            s.worker_memory,
        ));
    }
    if cases.contains(&Case::Nested) {
        progress(Case::Nested.title());
        let mut n = Nested::new();
        report.memory.push((
            "Kept data of 200 chats of 50 messages, as JSON".into(),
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
        copy: share(|s| s.spent.copy),
        order: share(|s| s.spent.order),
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

/// Seconds since 1970 of an RFC 3339 time in UTC, `2026-12-18T23:00:00.000000Z`.
pub fn epoch(at: &str) -> i64 {
    let n = |from: usize, to: usize| {
        at.get(from..to)
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0)
    };
    let (y, m, d) = (n(0, 4), n(5, 7), n(8, 10));
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    days * 86_400 + n(11, 13) * 3600 + n(14, 16) * 60 + n(17, 19)
}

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

fn under(list: &Path, key: &str) -> Path {
    let mut path = list.clone();
    path.push(key.to_owned());
    path
}

type PickRows = dyn Fn(&Ordered, &[String], &BTreeSet<String>) -> Vec<String>;

type PickSessionRows = dyn Fn(&[String], &[String], &[String]) -> Vec<String>;

/// Applies `changes`, runs the order function for each item they affect, and builds the rows
/// `rows` picks from the list as it was and as it is: what one change costs the drawing thread.
fn step(vm: &Vm, ordered: &mut [&mut Ordered], changes: Vec<Change>, rows: &PickRows) -> Sample {
    gc::take();
    let before: Vec<Vec<String>> = ordered
        .iter()
        .map(|o| o.keys().take(VIEW).map(str::to_owned).collect())
        .collect();
    let mut spent = Spent::default();
    let ((), total) = cpu_ms(|| {
        let at = clock::now();
        let touched = vm.reader.kept.borrow_mut().apply(changes);
        spent.native += luau::ms(at.elapsed());
        for (o, before) in ordered.iter_mut().zip(&before) {
            let list_name = list_name(o.list());
            let at = clock::now();
            let keys = o.affected(&vm.reader.kept.borrow(), &touched);
            spent.native += luau::ms(at.elapsed());
            for key in &keys {
                let path = under(o.list(), key);
                let exists = vm.reader.kept.borrow().get(&path).is_some();
                let run = exists.then(|| {
                    let (run, s) = vm.order(list_name, &path);
                    spent += s;
                    run
                });
                let at = clock::now();
                o.place(key, run);
                spent.native += luau::ms(at.elapsed());
            }
            for key in rows(o, before, &keys) {
                spent += vm.row(list_name, under(o.list(), &key));
            }
        }
        vm.gc_step();
    });
    Sample {
        total,
        spent,
        gc: gc::take(),
        worker: None,
    }
}

fn list_name(list: &Path) -> &'static str {
    match list.get(1).map(String::as_str) {
        Some("sessions") => "sessions",
        _ if list.last().is_some_and(|l| l == "messages") => "messages",
        _ => "chats",
    }
}

fn changed_rows(o: &Ordered, before: &[String], keys: &BTreeSet<String>) -> Vec<String> {
    let now: Vec<String> = o.keys().take(VIEW).map(str::to_owned).collect();
    let touched: Vec<String> = keys.iter().cloned().collect();
    view_rows(&now, before, &touched)
}

fn view_rows(now: &[String], before: &[String], touched: &[String]) -> Vec<String> {
    now.iter()
        .take(VIEW)
        .filter(|k| touched.contains(k) || !before.iter().take(VIEW).any(|b| b == *k))
        .cloned()
        .collect()
}

fn moved_in_view(o: &Ordered, before: &[String], _: &BTreeSet<String>) -> Vec<String> {
    o.keys()
        .take(VIEW)
        .enumerate()
        .filter(|(i, k)| before.get(*i).is_none_or(|b| b != k))
        .map(|(_, k)| k.to_owned())
        .collect()
}

fn top(o: &Ordered, _: &[String], _: &BTreeSet<String>) -> Vec<String> {
    o.keys().take(VIEW).map(str::to_owned).collect()
}

struct Sessions {
    vm: Vm,
    ordered: Ordered,
    worker_memory: usize,
}

impl Sessions {
    fn new() -> Sessions {
        let vm = Vm::new(
            "sessions",
            include_str!("../../../../../internal/modules/builtin/sessions/sessions.luau"),
            fixture::NOW,
        );
        let mut ordered = Ordered::new(fixture::sessions_list());
        step(&vm, &mut [&mut ordered], fixture::sessions_load(), &top);
        vm.script.collect_garbage();
        Sessions {
            vm,
            ordered,
            worker_memory: 0,
        }
    }

    fn tracked(&mut self, case: Case, reps: usize) -> Vec<Sample> {
        let vm = &self.vm;
        match case {
            Case::OneChanges => (0..reps)
                .map(|r| {
                    let (_, change) = fixture::session_change(r);
                    step(vm, &mut [&mut self.ordered], vec![change], &changed_rows)
                })
                .collect(),
            Case::EveryItemReads => (0..reps)
                .map(|r| {
                    step(
                        vm,
                        &mut [&mut self.ordered],
                        vec![fixture::every_item_reads(r)],
                        &moved_in_view,
                    )
                })
                .collect(),
            Case::FirstLoad => (0..reps)
                .map(|_| {
                    let load = fixture::sessions_load();
                    *vm.reader.kept.borrow_mut() = Default::default();
                    self.ordered = Ordered::new(fixture::sessions_list());
                    step(vm, &mut [&mut self.ordered], load, &top)
                })
                .collect(),
            Case::Scrolling => {
                let keys: Vec<String> = self.ordered.keys().map(str::to_owned).collect();
                let list = fixture::sessions_list();
                (0..reps)
                    .map(|frame| {
                        gc::take();
                        let first = (VIEW + frame * SCROLL_ROWS) % (keys.len() - SCROLL_ROWS);
                        let mut spent = Spent::default();
                        let ((), total) = cpu_ms(|| {
                            for key in &keys[first..first + SCROLL_ROWS] {
                                spent += vm.row("sessions", under(&list, key));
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

    fn whole(&mut self, case: Case, reps: usize) -> Vec<Sample> {
        let worker = Worker::start(fixture::NOW);
        worker.send(fixture::sessions_load(), Whole::Sessions);
        let first = worker.answer();
        self.worker_memory = first.memory;
        let mut order: Vec<String> = keys_of(first.keys);
        let list = fixture::sessions_list();
        *self.vm.reader.kept.borrow_mut() = Default::default();
        self.vm
            .reader
            .kept
            .borrow_mut()
            .apply(fixture::sessions_load());
        self.reorder();
        same_order(&self.ordered, &order, "after first load");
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
                    *self.vm.reader.kept.borrow_mut() = Default::default();
                }
                let touched: Vec<String> = changes
                    .iter()
                    .filter_map(|c| c.path.last().cloned())
                    .collect();
                gc::take();
                let ((), send_ms) = cpu_ms(|| {
                    self.vm.reader.kept.borrow_mut().apply(changes.clone());
                    worker.send(changes, Whole::Sessions);
                });
                let wall = clock::now();
                let answer = worker.answer();
                let latency = wall.elapsed().as_secs_f64() * 1e3;
                let mut spent = Spent::default();
                let ((), take_ms) = cpu_ms(|| {
                    let before = std::mem::replace(&mut order, keys_of(answer.keys));
                    for key in rows(&order, &before, &touched) {
                        spent += self.vm.row("sessions", under(&list, &key));
                    }
                    self.vm.gc_step();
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
        self.reorder();
        same_order(&self.ordered, &order, case.title());
        samples
    }

    /// Orders every kept session again from scratch.
    fn reorder(&mut self) {
        let list = fixture::sessions_list();
        self.ordered = Ordered::new(list.clone());
        let keys = self.vm.reader.kept.borrow().keys(&list);
        for key in keys {
            let (run, _) = self.vm.order("sessions", &under(&list, &key));
            self.ordered.place(&key, Some(run));
        }
    }
}

/// The tracked order and the whole-list order are two programs of one rule over one copy of the
/// data: if they differ, a number measures a wrong program.
fn same_order(tracked: &Ordered, whole: &[String], when: &str) {
    let tracked: Vec<&str> = tracked.keys().collect();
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

fn keys_of(keys: Vec<Data>) -> Vec<String> {
    keys.into_iter()
        .filter_map(|k| k.as_str().map(str::to_owned))
        .collect()
}

struct Nested {
    vm: Vm,
    chats: Ordered,
    messages: Ordered,
}

impl Nested {
    fn new() -> Nested {
        let vm = Vm::new("glance", include_str!("glance.luau"), fixture::NOW);
        let mut chats = Ordered::new(fixture::chats_list());
        let mut messages = Ordered::new(fixture::messages_list(fixture::OPEN_CHAT));
        step(
            &vm,
            &mut [&mut chats, &mut messages],
            fixture::chats_load(),
            &top,
        );
        vm.script.collect_garbage();
        Nested {
            vm,
            chats,
            messages,
        }
    }

    fn tracked(&mut self, reps: usize) -> Vec<Sample> {
        (0..reps)
            .map(|r| {
                let (_, _, changes) = fixture::message_arrives(r);
                step(
                    &self.vm,
                    &mut [&mut self.chats, &mut self.messages],
                    changes,
                    &changed_rows,
                )
            })
            .collect()
    }

    fn whole(&mut self, reps: usize) -> Vec<Sample> {
        let worker = Worker::start(fixture::NOW);
        let open = Whole::Chats {
            open: fixture::OPEN_CHAT,
        };
        worker.send(fixture::chats_load(), open);
        *self.vm.reader.kept.borrow_mut() = Default::default();
        self.chats = Ordered::new(fixture::chats_list());
        self.messages = Ordered::new(fixture::messages_list(fixture::OPEN_CHAT));
        step(
            &self.vm,
            &mut [&mut self.chats, &mut self.messages],
            fixture::chats_load(),
            &top,
        );
        let mut lists = worker.answer().keys.into_iter().map(|l| match l {
            Data::List(keys) => keys_of(keys),
            _ => Vec::new(),
        });
        let mut chat_order = lists.next().unwrap_or_default();
        let mut message_order = lists.next().unwrap_or_default();
        same_order(&self.chats, &chat_order, "for chats after first load");
        same_order(
            &self.messages,
            &message_order,
            "for messages after first load",
        );
        (0..reps)
            .map(|r| {
                let (chat, message, changes) = fixture::message_arrives(r);
                gc::take();
                let ((), send_ms) = cpu_ms(|| {
                    self.vm.reader.kept.borrow_mut().apply(changes.clone());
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
                        spent += self.vm.row("chats", under(&fixture::chats_list(), &key));
                    }
                    for key in view_rows(&messages, &message_order, std::slice::from_ref(&message))
                    {
                        spent += self.vm.row(
                            "messages",
                            under(&fixture::messages_list(fixture::OPEN_CHAT), &key),
                        );
                    }
                    chat_order = chats;
                    message_order = messages;
                    self.vm.gc_step();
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
            "Sessions in each section after first load: {}.\n\nCopy in, order fn, row fn and native (applying changes, finding affected items, keeping the order) are shares of the drawing thread's time, timed by the monotonic clock inside each sample. GC is the time inside collector steps, timed by the same clock from the VM's interrupt, which Luau calls as each step starts and ends; steps also run inside the copies and the functions as allocation assists, so GC overlaps them. The interrupt that times them is itself not measured.\n\n",
            self.sections.iter().map(|(n, c)| format!("{n} {c}")).collect::<Vec<_>>().join(", ")
        ));
        out.push_str("| Case | Mechanism | Median | p99 | Worst | Copy in | Order fn | Row fn | Native | GC | Worst GC step |\n|---|---|---|---|---|---|---|---|---|---|---|\n");
        for l in &self.lines {
            out.push_str(&format!(
                "| {} | {} | {:.3} | {:.3} | {:.3} | {:.0}% | {:.0}% | {:.0}% | {:.0}% | {:.0}% | {:.3} |\n",
                l.case.title(), l.mechanism, l.median, l.p99, l.worst, l.copy, l.order, l.row, l.native, l.gc, l.gc_worst_step
            ));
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
        if let Some((clone, pushed)) = self.copy_probe {
            out.push_str(&format!("\nCopying one kept session into the VM: {pushed:.1} µs, of which {clone:.1} µs is the Rust clone of its data.\n"));
        }
        out.push_str("\n### Memory\n\n| What | KB |\n|---|---|\n");
        for (what, bytes) in &self.memory {
            out.push_str(&format!("| {what} | {} |\n", bytes / 1024));
        }
        out
    }
}
