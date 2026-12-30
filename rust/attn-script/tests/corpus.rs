//! Runs each case recorded in internal/script/testdata/corpus.jsonl, and the promises that a corpus
//! cannot hold. The script's child is this same program, so the tests have a main of their own.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "corpus test reports case output and diagnostics"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::io::{BufRead, BufReader, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitCode, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use attn_rt::{CancelCtx, CtxError, golang};
use attn_script::{Answer, COMMAND, Job, Limits, run, serve};
use serde::Deserialize;
use serde_json::{Value, json};

const CORPUS: &str = include_str!("../../../internal/script/testdata/corpus.jsonl");

const GO_NEVER_COLLECTS_CYCLES: &str = "cyclic garbage past the memory limit";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    name: String,
    source: String,
    functions: Vec<String>,
    limits: Limits,
    #[serde(default)]
    search: bool,
    #[serde(default)]
    exchanges: Vec<Exchange>,
    want: Value,
}

/// A command the script calls, or a search when it has no name. Long arguments are recorded by their length.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
struct Exchange {
    call: String,
    args: String,
    args_bytes: usize,
    answer: Answer,
}

#[derive(Default)]
struct Replay {
    recorded: Vec<Exchange>,
    asked: Vec<Exchange>,
}

impl Replay {
    fn answer(&mut self, call: &str, args: &str) -> Answer {
        let recorded = self.recorded.get(self.asked.len());
        let answer = recorded.map(|exchange| exchange.answer.clone());
        let long = recorded.is_some_and(|exchange| exchange.args_bytes > 0);
        self.asked.push(Exchange {
            call: call.into(),
            args: if long { String::new() } else { args.into() },
            args_bytes: if long { args.len() } else { 0 },
            answer: answer.clone().unwrap_or_default(),
        });
        answer.unwrap_or_default()
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == COMMAND) {
        return match serve(std::io::stdin(), std::io::stdout()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("{COMMAND}: {err}");
                ExitCode::FAILURE
            }
        };
    }

    let filters: Vec<_> = args.iter().filter(|arg| !arg.starts_with('-')).collect();
    let mut tests: Vec<(String, Box<dyn FnOnce()>)> = vec![
        named(
            "a script that waits for an answer spends none of its compute",
            waiting_is_free,
        ),
        named("a waiting child exits when its pipe closes", || {
            exits_with_its_pipe(false)
        }),
        named("a busy child exits when its pipe closes", || {
            exits_with_its_pipe(true)
        }),
        named("a killed script fails its run and no more", killed_child),
        named("a script ends with its context", ends_with_its_context),
        named(
            "cycles are collected within the memory limit",
            cycles_are_collected,
        ),
    ];
    for line in CORPUS.lines() {
        let case: Case = serde_json::from_str(&golang::tolerant_json(line.as_bytes())).unwrap();
        if case.name != GO_NEVER_COLLECTS_CYCLES {
            tests.push((case.name.clone(), Box::new(move || replay(case))));
        }
    }
    let all = tests.len();
    tests.retain(|(name, _)| {
        filters.is_empty() || filters.iter().any(|filter| name.contains(filter.as_str()))
    });
    run_as_cargo_tests(tests, all)
}

