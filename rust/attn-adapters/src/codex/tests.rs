//! Codex's answers, against the recorded ones.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use attn_foundation::command::{Caller, Refusal, SessionInstructionsArgs};
use attn_foundation::launchmodel::LaunchModel;
use attn_harness::harness::{
    CompactionResult, FixableError, Input, Kind, LaunchOptions, LaunchRequest, McpServer,
    ModelDiscoverer, OneShot, OneShotFailure, OneShotRequest, OneShotResult, Outcome, Reason,
    SessionFacts, StoredConversation,
};
use attn_harness::headless::{TaskProvider, TaskRequest, set_context_window_cap};
use attn_harness::{Error, RawJson};
use attn_protocol::Session;
use attn_rt::golang::rfc3339;
use attn_rt::{CancelCtx, CtxError};
use attn_test_programs::write_program;
use futures_util::future::BoxFuture;
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::mpsc;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message as Sent;

use super::cli::{self, CodexCli};
use super::compact::{CompactingCodex, Compactions, ResumedConversation, compact};
use super::instructions::run_session_instructions;
use super::instructions_service::CONVERSATION_MAX;
use super::models::{self, CodexModelDiscoverer, read_codex_models};
use super::trust::{
    FolderTrusts, TrustConfig, codex_config_path, codex_home, read_codex_folder_trust,
};
use super::{hooks, oneshot, transcript};
use crate::release;
use crate::testhost::TestHost;

/// Passed only when what a test waits for never comes.
const HANG_GUARD: Duration = Duration::from_mins(1);

/// Held by a test that sets the cap of the context window, or shows a command that carries it.
static WINDOW: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

static GO: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../testdata/codex.json")).unwrap());

fn answers(what: &str) -> impl Iterator<Item = (&'static Value, &'static Value)> {
    let answers = GO[what].as_array().unwrap();
    assert!(!answers.is_empty());
    answers.iter().map(|answer| (&answer["in"], &answer["out"]))
}

fn text<'v>(from: &'v Value, key: &str) -> &'v str {
    from[key].as_str().unwrap_or_default()
}

fn strings(from: &Value) -> Vec<String> {
    let all = from.as_array().into_iter().flatten();
    all.map(|one| one.as_str().unwrap().into()).collect()
}

async fn soon<T>(wait: impl Future<Output = T>) -> T {
    tokio::time::timeout(HANG_GUARD, wait).await.unwrap()
}

#[test]
fn a_launch_passes_what_go_passes() {
    for (asked, go) in answers("launches") {
        let req = LaunchRequest {
            terminal: attn_harness::harness::TerminalID::new(text(asked, "terminal")),
            dir: text(asked, "dir").into(),
            conversation: text(asked, "conversation").into(),
            picker: asked["picker"] == true,
            initial_prompt: text(asked, "prompt").into(),
            options: LaunchOptions {
                model: LaunchModel::recorded(text(asked, "model")),
                effort: text(asked, "effort").into(),
                context_cap: asked["cap"].as_i64().unwrap_or_default(),
                ..LaunchOptions::default()
            },
            ..LaunchRequest::new(Reason::Start, attn_harness::harness::SessionID::default())
        };
        let args = cli::build_args(text(asked, "executable"), &req, text(asked, "remote"));
        let env = cli::build_env(&req, text(asked, "socket"), text(asked, "wrapper"));
        assert_eq!(json!({"args": args, "env": env}), *go, "{asked}");
    }
}

#[test]
fn a_headless_task_passes_what_go_passes() {
    let _window = WINDOW.blocking_lock();
    for (asked, go) in answers("headless") {
        let request = TaskRequest {
            model: text(asked, "model").into(),
            reasoning_effort: text(asked, "effort").into(),
            extra_writable_roots: strings(&asked["roots"]),
            ..TaskRequest::default()
        };
        let window = asked["window"].as_i64().unwrap_or_default();
        let instructions = text(asked, "instructions");
        set_context_window_cap(window);
        let ours = json!({
            "tools": cli::headless_args(&request, window, instructions),
            "free": cli::tool_free_headless_args(&request, window, instructions),
            "config": cli::codex_tool_free_config(&["a".to_string(), "b.c".into()].into()),
        });
        assert_eq!(ours, *go, "{asked}");
    }
    set_context_window_cap(0);
}

#[test]
fn codex_gets_the_environment_that_go_gives_it() {
    // SAFETY: only Rust reads this process's environment, and its reads and writes take one lock.
    unsafe { std::env::set_var("ATTN_TOOL_HOME", "/home/me") };
    let env = cli::headless_env();
    let extra = env.extra.as_ref().unwrap();
    let own = ["CODEX_HOME= /c/../d ".to_string()];
    let ours = json!({
        "names": env.names,
        "prefixes": env.prefixes,
        "home": extra(&["PATH=/bin".into(), "CODEX_HOME= ".into()]),
        "own": extra(&["CODEX_HOME=/c".into()]).len(),
        "paths": [codex_config_path(&[]), codex_config_path(&own), codex_home(&own)],
    });
    assert_eq!(ours, GO["environment"]);
}

