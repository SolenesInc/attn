//! What this crate answers, against recorded answers.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::time::{Duration, SystemTime};

use attn_machine::analytics::{
    self, Batch, Build, Derived, Field, Fields, Launch, Record, RefusalError, RepoTraits,
    SessionTraits, Stream,
};
use attn_machine::courier::{self, Inflater};
use attn_machine::daemonctl;
use attn_machine::jobs::Failure;
use attn_machine::machinehealth;
use attn_machine::machinevitals::{ENV_VITALS, Sampler};
use attn_machine::procreap::Entry;
use attn_machine::statetrace::{Observation, Outcome, Ring};
use attn_machine::supervise::{Exit, Process, start_command};
use attn_rt::files::here;
use attn_rt::golang::{json, parse_rfc3339};
use attn_rt::{CancelCtx, Clock};
use serde::Deserialize;
use serde_json::Value;

type Answers = BTreeMap<String, String>;

const SECRET: &[u8] = b"redaction corpus secret";

struct Go {
    values: BTreeMap<String, Answers>,
}

impl Go {
    fn read() -> Go {
        let values = include_str!("../testdata/values.json");
        Go {
            values: serde_json::from_str(values).unwrap(),
        }
    }

    fn asked(&mut self, name: &str) -> Answers {
        let asked = self.values.remove(name);
        asked.unwrap_or_else(|| panic!("Go prints no {name}"))
    }

    fn agrees(&mut self, name: &str, answer: impl Fn(&str) -> String) {
        for (question, want) in self.asked(name) {
            assert_eq!(answer(&question), want, "{name} of {question:?}");
        }
    }
}

fn unhex(text: &str) -> Vec<u8> {
    let digits = text.as_bytes().chunks(2);
    digits
        .map(|two| u8::from_str_radix(str::from_utf8(two).unwrap(), 16).unwrap())
        .collect()
}

fn two(question: &str) -> (&str, &str) {
    question.split_once('|').unwrap()
}

#[tokio::test]
async fn the_machine_packages_answer_as_go_does() {
    let mut go = Go::read();
    field_tables(&mut go);
    redaction(&mut go);
    shipping(&mut go);
    traces(&mut go);
    health(&mut go);
    vitals(&mut go).await;
    process_records(&mut go);
    processes(&mut go).await;
    failures(&mut go);
    daemon_control(&mut go);
    streams(&mut go);
    let left: Vec<_> = go.values.keys().collect();
    assert!(left.is_empty(), "nothing compares {left:?}");
}

fn classified(fields: &Fields) -> String {
    let mut all: Vec<String> = fields
        .iter()
        .map(|(path, field)| format!("{path} {field:?}"))
        .collect();
    all.sort();
    all.join(", ")
}

fn field_tables(go: &mut Go) {
    go.agrees("analytics.bus_fields", |event| {
        classified(analytics::bus_fields(event))
    });
    go.agrees("analytics.app_fields", |event| {
        classified(analytics::app_fields(event))
    });
    go.agrees("analytics.sample_fields", |sample| {
        classified(analytics::sample_fields(sample))
    });
    go.agrees("analytics.other_fields", |table| {
        classified(match table {
            "run" => analytics::RUN_FIELDS,
            "cli" => analytics::CLI_FIELDS,
            _ => analytics::DERIVED_FIELDS,
        })
    });
}

