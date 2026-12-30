//! What attn asks of Claude Code and makes of its answers, against the recorded values.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod world;

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_adapters::claude::{ClaudeHarness, Cli, identity};
use attn_foundation::launchmodel::LaunchModel;
use attn_harness::harness::*;
use attn_harness::{Named, RawJson, cause};
use attn_protocol::{GetScreenSnapshotResultMessage, HarnessModel};
use attn_rt::{CancelCtx, Clock, files, golang};
use attn_transcript::prompts;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use world::{World, assert_same_error, shown_error, soon, world, write};

const CONVERSATION: &str = "0b8a9499-aaf0-4c17-976a-0dda54fa0b07";
const UNKNOWN: &str = "11111111-2222-4333-8444-555555555555";

fn go<T: DeserializeOwned>(section: &str) -> T {
    let values = include_str!("../testdata/claude.json");
    let mut values: Value = serde_json::from_str(values).unwrap();
    serde_json::from_value(values[section].take()).unwrap()
}

#[derive(Deserialize)]
struct Launch {
    bits: u32,
    #[serde(default)]
    config: String,
    argv: Vec<String>,
    env: Vec<String>,
    executable: String,
    title: String,
    login: bool,
    err: String,
    fix: String,
    said: Vec<String>,
}

fn launch_request(world: &World, bits: u32) -> LaunchRequest {
    let on = |bit: u32| bits & (1 << bit) != 0;
    let mut answers = world.answers.lock();
    (answers.tools, answers.servers) = (None, Vec::new());
    answers.configured = String::new();
    let mut req = LaunchRequest {
        terminal: attn_harness::harness::TerminalID::new("t-1"),
        profile: "p-1".into(),
        dir: "/work.d/shop".into(),
        lifecycle: "run-1".into(),
        picker: on(1),
        trusted_folder: on(15),
        ..LaunchRequest::new(Reason::Start, attn_harness::harness::SessionID::new("s-1"))
    };
    if on(0) {
        req.conversation = CONVERSATION.into();
    }
    if on(2) {
        answers.tools = Some(AgentTools {
            url: "http://127.0.0.1:1/mcp?a=<b>&c".into(),
            credential: "secret".into(),
            name: "attn".into(),
            description: "Tools".into(),
            instructions: if on(3) { "The map of attn" } else { "" }.into(),
        });
    }
    if on(4) {
        let server = |name: &str, url: &str, command: &str| McpServer {
            name: name.into(),
            url: url.into(),
            command: command.into(),
            ..McpServer::default()
        };
        let pair = |name: &str, value: &str| (name.to_string(), value.to_string());
        answers.servers = vec![
            server("ATTN", "http://taken", ""),
            server("", "http://nameless", ""),
            server("nothing", "", ""),
            McpServer {
                headers: BTreeMap::from([pair("B", "2"), pair("A", "1")]),
                ..server("web", "http://web/<x>", "unused")
            },
            McpServer {
                args: vec!["--a".into(), "é".into()],
                env: BTreeMap::from([pair("K", "v")]),
                ..server("local", "", "serve")
            },
            server("bare", "", "run"),
        ];
    }
    if on(5) {
        req.awareness_dirs = [" /a ", "", "/b c"].map(String::from).into();
    }
    if on(6) {
        (req.options.model, req.options.effort) =
            (LaunchModel::recorded(" claude-opus-5-6 "), "high".into());
    }
    (req.options.yolo, req.options.auto_approve) = (on(7), on(8));
    if on(9) {
        req.options.context_cap = 200_000;
    }
    if on(10) {
        req.guidance = prompts::Launch {
            self_report_pull_requests: true,
            garden: true,
            garden_beds: "attn, <land>".into(),
            asks: true,
            vent: true,
            crew: "captain".into(),
            ..prompts::Launch::default()
        };
        req.attn_remembers = true;
    }
    if on(11) {
        let spec = &mut req.unattended;
        (spec.agent, spec.model) = ("claude".into(), "sonnet".into());
        (spec.effort, spec.advisor) = ("low".into(), "opus".into());
        spec.executable = "/opt/claude".into();
    }
    if on(12) {
        req.initial_prompt = "-- fix\nthe \"shop\" ".into();
    }
    if on(13) {
        answers.configured = " claude-next ".into();
    }
    if on(14) {
        req.conversation = UNKNOWN.into();
    }
    req
}