#[test]
fn the_shared_server_starts_with_the_hooks_and_hashes_of_go() {
    for (asked, go) in answers("overrides") {
        let asked = strings(asked);
        let ours = hooks::generate_codex_server_config_overrides(&asked[0], &asked[1], &asked[2]);
        assert_eq!(json!(ours), *go);
    }
}

#[test]
fn a_plugins_servers_are_set_as_go_sets_them() {
    for (asked, go) in answers("plugins") {
        let pairs = |key: &str| -> BTreeMap<String, String> {
            serde_json::from_value(asked[key].clone()).unwrap_or_default()
        };
        let server = McpServer {
            name: text(asked, "name").into(),
            url: text(asked, "url").into(),
            command: text(asked, "command").into(),
            args: strings(&asked["args"]),
            headers: pairs("headers"),
            env: pairs("env"),
            ..McpServer::default()
        };
        let settings = hooks::codex_plugin_mcp_servers(&[server], &|name| format!("<{name}>"));
        let ours: Vec<String> = settings.iter().map(|set| set.override_text()).collect();
        assert_eq!(json!(ours), *go, "{asked}");
    }
}

#[test]
fn what_a_headless_codex_wrote_reads_as_in_go() {
    for (stdout, go) in answers("stdout") {
        let stdout = stdout.as_str().unwrap().as_bytes();
        let usage = cli::turn_usage(stdout);
        let ours = json!({
            "text": cli::final_text(stdout),
            "failure": cli::reported_failure(stdout),
            "usage": [usage.input_tokens, usage.cached_input_tokens, usage.cache_write_input_tokens, usage.output_tokens],
        });
        assert_eq!(ours, *go);
    }
}

fn unhex(hex: &str) -> Vec<u8> {
    let digits = hex.as_bytes().chunks(2);
    digits
        .map(|two| u8::from_str_radix(str::from_utf8(two).unwrap(), 16).unwrap())
        .collect()
}

#[tokio::test]
async fn a_model_catalog_reads_as_in_go() {
    for (says, go) in answers("models") {
        let says = unhex(says.as_str().unwrap());
        let mut asked = Vec::new();
        let read = read_codex_models(&CancelCtx::background(), &says[..], &mut asked).await;
        let shown = String::from_utf8_lossy(&says);
        assert_eq!(String::from_utf8(asked).unwrap(), go["asked"], "{shown}");
        match (read, go["error"].as_str()) {
            (Ok(models), None) => assert_eq!(json!(models), go["models"], "{shown}"),
            (Err(_), Some("no such JSON")) => {}
            (Err(err), Some(go)) => assert_eq!(err.to_string(), go, "{shown}"),
            (read, go) => panic!("{shown}: {read:?}, and in Go {go:?}"),
        }
    }
}

fn script(dir: &Path, name: &str, body: &str) -> String {
    let path = dir.join(name);
    write_program(&path, body, 0o755);
    path.to_str().unwrap().into()
}

#[tokio::test]
async fn models_are_asked_of_an_app_server_that_is_then_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let home = home.to_str().unwrap();
    let host = TestHost::new();
    *host.env.lock() = vec!["PATH=/usr/bin:/bin".into(), format!("CODEX_HOME={home}")];
    let codex = script(
        dir.path(),
        "codex",
        r#"#!/bin/sh
echo $$ "$1" "$PWD" > "$CODEX_HOME/ran"
read -r _; echo '{"id":1,"result":{}}'
read -r _; read -r _; echo '{"id":2,"result":{"data":[{"id":"sol","isDefault":true}]}}'
read -r _; echo '{"id":3,"result":{"config":{}}}'
exec sleep 1000
"#,
    );
    let ctx = CancelCtx::background();
    let discoverer = CodexModelDiscoverer(&*host);
    let models = soon(discoverer.discover_harness_models(&ctx, &codex, home)).await;
    assert_eq!(models.unwrap()[0].id, "sol");
    let ran = fs::read_to_string(dir.path().join("ran")).unwrap();
    let ran: Vec<&str> = ran.split_whitespace().collect();
    assert_eq!(ran[1..], ["app-server", home]);
    assert!(!Path::new("/proc").exists() || !Path::new(&format!("/proc/{}", ran[0])).exists());
}