fn redaction(go: &mut Go) {
    let shapes = include_str!("../../../internal/analytics/testdata/payload-shapes.json");
    let shapes: BTreeMap<String, Option<Box<serde_json::value::RawValue>>> =
        serde_json::from_str(shapes).unwrap();
    go.agrees("analytics.redact_recorded", |event| {
        let payload = shapes[event].as_ref().map_or("", |payload| payload.get());
        analytics::redact(payload, analytics::bus_fields(event), SECRET).unwrap_or_default()
    });
    let fields: &Fields = &[
        ("kind", Field::Safe),
        ("items.kind", Field::Safe),
        ("id", Field::Id),
        ("panes.id", Field::Id),
        ("by", Field::Actor),
    ];
    go.agrees("analytics.redact", |payload| {
        analytics::redact(payload, fields, SECRET).unwrap_or_default()
    });
    go.agrees("analytics.redact_deep", |depth| {
        let half = depth.parse::<usize>().unwrap() / 2;
        let nested = "{\"a\":[".repeat(half) + &"]}".repeat(half);
        let redacted = analytics::redact(&nested, fields, SECRET);
        redacted.unwrap_or_default().len().to_string()
    });
    let derived = Derived {
        session: Some(SessionTraits {
            harness: "claude".into(),
            model: String::new(),
            model_requested: "opus".into(),
            launch: Launch::Crew,
            state: String::new(),
        }),
        repo: Some(RepoTraits {
            agents_md: true,
            claude_md: false,
            worktree: false,
            remote: true,
        }),
    };
    go.agrees("analytics.props", |payload| {
        analytics::props(payload, fields, SECRET, &derived).unwrap_or_default()
    });
    go.agrees("analytics.hash", |subject| {
        analytics::hash_subject(SECRET, subject)
    });
}

fn shipping(go: &mut Go) {
    go.agrees("analytics.on_machine", |machine| {
        Stream(Stream::BUS.into()).on_machine(machine).0
    });
    go.agrees("analytics.batch", |records| {
        let records: Vec<Record> = serde_json::from_str(records).unwrap();
        let batch = Batch {
            build: Build {
                version: "v1".into(),
                commit: "c".into(),
                channel: "dev".into(),
                build_time: "now".into(),
                fingerprint: "f<>".into(),
                protocol: "9".into(),
                os: "linux".into(),
                arch: "amd64".into(),
                dirty: true,
                ..Build::default()
            },
            records,
        };
        let written = analytics::write_batch(&batch).unwrap();
        let mut lines = String::new();
        flate2::read::GzDecoder::new(&written[..])
            .read_to_string(&mut lines)
            .unwrap();
        lines
    });
    go.agrees("analytics.refusal", |answer| {
        let (status, body) = two(answer);
        RefusalError::of(status.parse().unwrap(), body.as_bytes()).to_string()
    });
}

fn traces(go: &mut Go) {
    let at = parse_rfc3339("2026-01-02T03:04:05.12Z").unwrap();
    let seen = |outcome, observed_at, recorded_at| Observation {
        source: "a".into(),
        outcome,
        observed_at,
        recorded_at,
        ..Observation::default()
    };
    let micros = Duration::from_micros;
    let observations = [
        Observation::default(),
        Observation {
            source: "hook".into(),
            claim: "idle".into(),
            outcome: Outcome::Applied,
            cause: "c".into(),
            reason: "r".into(),
            detail: "a \"b\"\n\x01é".into(),
            ..Observation::default()
        },
        seen(Outcome::Vetoed, Some(at), None),
        seen(Outcome::Discarded, Some(at), Some(at + micros(1_500_600))),
        seen(Outcome::Skipped, Some(at), Some(at - micros(1_500_600))),
        seen(Outcome::Observed, Some(at), Some(at - micros(400))),
    ];
    go.agrees("statetrace.log_line", |which| {
        observations[which.parse::<usize>().unwrap()].log_line("s-1")
    });
    go.agrees("statetrace.ring", |sources| {
        let mut ring = Ring::new(3);
        for (second, source) in (0..).zip(sources.chars()) {
            ring.record(Observation {
                source: source.into(),
                recorded_at: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(second)),
                ..Observation::default()
            });
        }
        let shown = |seen: &Observation| {
            let at = seen.recorded_at.unwrap();
            let at = at.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs();
            format!("{} x{} at {at}", seen.source, seen.repeats)
        };
        let kept: Vec<String> = ring.snapshot().iter().map(shown).collect();
        kept.join(", ")
    });
}