#[tokio::test(flavor = "multi_thread")]
async fn a_launch_runs_the_command_that_go_runs() {
    let world = world(Clock::default()).await;
    let ctx = CancelCtx::background();
    let adapter = ClaudeHarness::new(world.clone());
    let texts: Vec<String> = go("texts");
    let home = world.path("home");
    let kept = home.join(format!(".claude/projects/-elsewhere/{CONVERSATION}.jsonl"));
    write(&kept, "{}\n", 0o600);
    let config = home.join(".claude.json");
    for want in go::<Vec<Launch>>("launches") {
        let case = format!("bits {:b}, config {:?}", want.bits, want.config);
        let request = launch_request(&world, want.bits);
        if !want.config.is_empty() {
            write(&config, &want.config, 0o600);
        }
        let launched = soon("a launch", adapter.launch(&ctx, request)).await;
        if !want.config.is_empty() {
            fs::remove_file(&config).unwrap();
        }
        assert_same_error(&world.shown(&shown_error(&launched)), &want.err, &case);
        let fix = launched
            .as_ref()
            .err()
            .and_then(|err| cause::<FixableError>(&**err));
        let fix = fix.map(|fixable| format!("{}|{}", fixable.fix.harness, fixable.fix.dir));
        assert_eq!(fix.unwrap_or_default(), want.fix, "{case}");
        let command = launched.unwrap_or_default();
        let argv: Vec<String> = command.argv.iter().map(|arg| world.shown(arg)).collect();
        assert_eq!(argv.len(), want.argv.len(), "{case}: {argv:?}");
        for (arg, want) in argv.iter().zip(&want.argv) {
            let text = want.strip_prefix("TEXT ");
            let want = text.map_or(want, |at| &texts[at.parse::<usize>().unwrap()]);
            assert_eq!(arg, want, "{case}");
        }
        let env: Vec<String> = command.env.iter().map(|entry| world.shown(entry)).collect();
        assert_eq!(env, want.env, "{case}");
        assert_eq!(command.executable, want.executable, "{case}");
        let title = command.title_signals.map_or("", Named::as_str);
        assert_eq!(
            (title, command.login_shell),
            (&*want.title, want.login),
            "{case}"
        );
        let said = world.said(want.said.len()).await;
        assert_eq!(said.len(), want.said.len(), "{case}: {said:?}");
        for (said, want) in said.iter().zip(&want.said) {
            assert_same_error(said, want, &case);
        }
    }
    adapter.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_automation_under_an_empty_git_folder_stops_where_claude_would_ask() {
    let world = world(Clock::default()).await;
    let adapter = ClaudeHarness::new(world.clone());
    let above = world.path("work");
    fs::create_dir_all(above.join("outer/.git")).unwrap();
    fs::create_dir_all(above.join("outer/inner")).unwrap();
    let above = fs::canonicalize(above).unwrap();
    let outer = above.join("outer");
    let config = world.path("home/.claude.json");
    for (trusted, asks_about) in [(&above, Some(&outer)), (&outer, None)] {
        let projects =
            json!({"projects": {trusted.to_str().unwrap(): {"hasTrustDialogAccepted": true}}});
        write(&config, &projects.to_string(), 0o600);
        let mut request = launch_request(&world, 1 << 11);
        request.dir = outer.join("inner").to_str().unwrap().into();
        let launched = adapter.launch(&CancelCtx::background(), request).await;
        let fix = launched
            .as_ref()
            .err()
            .and_then(|err| cause::<FixableError>(&**err))
            .map(|fixable| Path::new(&fixable.fix.dir));
        assert_eq!(fix, asks_about.map(|dir| &**dir), "{trusted:?} trusted");
        assert_eq!(
            launched.is_err(),
            asks_about.is_some(),
            "{trusted:?} trusted"
        );
    }
    adapter.stop().await;
}

#[derive(Deserialize)]
struct Trusted {
    config: String,
    folder: String,
    mode: u32,
    linked: bool,
    result: String,
    err: String,
}

#[tokio::test(flavor = "multi_thread")]
async fn trusting_a_folder_leaves_the_users_config_as_go_does() {
    let world = world(Clock::default()).await;
    let adapter = ClaudeHarness::new(world.clone());
    for (at, want) in go::<Vec<Trusted>>("trusts").into_iter().enumerate() {
        let case = format!("case {at}: {:?} in {}", want.folder, want.config);
        let dir = world.path(&format!("trust-{at}"));
        world.answers.lock().login_env = vec![format!("CLAUDE_CONFIG_DIR={}", dir.display())];
        let path = dir.join(".claude.json");
        let target = match want.linked {
            true => dir.join("kept/config.json"),
            false => path.clone(),
        };
        write(&target, &want.config, want.mode);
        if want.linked {
            std::os::unix::fs::symlink("kept/config.json", &path).unwrap();
        }
        let trusted = adapter.trust().unwrap().trust_folder(&want.folder).await;
        let result = fs::read_to_string(&target).unwrap();
        if want.err == "panic" {
            trusted.unwrap();
            let config: Value = serde_json::from_str(&result).unwrap();
            let project = &config["projects"][&want.folder];
            assert_eq!(project["hasTrustDialogAccepted"], true, "{case}");
        } else {
            assert_eq!(result, want.result, "{case}");
            assert_eq!(
                trusted.is_err(),
                want.err == "refused",
                "{case}: {trusted:?}"
            );
        }
        let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, want.mode, "{case}");
        assert_eq!(path.is_symlink(), want.linked, "{case}");
        let mut left: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        left.retain(|name| name != ".claude.json" && name != "kept");
        assert!(left.is_empty(), "{case}: left {left:?}");
    }
}