#[tokio::test]
async fn a_model_discovery_that_ends_early_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_str().unwrap();
    let host = TestHost::new();
    *host.env.lock() = vec!["PATH=/usr/bin:/bin".into(), format!("CODEX_HOME={home}")];
    let discoverer = CodexModelDiscoverer(&*host);
    let (ctx, stop) = CancelCtx::background().with_cancel();
    let fifo = dir.path().join("started");
    let made = std::process::Command::new("mkfifo").arg(&fifo).status();
    assert!(made.unwrap().success());
    let silent = script(
        dir.path(),
        "silent",
        "#!/bin/sh\necho > \"$CODEX_HOME/started\"\nexec sleep 1000\n",
    );
    let started = tokio::fs::read(&fifo);
    let asking = discoverer.discover_harness_models(&ctx, &silent, home);
    let stopping = async {
        started.await.unwrap();
        drop(stop);
    };
    let (stopped, ()) = soon(async { tokio::join!(asking, stopping) }).await;
    let stopped = stopped.unwrap_err();
    assert_eq!(
        stopped.to_string(),
        "codex model discovery: context canceled"
    );
    let cause = stopped.source().unwrap().downcast_ref::<CtxError>();
    assert_eq!(cause, Some(&CtxError::Canceled));

    let after = discoverer
        .discover_harness_models(&ctx, &silent, home)
        .await;
    let after = after.unwrap_err().to_string();
    assert_eq!(after, "start Codex model discovery: context canceled");

    let ctx = CancelCtx::background();
    let missing = discoverer.discover_harness_models(&ctx, "no-such-codex", home);
    assert_eq!(
        missing.await.unwrap_err().to_string(),
        "start Codex model discovery: exec: \"no-such-codex\": executable file not found in $PATH"
    );
    let unknown = models::models(&*host, &ctx).await;
    assert_eq!(unknown.unwrap_err().to_string(), "no codex was found");
}

#[tokio::test]
async fn models_are_listed_though_codex_never_tells_its_configuration() {
    let (codex, attn) = tokio::io::duplex(1 << 16);
    let (asked, mut says) = tokio::io::split(codex);
    let (stdout, stdin) = tokio::io::split(attn);
    let (ctx, stop) = CancelCtx::background().with_cancel();
    let answering = async {
        let listed =
            b"{\"id\":1} {\"id\":2,\"result\":{\"data\":[{\"id\":\"sol\",\"isDefault\":true}]}}";
        says.write_all(listed).await.unwrap();
        let mut lines = BufReader::new(asked).lines();
        while let Some(line) = lines.next_line().await.unwrap() {
            if line.contains("config/read") {
                return drop(stop);
            }
        }
    };
    let reading = read_codex_models(&ctx, stdout, stdin);
    let (models, ()) = soon(async { tokio::join!(reading, answering) }).await;
    let models = models.unwrap();
    assert_eq!((&models[0].id[..], models[0].default), ("sol", Some(true)));
}

fn folders() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    let at = root.to_str().unwrap();
    for folder in [
        "shop/.git/worktrees/nightly",
        "shop/pkg2",
        "shop--nightly",
        "notes",
    ] {
        fs::create_dir_all(root.join(folder)).unwrap();
    }
    let gitdir = format!("{at}/shop--nightly/.git\n");
    fs::write(root.join("shop/.git/worktrees/nightly/gitdir"), gitdir).unwrap();
    let git = format!("gitdir: {at}/shop/.git/worktrees/nightly\n");
    fs::write(root.join("shop--nightly/.git"), git).unwrap();
    fs::write(root.join("shop/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
    symlink(root.join("shop"), root.join("link")).unwrap();
    let at = at.to_string();
    (dir, at)
}

fn shown(root: &str, ended: Result<(), Error>) -> String {
    ended.map_or_else(
        |err| err.to_string().replace(root, "ROOT"),
        |()| String::new(),
    )
}

/// The TOML reader words the errors of its own.
fn same_error(ours: &str, go: &str) -> bool {
    let known = |text: &str| {
        text.split_once(": toml: ")
            .map(|(before, _)| before.to_string())
    };
    let defined = go.contains("already been defined") || go.contains("already created");
    match defined {
        true => known(ours) == known(go) && known(go).is_some(),
        false => ours == go,
    }
}

/// Go extends an inline table of projects, which leaves a file that Codex itself, and Rust's TOML, cannot read.
#[tokio::test]
async fn the_trust_list_is_read_and_extended_as_in_go() {
    for (asked, go) in answers("trust") {
        let (_dir, root) = folders();
        let (raw, folder) = (asked[0].as_str().unwrap(), asked[1].as_str().unwrap());
        let home = Path::new(&root).join("home");
        let path = home.join("config.toml");
        if raw != "none" {
            fs::create_dir(&home).unwrap();
            fs::set_permissions(&home, fs::Permissions::from_mode(0o750)).unwrap();
            fs::write(&path, raw.replace("ROOT", &root)).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        }
        let host = TestHost::new();
        *host.env.lock() = vec![format!("CODEX_HOME={}", home.display())];
        let folder = format!("{root}/{folder}");
        match read_codex_folder_trust(&*host, &folder).await {
            Ok(trust) => {
                assert_eq!(trust.saved, go["saved"], "{asked}");
                assert_eq!(json!([trust.known(false), trust.known(true)]), go["known"]);
            }
            Err(err) => assert_eq!(shown(&root, Err(err)), go["error"], "{asked}"),
        }
        let trusting = FolderTrusts::default().trust(&*host, &folder).await;
        if raw.starts_with("projects = {") && !text(go, "file").ends_with("}\n") {
            assert!(shown(&root, trusting).contains("cannot extend value of type inline table"));
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                raw.replace("ROOT", &root)
            );
            continue;
        }
        let (ours, theirs) = (shown(&root, trusting), text(go, "trusting"));
        assert!(
            same_error(&ours, theirs),
            "{asked}: {ours}, and in Go {theirs}"
        );
        let written = fs::read_to_string(&path).unwrap().replace(&root, "ROOT");
        assert_eq!(written, go["file"], "{asked}");
        let mode = |path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(format!("{:o} {:o}", mode(&home), mode(&path)), go["modes"]);
    }
}