fn health(go: &mut Go) {
    go.agrees("machinehealth.of", |vitals| {
        let (health, reason) = machinehealth::of(&serde_json::from_str(vitals).unwrap());
        format!("{health}|{reason}")
    });
}

async fn vitals(go: &mut Go) {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Asked {
        machine: Value,
        folders: Vec<String>,
    }
    for (question, want) in go.asked("machinevitals.described") {
        let asked: Asked = serde_json::from_str(&question).unwrap();
        unsafe { std::env::set_var(ENV_VITALS, asked.machine.to_string()) };
        let sampler = Sampler::new(Clock::default());
        let background = CancelCtx::background();
        let read = sampler
            .read(&background, &asked.folders, true)
            .await
            .unwrap();
        let pressure = &read.pressure;
        let mut answer = format!(
            "{} {} {} {} {} {} {} {} {}",
            read.capacity.cores,
            read.capacity.memory,
            read.busy_cores,
            read.load1,
            read.memory_available,
            pressure.cpu.unwrap(),
            pressure.memory.is_none(),
            pressure.io.unwrap(),
            pressure.memory_level.unwrap().as_str(),
        );
        for disk in read.disks {
            let folders = disk.folders.join("+");
            answer += &format!(" {}={folders}:{}/{}", disk.path, disk.free, disk.total);
        }
        assert_eq!(answer, want, "{question}");
    }
}

fn process_records(go: &mut Go) {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_str().unwrap().to_string();
    go.agrees("procreap.entry", |entry| {
        let entry: Entry = serde_json::from_str(entry).unwrap();
        let path = path("made/e.json");
        here(|fs| entry.write(fs, &path)).unwrap();
        fs::read_to_string(path).unwrap()
    });
    go.agrees("procreap.read", |stored| {
        let path = path("read.json");
        fs::write(&path, stored).unwrap();
        match here(|fs| Entry::read(fs, &path)) {
            Ok(entry) => json(&entry).unwrap(),
            Err(err) => format!("error: {err}").replace(&path, "PATH"),
        }
    });
}

async fn processes(go: &mut Go) {
    for (script, want) in go.asked("supervise.exit") {
        let mut shell = attn_rt::process::command("/bin/sh");
        shell.args(["-c", &script]);
        let exit = start_command(shell, None).await.unwrap().wait().await;
        let code = exit
            .exit_code
            .map_or("none".into(), |code| code.to_string());
        let got = format!("{code}|{}|{}|{exit}", exit.signal, exit.error);
        assert_eq!(got, want, "{script}");
    }
    for (program, want) in go.asked("supervise.start_error") {
        let started = start_command(attn_rt::process::command(&program), None).await;
        assert_eq!(started.err().unwrap(), want, "{program}");
    }
    let at = parse_rfc3339("2026-01-02T03:04:05.12Z");
    let exit = |at, exit_code, signal: &str, error: &str| Exit {
        at,
        exit_code,
        signal: signal.into(),
        error: error.into(),
    };
    let exits = [
        exit(None, None, "", ""),
        exit(None, Some(3), "", ""),
        exit(None, Some(3), "killed", ""),
        exit(None, None, "killed", " boom "),
        exit(at, None, "", "boom"),
        exit(at, None, "", ""),
    ];
    go.agrees("supervise.exit_text", |which| {
        exits[which.parse::<usize>().unwrap()].to_string()
    });
}

fn failures(go: &mut Go) {
    go.agrees("jobs.diagnostic", |question| {
        let (unit, times) = two(question);
        let failure = Failure::from("x").with_diagnostic(&unit.repeat(times.parse().unwrap()));
        let diagnostic = failure.diagnostic();
        if diagnostic.len() <= 64 {
            return diagnostic.into();
        }
        let hash = analytics::hash_subject(SECRET, diagnostic);
        format!("{} {hash}", diagnostic.len())
    });
}