#[derive(Deserialize)]
struct Play {
    name: String,
    play: Vec<String>,
    argv: Option<Vec<String>>,
    env: Option<Vec<String>>,
    read: Option<Vec<String>>,
    result: Value,
    err: String,
}

const NAMED: [&str; 8] = [
    "CLAUDECODE",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_ARTIFACT",
    "CLAUDE_AGENT_SDK_VERSION",
    "CLAUDE_CODE_DISABLE_AUTO_MEMORY",
    "ANTHROPIC_OF_THE_TEST",
    "SECRET_OF_THE_TEST",
];

const LOGIN: [&str; 5] = [
    "CLAUDECODE=1",
    "CLAUDE_CODE_SESSION_ID=parent",
    "CLAUDE_CODE_ENTRYPOINT=cli",
    "ANTHROPIC_OF_THE_TEST=a b",
    "SECRET_OF_THE_TEST=1",
];

/// Compares what the stand-in logged: its arguments, the named part of its environment, and what it read.
fn assert_logged(world: &World, dir: &Path, want: &Play) {
    let (Some(argv), Some(env), Some(read)) = (&want.argv, &want.env, &want.read) else {
        return;
    };
    let case = &want.name;
    let folder = dir.file_name().unwrap().to_str().unwrap();
    let log = |name: &str| {
        let text = fs::read(dir.join(name)).unwrap_or_default();
        let text = world.shown(&String::from_utf8(text).unwrap());
        text.replace(folder, "claude-N")
    };
    let logged = log("argv");
    let args = logged.strip_suffix('\0').map(|args| args.split('\0'));
    assert_eq!(
        args.into_iter().flatten().collect::<Vec<_>>(),
        *argv,
        "{case}"
    );
    let logged = log("env");
    let named = |line: &&str| NAMED.contains(&line.split('=').next().unwrap());
    let mut entries: Vec<&str> = logged.lines().filter(named).collect();
    entries.sort_unstable();
    assert_eq!(entries, *env, "{case}");
    let frames = log("said");
    let frames = frames.lines().map(|line| {
        let mut frame: Value = serde_json::from_str(line).unwrap();
        frame.as_object_mut().unwrap().remove("request_id");
        frame
    });
    let wanted = read
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    assert_eq!(
        frames.collect::<Vec<_>>(),
        wanted.collect::<Vec<_>>(),
        "{case}"
    );
}

async fn logged_in() -> Arc<World> {
    let world = world(Clock::default()).await;
    world.answers.lock().login_env = LOGIN.map(String::from).into();
    world
}