#[tokio::test]
async fn launches_at_once_each_add_their_folder_to_the_trust_list() {
    let (_dir, root) = folders();
    let host = TestHost::new();
    *host.env.lock() = vec![format!("CODEX_HOME={root}/home")];
    let trusts = FolderTrusts::default();
    let adding = (0..20).map(|at| {
        let (trusts, host, folder) = (&trusts, &host, format!("{root}/new-{}", at % 10));
        async move { trusts.trust(&**host, &folder).await.unwrap() }
    });
    futures_util::future::join_all(adding).await;
    let raw = fs::read(format!("{root}/home/config.toml")).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&raw).matches("[projects.").count(),
        10
    );
    assert!(TrustConfig::parse("", raw).is_ok());
}

#[tokio::test]
async fn an_automation_runs_only_in_the_folders_that_go_lets_it() {
    let (_dir, root) = folders();
    fs::create_dir(format!("{root}/home")).unwrap();
    let host = TestHost::new();
    *host.env.lock() = vec![format!("CODEX_HOME={root}/home")];
    for (asked, go) in answers("unattended") {
        let saved = asked["saved"].as_object().into_iter().flatten();
        let saved: Vec<String> = saved
            .map(|(dir, level)| format!("[projects.\"{root}/{dir}\"]\ntrust_level = {level}\n"))
            .collect();
        fs::write(format!("{root}/home/config.toml"), saved.concat()).unwrap();
        let folder = format!("{root}/{}", text(asked, "folder"));
        let trusts = FolderTrusts::default();
        let refused = trusts.refuse_unknown(&*host, &folder, asked["trusts"] == true);
        let refused = refused.await;
        let fix = refused.as_ref().err();
        let fix = fix.and_then(|err| err.downcast_ref::<FixableError>());
        let fix = fix.map(|err| format!("{} {}", err.fix.harness, err.fix.dir));
        let fix = fix.unwrap_or_default().replace(&root, "ROOT");
        assert_eq!(fix, text(go, "fix"), "{asked}");
        assert_eq!(shown(&root, refused), go["error"], "{asked}");
    }
}

#[tokio::test]
async fn the_users_own_servers_are_named_as_in_go() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    for (raw, go) in answers("servers") {
        let _ = fs::remove_file(&path);
        if raw != "none" {
            fs::write(&path, raw.as_str().unwrap()).unwrap();
        }
        let names = oneshot::codex_user_mcp_servers(path.to_str().unwrap()).await;
        assert_eq!(json!({"names": names.unwrap(), "error": ""}), *go, "{raw}");
    }
    let folder = oneshot::codex_user_mcp_servers(dir.path().to_str().unwrap()).await;
    let says = format!("read {}: is a directory", dir.path().display());
    assert_eq!(folder.unwrap_err().to_string(), says);
    fs::write(&path, "x = [").unwrap();
    let broken = oneshot::codex_user_mcp_servers(path.to_str().unwrap()).await;
    let broken = broken.unwrap_err().to_string();
    let says = format!("read the MCP servers in {}: ", path.display());
    assert!(broken.starts_with(&says), "{broken}");
}

#[test]
fn a_transcript_tells_of_the_turns_that_the_user_stopped() {
    let own = Mutex::new(vec!["mine".to_string()]);
    let took_own = Arc::new(move |turn: &str| {
        let mut own = own.lock();
        let was = own.len();
        own.retain(|own| own != turn);
        own.len() < was
    });
    let mut watcher = transcript::watcher(took_own).unwrap();
    for (line, go) in answers("transcripts") {
        let line = line.as_str().unwrap();
        if line.is_empty() {
            let now = std::time::SystemTime::UNIX_EPOCH;
            assert_eq!(watcher.quiet_since(Some(now)), None);
            let skipped = watcher.skip_classification("", "", now);
            assert_eq!(skipped.as_deref(), go[0].as_str());
            continue;
        }
        let said = watcher.handle_line(line.as_bytes());
        let at = said.abort_at.map(rfc3339).unwrap_or_default();
        let ours = json!([said.log, said.title, said.aborted, said.abort_detail, at]);
        assert_eq!(ours, *go, "{line}");
    }
}