/// Prints what libtest prints, which scripts/test-history reads.
fn run_as_cargo_tests(tests: Vec<(String, Box<dyn FnOnce()>)>, all: usize) -> ExitCode {
    let started = Instant::now();
    let ran = tests.len();
    let mut failed = 0;
    println!("\nrunning {ran} tests");
    for (name, test) in tests {
        let passed = catch_unwind(AssertUnwindSafe(test)).is_ok();
        failed += usize::from(!passed);
        println!("test {name} ... {}", if passed { "ok" } else { "FAILED" });
    }
    println!(
        "\ntest result: {}. {} passed; {failed} failed; 0 ignored; 0 measured; {} filtered out; finished in {:.2}s\n",
        if failed == 0 { "ok" } else { "FAILED" },
        ran - failed,
        all - ran,
        started.elapsed().as_secs_f64()
    );
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn named(name: &str, test: impl FnOnce() + 'static) -> (String, Box<dyn FnOnce()>) {
    (name.into(), Box::new(test))
}

#[tokio::main]
async fn replay(case: Case) {
    let replay = Arc::new(Mutex::new(Replay {
        recorded: case.exchanges.clone(),
        ..Replay::default()
    }));
    let mut job = Job {
        source: case.source,
        functions: case.functions,
        limits: case.limits,
        search: None,
    };
    if case.search {
        let replay = replay.clone();
        job.search = Some(Box::new(move |args| {
            replay.lock().unwrap().answer("", args)
        }));
    }
    let out = run(&CancelCtx::background(), job, |name, args| {
        std::future::ready(replay.lock().unwrap().answer(&name, &args))
    })
    .await;
    assert_eq!(
        serde_json::to_value(&out).unwrap(),
        case.want,
        "{}",
        case.name
    );
    let exchanges: Vec<_> = case.exchanges.into_iter().map(as_rust_hands_over).collect();
    assert_eq!(replay.lock().unwrap().asked, exchanges, "{}", case.name);
}

/// Go keeps half a character and escapes a line separator, where Rust hands over what a reader of the JSON gets from them.
fn as_rust_hands_over(exchange: Exchange) -> Exchange {
    let args = golang::tolerant_json(exchange.args.as_bytes());
    let args = args.replace(concat!("\\", "u2028"), "\u{2028}");
    Exchange { args, ..exchange }
}

#[tokio::main]
async fn cycles_are_collected() {
    let source = "for (let i = 0; i < 4000; i++) { const buf = 'y'.repeat(32768); const walk = (n) => n <= 0 ? buf.length : walk(n - 1); walk(1); }\nfor (let i = 0; i < 3e6; i++) { const a = {}; a.a = a }\nreturn 'done'";
    let out = run(&CancelCtx::background(), job(source, 20), |_, _| {
        std::future::ready(empty_object())
    })
    .await;
    assert_eq!(out.failed, "");
    assert_eq!(serde_json::to_value(&out).unwrap()["returned"], "done");
}

fn waiting_is_free() {
    let compute = Duration::from_millis(300);
    let source = "seed_show({});\nfor (let i = 0; i < 200000; i++);\nreturn 'done'";
    let mut waiting = Script::start(source, compute);
    assert_eq!(waiting.next()["call"]["name"], "seed_show");

    let busy_for = Instant::now();
    Script::start("for (;;);", 2 * compute).next();
    assert!(busy_for.elapsed() >= 2 * compute);

    waiting.answer();
    assert_eq!(waiting.next()["done"]["returned"], "done");
}

fn exits_with_its_pipe(busy: bool) {
    let mut script = Script::start("seed_show({});\nfor (;;);", Duration::from_secs(3600));
    script.next();
    if busy {
        script.answer();
    }
    drop(script.stdin);
    assert_eq!(script.child.wait().unwrap().code(), Some(1));
}

#[tokio::main]
async fn killed_child() {
    let mut calls = Vec::new();
    let job = job("seed_note({text: 'x'});\nseed_show({});\nreturn 'done'", 2);
    let out = run(&CancelCtx::background(), job, |name, _| {
        if name == "seed_show" {
            kill_only_child();
        }
        calls.push(name);
        std::future::ready(empty_object())
    })
    .await;
    let want = "the script's runner died before the script ended: signal: killed";
    assert_eq!(out.failed, want);
    assert_eq!(calls, ["seed_note", "seed_show"]);
}

#[tokio::main]
async fn ends_with_its_context() {
    let (ctx, _guard) = CancelCtx::background().with_cancel();
    let out = run(&ctx, job("seed_show({});\nfor (;;);", 3600), |_, _| {
        let child = only_child();
        ctx.cancel_cause(CtxError::Cause("the call's 50s are over".into()));
        async move {
            tokio::task::spawn_blocking(move || await_death(child))
                .await
                .unwrap();
            empty_object()
        }
    })
    .await;
    let want = "the script was stopped before it ended: the call's 50s are over";
    assert_eq!(out.failed, want);
}

/// Leaves the dead child for run to collect.
fn await_death(child: i32) {
    let ended = unsafe {
        let mut info = std::mem::zeroed();
        libc::waitid(
            libc::P_PID,
            child as _,
            &raw mut info,
            libc::WEXITED | libc::WNOWAIT,
        )
    };
    assert_eq!(ended, 0);
}

fn job(source: &str, compute_seconds: u64) -> Job {
    Job {
        source: source.into(),
        functions: vec!["seed_note".into(), "seed_show".into()],
        limits: Limits {
            compute: Duration::from_secs(compute_seconds),
            ..Limits::default()
        },
        search: None,
    }
}

fn empty_object() -> Answer {
    Answer {
        json: "{}".into(),
        ..Answer::default()
    }
}

fn kill_only_child() {
    assert_eq!(unsafe { libc::kill(only_child(), libc::SIGKILL) }, 0);
}

fn only_child() -> i32 {
    let parent = std::process::id().to_string();
    let args = ["-P", &parent, "-f", COMMAND];
    let found = Command::new("pgrep").args(args).output().unwrap();
    let pid = String::from_utf8(found.stdout).unwrap();
    pid.trim().parse().expect("one child")
}

/// A script's child, spoken to over its pipes.
struct Script {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Script {
    fn start(source: &str, compute: Duration) -> Script {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg(COMMAND)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut script = Script {
            stdin: child.stdin.take().unwrap(),
            stdout: BufReader::new(child.stdout.take().unwrap()),
            child,
        };
        let limits = Limits {
            compute,
            ..Limits::default()
        };
        script
            .send(json!({"job": {"source": source, "functions": ["seed_show"], "limits": limits}}));
        script
    }

    fn send(&mut self, message: Value) {
        writeln!(self.stdin, "{message}").unwrap();
    }

    fn answer(&mut self) {
        self.send(json!({"answer": {"json": "{}"}}));
    }

    fn next(&mut self) -> Value {
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
}