#[tokio::test(flavor = "multi_thread")]
async fn a_discovery_reads_what_go_reads() {
    let world = logged_in().await;
    let ctx = CancelCtx::background();
    for want in go::<Vec<Play>>("discoveries") {
        let dir = world.stand_in(&want.play);
        let folder = dir.file_name().unwrap().to_str().unwrap();
        let shown = |text: &str| world.shown(text).replace(folder, "claude-N");
        let adapter = ClaudeHarness::new(world.clone());
        let models = soon(&want.name, adapter.models(&ctx, "", false)).await;
        assert_same_error(&shown(&shown_error(&models)), &want.err, &want.name);
        assert_logged(&world, &dir, &want);
        let list: Vec<HarnessModel> = models.map(|models| models.list).unwrap_or_default();

        let cli = Cli::new(world.clone());
        let executable = world.answers.lock().executable.clone();
        let found = soon(&want.name, cli.discover(&ctx, &executable)).await;
        let found = found.unwrap_or_default();
        let again = cli.found(&executable).await;
        write(&dir.join("claude"), "#!/bin/sh\n# updated\n", 0o755);
        let stale = cli.found(&executable).await.is_some();
        let account = &found.account;
        let answered = json!({
            "models": list,
            "health": shown(&found.health()),
            "version": found.version,
            "known": again.is_some_and(|again| again.version == found.version),
            "stale": stale,
            "account": format!(
                "{}|{}|{}|{}|{}|{}|{}|{}",
                account.email,
                account.organization,
                account.token_source,
                account.api_key_source,
                account.api_provider,
                account.signed_in(),
                account.signs_out(),
                account.label(),
            ),
        });
        assert_eq!(answered, want.result, "{}", want.name);
    }
}

#[derive(Deserialize)]
struct Question {
    model: String,
    effort: String,
    system: String,
    input: String,
    schema: String,
    cost: String,
    dir: String,
    turns: i64,
}

fn question(play: &Play) -> OneShotRequest {
    let asked: Question = serde_json::from_value(play.result["question"].clone()).unwrap();
    OneShotRequest {
        profile: String::new(),
        model: asked.model,
        effort: asked.effort,
        system: asked.system,
        input: asked.input,
        schema: RawJson::new(asked.schema),
        dir: asked.dir,
        bound: Bound {
            max_turns: asked.turns,
            max_cost_usd: asked.cost,
        },
    }
}

type Answered = Result<OneShotResult, OneShotFailure>;

fn assert_answered(world: &World, answered: Answered, want: &Play) {
    let case = &want.name;
    let err = world.shown(&shown_error(&answered));
    let result = answered.unwrap_or_else(|failed| *failed.result);
    let usage = &result.usage;
    let shown = json!({
        "question": want.result["question"],
        "model": result.model,
        "text": result.text,
        "structured": result.structured.text(),
        "diagnostics": result.diagnostics,
        "failure": result.failure_output,
        "usage": format!(
            "{}|{}|{}|{}|{}|{}|{}",
            usage.tokens_in,
            usage.tokens_out,
            usage.cache_read,
            usage.cache_write,
            golang::float(usage.cost_usd),
            usage.model_time.as_millis(),
            usage.turns,
        ),
    });
    for (name, value) in shown.as_object().unwrap() {
        assert_eq!(*value, want.result[name], "{case}: {name}");
    }
    assert_same_error(&err, &want.err, case);
}