#[test]
fn the_question_of_trust_is_known_by_its_choice() {
    for (screen, go) in answers("screens") {
        let shows = transcript::shows_folder_trust_question(screen.as_str().unwrap());
        assert_eq!(json!(shows), *go, "{screen}");
    }
}

#[test]
fn versions_are_ordered_as_go_orders_them() {
    let versions: Vec<_> = answers("versions").collect();
    for (version, go) in &versions {
        let version = version.as_str().unwrap();
        let others = versions.iter().map(|(other, _)| other.as_str().unwrap());
        let order = others.map(|other| match release::compare(version, other) {
            Ordering::Less => '<',
            Ordering::Equal => '=',
            Ordering::Greater => '>',
        });
        let order: String = order.collect();
        let ours = json!({"released": release::released(version), "order": order});
        assert_eq!(ours, **go, "{version}");
    }
}

#[test]
fn a_compaction_ends_when_its_conversation_is_idle_again() {
    let mut compactions = Compactions::default();
    for step in strings(&GO["compactions"]) {
        let (does, _) = step.split_once(" = ").unwrap();
        let words: Vec<&str> = does.split(' ').collect();
        let mut ended = String::new();
        match words[0] {
            "arm" => compactions.arm(words[1], &format!("s-{}", words[2]), words[2]),
            "disarm" => compactions.disarm(words[1]),
            status => {
                if let Some(done) = compactions.step(words[1], status) {
                    ended = format!("{} {}", done.session, done.delivery);
                }
            }
        }
        assert_eq!(format!("{does} = {ended}"), step);
    }
}

#[derive(Default)]
struct FakeCodex {
    unreachable: bool,
    lost: bool,
    status: &'static str,
    refuses: bool,
    did: Arc<Mutex<Vec<String>>>,
    armed: Arc<Mutex<Compactions>>,
}

struct FakeResumed {
    status: &'static str,
    refuses: bool,
    did: Arc<Mutex<Vec<String>>>,
}

impl CompactingCodex for FakeCodex {
    type Server = Arc<Mutex<Compactions>>;
    type Resumed = FakeResumed;

    async fn control(&self, ctx: &CancelCtx, profile: &str) -> Result<Self::Server, Error> {
        assert!(ctx.deadline().is_some());
        self.did.lock().push(format!("control {profile}"));
        match self.unreachable {
            true => Err("no server".into()),
            false => Ok(self.armed.clone()),
        }
    }

    async fn resume(
        &self,
        _ctx: &CancelCtx,
        _server: &Self::Server,
        session: &str,
        conversation: &str,
    ) -> Result<FakeResumed, Error> {
        self.did
            .lock()
            .push(format!("resume {session} {conversation}"));
        match self.lost {
            true => Err("no conversation".into()),
            false => Ok(FakeResumed {
                status: self.status,
                refuses: self.refuses,
                did: self.did.clone(),
            }),
        }
    }

    fn compactions<R>(server: &Self::Server, work: impl FnOnce(&mut Compactions) -> R) -> R {
        work(&mut server.lock())
    }
}

impl ResumedConversation for FakeResumed {
    fn status(&self) -> &str {
        self.status
    }

    async fn call(&self, method: &str, params: Value) -> Result<(), Error> {
        self.did.lock().push(format!("{method} {params}"));
        match self.refuses {
            true => Err("refused".into()),
            false => Ok(()),
        }
    }

    async fn unsubscribe(self) {
        self.did.lock().push("unsubscribe".into());
    }
}