fn daemon_control(go: &mut Go) {
    let entries =
        |text: &str, between| -> Vec<String> { text.split(between).map(str::to_string).collect() };
    go.agrees("daemonctl.birth_env", |env| {
        daemonctl::birth_env(&entries(env, '|')).join("|")
    });
    go.agrees("daemonctl.home_unit", |question| {
        let (executable, env) = two(question);
        daemonctl::home_unit_text(executable, &entries(env, ';'))
    });
    let dir = tempfile::tempdir().unwrap();
    let pid_path = dir.path().join("attn.pid").to_str().unwrap().to_string();
    let note = dir.path().join("daemon-stop.json");
    go.agrees("daemonctl.stop_note", |question| {
        let (pid, reason) = two(question);
        let pid = pid.parse().unwrap();
        here(|fs| daemonctl::write_stop_note(fs, &pid_path, pid, reason)).unwrap();
        fs::read_to_string(&note).unwrap()
    });
    go.agrees("daemonctl.read_stop_note", |stored| {
        fs::write(&note, stored).unwrap();
        let read = here(|fs| daemonctl::read_stop_note(fs, &pid_path)).unwrap();
        let read = read.unwrap();
        format!("{}|{}", read.pid, read.reason)
    });
    here(|fs| daemonctl::remove_stop_note(fs, &pid_path)).unwrap();
    here(|fs| daemonctl::remove_stop_note(fs, &pid_path)).unwrap();
    let gone = here(|fs| daemonctl::read_stop_note(fs, &pid_path));
    assert_eq!(gone, Ok(None));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "a draft is left");
}

fn streams(go: &mut Go) {
    for (loads, messages) in go.asked("courier.stream") {
        let mut inflater = Inflater::default();
        for (load, message) in loads.split('|').zip(messages.split('|')) {
            let [_, fresh, deflated] = message.split(' ').collect::<Vec<_>>()[..] else {
                panic!("{message}");
            };
            let load_of_go = inflater.inflate(&unhex(deflated), fresh == "true").unwrap();
            assert_eq!(load_of_go, &load.as_bytes()[1..]);
        }
    }
    for (load, deflated) in go.asked("courier.whole") {
        assert_eq!(
            courier::inflate(&unhex(&deflated)).unwrap(),
            load.as_bytes()
        );
        assert_eq!(
            courier::inflate(&courier::deflate(load.as_bytes())).unwrap(),
            load.as_bytes()
        );
    }
}

#[test]
fn chromium_helpers_are_grouped_by_the_role_chromium_started_them_for() {
    let network = "--utility-sub-type=network.mojom.NetworkService";
    let storage = "--utility-sub-type=storage.mojom.StorageService";
    let audio = "--utility-sub-type=audio.mojom.AudioService";
    for (args, role) in [
        (
            &["--type=renderer", "--lang=en-US"][..],
            Some(attn_processes::ROLE_CHROMIUM_RENDERER),
        ),
        (
            &["--type=gpu-process"],
            Some(attn_processes::ROLE_CHROMIUM_GPU),
        ),
        (
            &["--type=utility", network],
            Some(attn_processes::ROLE_CHROMIUM_NETWORK),
        ),
        (
            &["--type=utility", storage],
            Some(attn_processes::ROLE_CHROMIUM_STORAGE),
        ),
        (
            &["--type=utility", audio],
            Some(attn_processes::ROLE_CHROMIUM_UTILITY),
        ),
        (
            &["--type=utility"],
            Some(attn_processes::ROLE_CHROMIUM_UTILITY),
        ),
        (
            &[network, "--type=utility"],
            Some(attn_processes::ROLE_CHROMIUM_NETWORK),
        ),
        (&["-l"], None),
        (&[], None),
    ] {
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        assert_eq!(attn_processes::chromium_role(&args), role, "{args:?}");
    }
}