fn assert_no_folder_left(world: &World, case: &str) {
    let left = fs::read_dir(world.path("tmp")).unwrap();
    let left: Vec<_> = left.map(|entry| entry.unwrap().file_name()).collect();
    assert!(left.is_empty(), "{case}: left {left:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_one_shot_asks_and_answers_as_gos() {
    let world = logged_in().await;
    let ctx = CancelCtx::background();
    for want in go::<Vec<Play>>("one_shots") {
        let dir = world.stand_in(&want.play);
        let one_shot = ClaudeHarness::new(world.clone()).one_shot().unwrap();
        let answered = soon(&want.name, one_shot.run(&ctx, question(&want))).await;
        assert_logged(&world, &dir, &want);
        assert_answered(&world, answered, &want);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spare_answers_one_question_as_gos() {
    let world = logged_in().await;
    let ctx = CancelCtx::background();
    for want in go::<Vec<Play>>("spares") {
        let dir = world.stand_in(&want.play);
        let harness = ClaudeHarness::new(world.clone());
        let spare = harness.spare_starter().unwrap().start_spare(&ctx).await;
        let spare = spare.unwrap();
        let answered = soon(&want.name, spare.answer(&ctx, question(&want))).await;
        let again = soon(&want.name, spare.answer(&ctx, question(&want))).await;
        soon(&want.name, spare.close()).await;
        assert_logged(&world, &dir, &want);
        assert_eq!(shown_error(&again), want.result["again"], "{}", want.name);
        let unusable = answered.as_ref().err();
        let unusable = unusable.is_some_and(|err| cause::<SpareUnusable>(err).is_some());
        assert_eq!(unusable, want.result["unusable"], "{}", want.name);
        assert_answered(&world, answered, &want);
        assert_no_folder_left(&world, &want.name);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_one_shot_ends_its_program() {
    let world = logged_in().await;
    let said = world.stand_in(&[".".into()]).join("said");
    let made = std::process::Command::new("mkfifo").arg(&said).status();
    assert!(made.unwrap().success());
    let one_shot = ClaudeHarness::new(world.clone()).one_shot().unwrap();
    let (ctx, cancel) = CancelCtx::background().with_cancel();
    let asked = OneShotRequest {
        input: "x".into(),
        ..OneShotRequest::default()
    };
    let run = one_shot.run(&ctx, asked);
    let program = tokio::task::spawn_blocking(move || {
        let mut said = BufReader::new(fs::File::open(said).unwrap());
        said.read_line(&mut String::new()).unwrap();
        cancel.cancel();
        said.read_to_end(&mut Vec::new()).unwrap();
    });
    let ends = soon("the end of the program", async {
        tokio::join!(run, program)
    });
    let (answered, ended) = ends.await;
    assert!(answered.is_err());
    ended.unwrap();
}

/// What the stand-in finds in the folder for temporary files, once it gets to that step.
async fn temporary_files(listed: &Path) -> String {
    let listed = listed.to_path_buf();
    let read = tokio::task::spawn_blocking(move || fs::read_to_string(listed).unwrap());
    soon("the program's step", read).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_spare_or_answer_ends_the_program_and_then_removes_its_folder() {
    let claimed = go::<Vec<Play>>("spares").remove(0);
    let ctx = CancelCtx::background();
    let steps = ["?", ".", "?"].map(String::from);
    for (initialized, answers) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("initialized {initialized}, answers {answers}");
        let world = logged_in().await;
        let begin = &claimed.play[..if initialized { 2 } else { 0 }];
        let listed = world.stand_in(&[begin, &steps].concat()).join("tmp");
        let made = std::process::Command::new("mkfifo").arg(&listed).status();
        assert!(made.unwrap().success());
        let harness = ClaudeHarness::new(world.clone());
        let spare = harness.spare_starter().unwrap().start_spare(&ctx).await;
        let mut spare = Some(spare.unwrap());
        if answers {
            tokio::select! {
                _ = spare.as_ref().unwrap().answer(&ctx, question(&claimed)) => panic!("{case}: answered"),
                _ = temporary_files(&listed) => {}
            }
        } else {
            temporary_files(&listed).await;
            spare = None;
        }
        let at_the_end = temporary_files(&listed).await;
        assert!(
            at_the_end.contains("attn-one-shot-"),
            "{case}: {at_the_end}"
        );
        if let Some(spare) = spare {
            soon(&case, spare.close()).await;
        }
        world.life().end();
        soon(&case, world.life().wait(|_| {})).await;
        assert_no_folder_left(&world, &case);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spare_that_attn_refuses_while_it_stops_leaves_no_folder() {
    let world = logged_in().await;
    world.life().end();
    let harness = ClaudeHarness::new(world.clone());
    let ctx = CancelCtx::background();
    let refused = harness.spare_starter().unwrap().start_spare(&ctx).await;
    assert!(refused.is_err());
    assert_no_folder_left(&world, "refused");
}

#[test]
fn a_launch_drops_the_variables_of_its_parent() {
    for [env, want] in go::<Vec<[Option<Vec<String>>; 2]>>("identities") {
        assert_eq!(identity(&env.unwrap_or_default()), want.unwrap_or_default());
    }
}

#[derive(Deserialize)]
struct Screen {
    screen: String,
    suggests: bool,
    asks: bool,
}

#[tokio::test]
async fn a_screen_shows_what_go_sees_in_it() {
    let adapter = ClaudeHarness::new(world(Clock::default()).await);
    for want in go::<Vec<Screen>>("screens") {
        let snapshot = GetScreenSnapshotResultMessage {
            screen_snapshot: Some(BASE64_STANDARD.encode(&want.screen)),
            ..GetScreenSnapshotResultMessage::default()
        };
        let suggests = adapter.screen_reader().unwrap();
        let suggests = suggests.shows_composer_suggestion(&snapshot);
        let asks = adapter.folder_trust_reader().unwrap();
        let asks = asks.shows_folder_trust_question(&want.screen);
        assert_eq!(
            (suggests, asks),
            (want.suggests, want.asks),
            "{:?}",
            want.screen
        );
    }
}

#[tokio::test]
async fn a_suggestion_is_told_from_a_draft_as_claude_code_2_1_358_draws_them() {
    let adapter = ClaudeHarness::new(world(Clock::default()).await);
    let reader = adapter.screen_reader().unwrap();
    let earlier = "\x1b[0m\x1b[38;2;168;168;168m\x1b[48;2;50;50;50m❯ \x1b[0m\x1b[38;2;255;255;255m\x1b[48;2;50;50;50mrun the tests 3\x1b[0m\r\n";
    let rule = "\x1b[0m\x1b[38;2;136;136;136m────────\x1b[0m\r\n";
    for (composer, suggests) in [
        ("❯\u{a0}\x1b[0m\x1b[2mrun the tests again\x1b[0m\r\n", true),
        ("❯\u{a0}draft words\r\n", false),
        ("❯\u{a0}\x1b[0m\x1b[38;5;2m/compact\x1b[0m\r\n", false),
        ("❯\u{a0}\r\n", false),
    ] {
        let screen = format!("{earlier}{rule}{composer}{rule}");
        let snapshot = GetScreenSnapshotResultMessage {
            screen_snapshot: Some(BASE64_STANDARD.encode(&screen)),
            ..GetScreenSnapshotResultMessage::default()
        };
        let shown = reader.shows_composer_suggestion(&snapshot);
        assert_eq!(shown, suggests, "{composer:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn conversations_are_found_and_kept_as_go_does() {
    let world = world(Clock::default()).await;
    let ctx = CancelCtx::background();
    let want: Value = go("files");
    let projects = world.path("home/.claude/projects");
    let main = format!("{CONVERSATION}.jsonl");
    write(&projects.join("-a").join(&main), "short\n", 0o600);
    write(&projects.join("-b").join(&main), "the longest\n", 0o600);
    for (path, text) in [
        (format!("-b/{CONVERSATION}/subagents/x.jsonl"), "x"),
        (format!("-c/{CONVERSATION}/y"), "y"),
        (format!("-c/{UNKNOWN}/alone"), ""),
    ] {
        write(&projects.join(path), text, 0o600);
    }
    std::os::unix::fs::symlink("/etc/passwd", projects.join("-c").join(&main)).unwrap();
    let adapter = ClaudeHarness::new(world.clone());
    let store = adapter.conversations();

    let keeper = adapter.keeper().unwrap();
    let ids = [CONVERSATION, UNKNOWN, "../x", &CONVERSATION.to_uppercase()].map(String::from);
    let found = files::here(|fs| keeper.conversation_files(fs, &ids));
    let found = found.into_iter().map(|(id, paths)| {
        let paths: Vec<String> = paths.iter().map(|path| world.shown(path)).collect();
        (id, paths)
    });
    assert_eq!(json!(found.collect::<BTreeMap<_, _>>()), want["found"]);
    for (case, kept) in want["kept"].as_object().unwrap() {
        let (id, name) = case.split_once('|').unwrap();
        assert_eq!(keeper.classify_file(id, name) as i64, *kept, "{case}");
    }
    for (path, id) in want["ids"].as_object().unwrap() {
        assert_eq!(store.id_from_path(path), *id, "{path}");
    }
    for (id, path) in want["located"].as_object().unwrap() {
        let conversation = ConversationRef {
            id: id.clone(),
            ..ConversationRef::default()
        };
        let located = store.locate(&conversation).await;
        assert_eq!(world.shown(&located), *path, "{id}");
    }
    for id in [CONVERSATION, UNKNOWN, "../x"] {
        for dir in ["/work.d/shop", "/b", "", "/up/.."] {
            let launched = adapter.launch(
                &ctx,
                LaunchRequest {
                    terminal: attn_harness::harness::TerminalID::new("t-1"),
                    dir: dir.into(),
                    conversation: id.into(),
                    ..LaunchRequest::new(Reason::Start, attn_harness::harness::SessionID::default())
                },
            );
            let err = world.shown(&shown_error(&launched.await));
            let project = projects.join(dir.replace(['/', '.'], "-"));
            let text = fs::read_to_string(project.join(format!("{id}.jsonl")));
            let restored = format!("{err}|{}", text.unwrap_or_default());
            let case = format!("{id}|{dir}");
            assert_eq!(restored, want["restored"][&case], "{case}");
        }
    }
    adapter.stop().await;
}

#[tokio::test]
async fn a_transcripts_lines_say_what_go_reads_in_them() {
    let adapter = ClaudeHarness::new(world(Clock::default()).await);
    let mut watcher = adapter.transcript().unwrap().watcher().unwrap();
    let want: Value = go("lines");
    let unix = |at: SystemTime| at.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs();
    for (line, seen) in want["lines"].as_object().unwrap() {
        let read = watcher.handle_line(line.as_bytes());
        let read = format!(
            "{}|{}|{}|{}|{}",
            read.title,
            read.aborted,
            read.abort_detail,
            read.abort_at.map_or(0, unix),
            read.log
        );
        assert_eq!(read, *seen, "{line}");
    }
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(NOON);
    for (case, skip) in want["skips"].as_object().unwrap() {
        let (state, seen) = case.split_once('|').unwrap();
        let skipped = watcher.skip_classification(state, seen, now);
        let skipped = format!("{}|{}", skipped.is_some(), skipped.unwrap_or_default());
        assert_eq!(skipped, *skip, "{case}");
    }
}

/// 2026-12-20T12:00:00Z.
const NOON: u64 = 1_797_768_000;

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_is_classified_only_from_a_turn_written_before_the_classification_began() {
    let world = world(Clock::default()).await;
    let adapter = ClaudeHarness::new(world.clone());
    let began = SystemTime::UNIX_EPOCH + Duration::from_secs(NOON) + Duration::from_millis(746);
    let at = |millis: i64| match millis < 0 {
        true => began - Duration::from_millis(millis.unsigned_abs()),
        false => began + Duration::from_millis(millis.unsigned_abs()),
    };
    let turn = |asked: i64, answered: i64, id: &str, text: &str| {
        let stamp = |millis| golang::rfc3339_nano(at(millis));
        format!(
            "{}\n{}\n",
            json!({"type": "user", "timestamp": stamp(asked), "message": {"role": "user", "content": "next"}}),
            json!({"type": "assistant", "uuid": id, "timestamp": stamp(answered), "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}}),
        )
    };
    let earlier = turn(-3000, -2000, "turn-1", "Should I land this?");
    let later = turn(100, 200, "turn-2", "Released after mute expired.");
    let flushed_late = turn(-100, 50, "turn-3", "Keep the old import path?");
    let long_ago = turn(-3_601_000, -3_600_000, "turn-0", "Should I land this?");
    let both = format!("{earlier}{later}");
    let after = |millis| {
        Some(UnjudgedReplies {
            after: at(millis),
            before: at(-1000),
        })
    };
    let cases = [
        ("long before it began", &long_ago, "", None, None),
        (
            "long before it began, which no earlier daemon judged",
            &long_ago,
            "",
            after(-7_200_000),
            Some("Should I land this?"),
        ),
        (
            "judged by an earlier daemon",
            &earlier,
            "",
            after(-2000),
            None,
        ),
        (
            "ended before it began",
            &earlier,
            "",
            None,
            Some("Should I land this?"),
        ),
        (
            "flushed late",
            &flushed_late,
            "",
            None,
            Some("Keep the old import path?"),
        ),
        ("earlier one classified", &both, "turn-1", None, None),
        ("earlier one unclassified", &both, "", None, None),
    ];
    let ctx = CancelCtx::background();
    let transcript = adapter.transcript().unwrap();
    let read = cases
        .iter()
        .enumerate()
        .map(async |(n, (name, text, judged, unjudged, want))| {
            let path = world.path(&format!("transcript-{n}.jsonl"));
            write(&path, text, 0o644);
            let ask = VerdictAsk {
                at: began,
                judged_turn: (*judged).into(),
                unjudged: *unjudged,
            };
            let path = path.to_str().unwrap();
            match (transcript.last_assistant(&ctx, path, 500, &ask).await, want) {
                (Ok(reply), Some(want)) => assert_eq!(reply.text, *want, "{name}"),
                (Err(err), None) => assert!(cause::<NoNewAssistantTurn>(&*err).is_some(), "{name}"),
                (reply, _) => panic!("{name}: {reply:?}"),
            }
        });
    futures_util::future::join_all(read).await;
}