#[tokio::test]
async fn a_compaction_is_asked_of_an_idle_conversation_and_its_failure_told() {
    const START: &str = "thread/compact/start {\"threadId\":\"c\"}";
    let fake = |status| FakeCodex {
        status,
        ..FakeCodex::default()
    };
    let unreachable = FakeCodex {
        unreachable: true,
        ..fake("")
    };
    let lost = FakeCodex {
        lost: true,
        ..fake("")
    };
    let refusing = FakeCodex {
        refuses: true,
        ..fake("idle")
    };
    let (reached, resumed) = ("control work", "resume s c");
    let busy = "busy: shared Codex conversation c is running a turn";
    let none = "the shared Codex session has no conversation yet";
    let cases = [
        (
            fake("idle"),
            "c",
            Outcome::Taken,
            "",
            None,
            vec![reached, resumed, START, "unsubscribe"],
        ),
        (
            fake("active"),
            "c",
            Outcome::Deferred,
            busy,
            None,
            vec![reached, resumed, "unsubscribe"],
        ),
        (
            refusing,
            "c",
            Outcome::Taken,
            "",
            Some(("thread/compact/start: refused", false)),
            vec![reached, resumed, START, "unsubscribe"],
        ),
        (
            unreachable,
            "c",
            Outcome::Taken,
            "",
            Some(("no server", true)),
            vec![reached],
        ),
        (
            lost,
            "c",
            Outcome::Taken,
            "",
            Some(("no conversation", true)),
            vec![reached, resumed],
        ),
        (
            fake("idle"),
            "",
            Outcome::Taken,
            "",
            Some((none, true)),
            vec![],
        ),
    ];
    let input = Input {
        id: "d".into(),
        ..Input::default()
    };
    for (codex, conversation, outcome, reason, failed, did) in cases {
        let host = TestHost::new();
        let target = target(conversation);
        let custody = compact(&*host, &codex, &target, &input).await;
        assert_eq!((custody.outcome, &custody.reason[..]), (outcome, reason));
        assert_eq!(custody.at.is_some(), outcome == Outcome::Taken);
        assert_eq!(*codex.did.lock(), did);
        let told = host.compactions.lock();
        let told = told.first().map(|(session, told)| {
            assert_eq!(
                (session.as_str(), &told.input[..], told.result),
                ("s", "d", CompactionResult::Failed)
            );
            (&told.reason[..], told.turn_unknown)
        });
        assert_eq!(told, failed);
        let mut armed = codex.armed.lock();
        armed.step("c", "active");
        let waits = armed.step("c", "idle").is_some();
        assert_eq!(
            waits,
            codex.status == "idle" && !codex.refuses && conversation == "c"
        );
    }
    let approving = Input {
        pending_approval: true,
        ..input
    };
    let codex = fake("idle");
    let custody = compact(&*TestHost::new(), &codex, &target("c"), &approving).await;
    assert_eq!(custody.outcome, Outcome::NotMine);
    assert!(codex.did.lock().is_empty());
}

fn target(conversation: &str) -> SessionFacts {
    SessionFacts {
        session: attn_harness::harness::SessionID::new("s"),
        harness: "codex".into(),
        kind: Kind::Terminal,
        profile: "work".into(),
        lifetime: None,
        terminal: attn_harness::harness::TerminalID::default(),
        conversation: conversation.into(),
        path: String::new(),
        run: String::new(),
        run_owner: String::new(),
        route: String::new(),
    }
}

/// Answers one connection as the script says, and gives what it was asked.
fn answer_shared_call(socket: &Path, script: &Value) -> mpsc::UnboundedReceiver<Value> {
    let listener = UnixListener::bind(socket).unwrap();
    let (tell, asked) = mpsc::unbounded_channel();
    let script = script.clone();
    tokio::spawn(async move {
        let mut ws = accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        while let Some(Ok(message)) = ws.next().await {
            let message = match message {
                Sent::Text(message) => message,
                Sent::Pong(_) => {
                    tell.send(json!({"method": "pong"})).unwrap();
                    continue;
                }
                _ => continue,
            };
            let call: Value = serde_json::from_str(&message).unwrap();
            let method = text(&call, "method").to_string();
            let id = call["id"].clone();
            tell.send(call).unwrap();
            let reply = match &method[..] {
                "initialize" => r#""result":{}"#,
                "thread/start" => text(&script, "thread"),
                "turn/start" => text(&script, "turn"),
                "turn/interrupt" => r#""result":{}"#,
                _ => continue,
            };
            let reply = format!(r#"{{"id":{id},{reply}}}"#);
            let _ = ws.send(Sent::text(reply)).await;
            if method == "turn/start" {
                for event in strings(&script["events"]) {
                    let _ = ws.send(Sent::text(event)).await;
                }
                if script["ping"] == true {
                    let _ = ws.send(Sent::Ping("read".into())).await;
                }
                if script["close"] == true {
                    return;
                }
            }
        }
    });
    asked
}

fn question(asked: &Value) -> OneShotRequest {
    OneShotRequest {
        model: text(asked, "model").into(),
        system: text(asked, "system").into(),
        effort: text(asked, "effort").into(),
        input: text(asked, "input").into(),
        dir: text(asked, "dir").into(),
        ..OneShotRequest::default()
    }
}

#[tokio::test]
async fn the_shared_server_answers_a_one_shot_as_in_go() {
    let _window = WINDOW.lock().await;
    for (script, go) in answers("calls") {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_str().unwrap();
        let socket = dir.path().join("codex.sock");
        fs::write(dir.path().join("config.toml"), text(script, "config")).unwrap();
        let mut asked = answer_shared_call(&socket, script);
        let host = TestHost::new();
        *host.env.lock() = vec![format!("CODEX_HOME={home}")];
        let req = question(&script["request"]);
        let ctx = CancelCtx::background();
        let result = oneshot::run_one_shot(&*host, socket.to_str().unwrap(), &ctx, req);
        let result = match soon(result).await {
            Ok(result) => {
                assert_eq!(go["error"], Value::Null);
                result
            }
            Err(failure) => {
                assert_eq!(failure.error.to_string(), text(go, "error"));
                OneShotResult::default()
            }
        };
        assert_eq!(result.text, go["text"]);
        let usage = [
            result.usage.tokens_in,
            result.usage.tokens_out,
            result.usage.cache_read,
            result.usage.cache_write,
        ];
        let wants =
            ["In", "Out", "CacheRead", "CacheWrite"].map(|key| go["usage"][key].as_i64().unwrap());
        assert_eq!(usage, wants);
        let mut calls = Vec::new();
        while let Some(mut call) = soon(asked.recv()).await {
            let cwd = text(&call["params"], "cwd").to_string();
            if !cwd.is_empty() && text(&script["request"], "dir").is_empty() {
                let name = Path::new(&cwd).file_name().unwrap().to_str().unwrap();
                call["params"]["cwd"] = name.starts_with("attn-one-shot-").into();
            }
            calls.push(call);
        }
        assert_eq!(Value::from(calls), go["asked"]);
    }
}

#[tokio::test]
async fn a_one_shot_that_is_called_off_interrupts_its_turn() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("codex.sock");
    let script = json!({
        "thread": r#""result":{"thread":{"id":"t1"}}"#,
        "turn": r#""result":{"turn":{"id":"u1"}}"#,
        "ping": true,
    });
    let mut asked = answer_shared_call(&socket, &script);
    let host = TestHost::new();
    *host.env.lock() = vec![format!("CODEX_HOME={}", dir.path().display())];
    let (ctx, stop) = CancelCtx::background().with_cancel();
    let req = question(&json!({"input": "x"}));
    let asking = oneshot::run_one_shot(&*host, socket.to_str().unwrap(), &ctx, req);
    let watching = async {
        let mut stop = Some(stop);
        while let Some(call) = asked.recv().await {
            match text(&call, "method") {
                "pong" => drop(stop.take()),
                "turn/interrupt" => return call["params"].clone(),
                _ => {}
            }
        }
        Value::Null
    };
    let (ended, interrupted) = soon(async { tokio::join!(asking, watching) }).await;
    assert_eq!(ended.unwrap_err().error.to_string(), "context canceled");
    assert_eq!(interrupted, json!({"threadId": "t1", "turnId": "u1"}));
}

const STAND_IN: &str = r#"#!/bin/sh
cat > "$CODEX_HOME/prompt"
printf '%s\n' "$PWD" "$@" > "$CODEX_HOME/args"
for arg; do case "$last" in --output-schema) cat "$arg" > "$CODEX_HOME/schema";; esac; last=$arg; done
cat "$CODEX_HOME/says"
exit "$(cat "$CODEX_HOME/exits")"
"#;

#[tokio::test]
async fn a_headless_codex_runs_as_in_go() {
    let _window = WINDOW.lock().await;
    for (asked, go) in answers("tasks") {
        let dir = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(dir.path()).unwrap();
        let at = home.to_str().unwrap();
        fs::write(home.join("says"), text(asked, "says")).unwrap();
        fs::write(home.join("exits"), asked["exits"].to_string()).unwrap();
        let request = TaskRequest {
            executable: script(&home, "codex", STAND_IN),
            model: "gpt-6".into(),
            prompt: "the prompt".into(),
            work_dir: at.into(),
            disable_tools: asked["free"] == true,
            output_schema: RawJson::new(text(asked, "schema")),
            system_prompt: text(asked, "system").into(),
            user_env: vec!["PATH=/usr/bin:/bin".into(), format!("CODEX_HOME={at}")],
            ..TaskRequest::default()
        };
        let ctx = CancelCtx::background();
        let ran = soon(CodexCli.run_headless_task(&ctx, request)).await;
        let error = ran.as_ref().err().map(|err| err.error.to_string());
        let result = ran.unwrap_or_default();
        let mut ours = json!({
            "error": error.unwrap_or_default(),
            "text": result.text,
            "usage": [result.input_tokens, result.cache_read_tokens, result.cache_write_tokens, result.output_tokens],
        });
        for name in ["prompt", "args", "schema"] {
            let raw = fs::read_to_string(home.join(name)).unwrap_or_default();
            let raw = raw.replace(at, "HOME");
            let lines = raw.split('\n').map(|line| match line.split_once('=') {
                _ if line.contains("codex-output-schema-") => {
                    format!("SCHEMA.{}", line.rsplit_once('.').unwrap().1)
                }
                Some((key @ "model_instructions_file", _)) => key.into(),
                _ => line.into(),
            });
            ours[name] = lines.collect();
        }
        assert_eq!(ours, *go);
    }
}

#[tokio::test]
async fn a_one_shot_with_a_schema_runs_its_own_codex() {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().to_str().unwrap();
    let says = r#"{"type":"item.completed","item":{"type":"agent_message","text":"own"}}"#;
    fs::write(dir.path().join("says"), says).unwrap();
    fs::write(dir.path().join("exits"), "0").unwrap();
    let host = TestHost::new();
    *host.env.lock() = vec!["PATH=/usr/bin:/bin".into(), format!("CODEX_HOME={at}")];
    let req = OneShotRequest {
        schema: RawJson::new("{}"),
        ..question(&json!({"input": "x", "dir": at}))
    };
    let ctx = CancelCtx::background();
    let unfound = oneshot::run_one_shot(&*host, "/no/socket", &ctx, req.clone()).await;
    let unfound = unfound.unwrap_err().error.to_string();
    assert_eq!(unfound, "resolve codex executable: no codex was found");
    *host.executable.lock() = script(dir.path(), "codex", STAND_IN);
    let answer = soon(oneshot::run_one_shot(&*host, "/no/socket", &ctx, req)).await;
    assert_eq!(answer.unwrap().text, "own");
}

#[derive(Default)]
struct ScriptedModel {
    answers: Vec<String>,
    asked: Mutex<Vec<OneShotRequest>>,
}

impl OneShot for ScriptedModel {
    fn run<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        req: OneShotRequest,
    ) -> BoxFuture<'a, Result<OneShotResult, OneShotFailure>> {
        assert!(ctx.deadline().is_some());
        let mut asked = self.asked.lock();
        let answer = self.answers[asked.len()].clone();
        asked.push(req);
        Box::pin(async move {
            match &answer[..] {
                "fails" => Err(Error::from("no model").into()),
                _ => Ok(OneShotResult {
                    text: answer,
                    ..OneShotResult::default()
                }),
            }
        })
    }
}

#[tokio::test]
async fn a_session_is_asked_for_its_instructions_as_in_go() {
    for (asked, go) in answers("instructions") {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl");
        let spoken = r#"{"type":"event_msg","payload":{"type":"user_message","message":"Always run the tests."}}"#;
        let transcript = match text(asked, "transcript") {
            "large" => spoken.replace("Always", &"a".repeat(CONVERSATION_MAX)),
            transcript => transcript.into(),
        };
        if transcript != "none" {
            fs::write(&path, transcript).unwrap();
        }
        let host = TestHost::new();
        *host.env.lock() = vec![format!("CODEX_HOME={}", dir.path().display())];
        let is = text(asked, "session");
        if is != "unresolved" {
            let conversation = if is == "unnamed" { " " } else { "c-1" };
            let stored = StoredConversation {
                conversation: conversation.into(),
                path: path.to_str().unwrap().into(),
            };
            host.sessions
                .stored
                .lock()
                .insert(attn_harness::harness::SessionID::new("s-1"), stored);
        }
        if is != "gone" {
            host.sessions.all.lock().push(Session {
                id: attn_harness::harness::SessionID::new("s-1"),
                agent: if is == "claude" { "claude" } else { "codex" }.into(),
                kind: if is == "chat" {
                    attn_protocol::SessionKind::Chat
                } else {
                    attn_protocol::SessionKind::Terminal
                },
                ..Session::default()
            });
        }
        let model = Arc::new(ScriptedModel {
            answers: strings(&asked["answers"]),
            ..ScriptedModel::default()
        });
        *host.one_shot.lock() = Some(model.clone());
        let args = SessionInstructionsArgs {
            id: "s-1".into(),
            question: text(asked, "question").into(),
        };
        let (ctx, caller) = (CancelCtx::background(), Caller::default());
        let answer = run_session_instructions(&*host, &ctx, &caller, &args);
        match answer.await {
            Ok(then) => {
                let answer = then.result.get();
                let answer = answer.replace(dir.path().to_str().unwrap(), "HOME");
                let answer: Value = serde_json::from_str(&answer).unwrap();
                assert_eq!(answer, go["answer"], "{asked}");
            }
            Err(err) => {
                assert_eq!(err.to_string(), text(go, "error"), "{asked}");
                let code = err
                    .downcast_ref::<Refusal>()
                    .map(|refused| &refused.code[..]);
                assert_eq!(code, go["code"].as_str(), "{asked}");
            }
        }
        let requests = model.asked.lock();
        let requests = requests.iter().map(|req| json!({"model": req.model, "effort": req.effort, "input": req.input, "schema": req.schema.text()}));
        assert_eq!(json!(requests.collect::<Vec<_>>()), go["asked"], "{asked}");
        assert_eq!(json!(host.log()), go["log"], "{asked}");
    }
}
