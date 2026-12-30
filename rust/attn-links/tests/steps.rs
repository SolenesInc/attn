//! Replays what Go left behind of each update, build, install and check, with the same tools, pages and files, and with
//! each step broken in the same way.

#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;

use attn_links::bridge::Build;
use attn_links::outpostbuild::{Binaries, Request, acquire, cached};
use attn_links::outpostssh::{self, Client, Failure, Pusher, control_path, exit_instance_masters};
use attn_links::preflight;
use attn_links::selfupdate::{Facts, Install, Line, Log, Plan, check_database, read_staged_build};
use attn_network::enrollment::Home;
use attn_protocol::PROTOCOL_VERSION;
use attn_rt::golang::{quote, tolerant_text};
use attn_rt::{CancelCtx, Clock, CtxError, Lifetime, files};
use attn_test_programs::write_program;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const SCENARIO: &str = "ATTN_LINKS_SCENARIO";
const WORLD: &str = "ATTN_LINKS_WORLD";

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
struct Scenario {
    name: String,
    of: String,
    os: String,
    env: BTreeMap<String, String>,
    files: BTreeMap<String, String>,
    tools: BTreeMap<String, String>,
    machine: BTreeMap<String, String>,
    pages: BTreeMap<String, Page>,
    break_at: u32,
    break_how: String,
    #[serde(rename = "do")]
    act: String,
    with: Value,
    said: Vec<String>,
    steps: Option<Vec<String>>,
    left: Vec<String>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
struct Page {
    status: u16,
    body: String,
    leads: String,
    cut_after: usize,
    cancels: bool,
}

fn scenarios() -> BTreeMap<String, Scenario> {
    let stored = include_str!("../testdata/steps.json");
    let stored: Vec<Scenario> = serde_json::from_str(stored).unwrap();
    let whole: BTreeMap<_, _> = stored
        .into_iter()
        .map(|one| (one.name.clone(), one))
        .collect();
    let fill = |one: &Scenario| match whole.get(&one.of) {
        None => one.clone(),
        Some(of) => Scenario {
            name: one.name.clone(),
            break_at: one.break_at,
            break_how: one.break_how.clone(),
            said: one.said.clone(),
            steps: one.steps.clone(),
            left: one.left.clone(),
            ..of.clone()
        },
    };
    whole
        .iter()
        .map(|(name, one)| (name.clone(), fill(one)))
        .collect()
}

struct World {
    dir: String,
    port: String,
    scenario: Scenario,
    said: Mutex<Vec<String>>,
}

impl World {
    fn real(&self, text: &str) -> String {
        text.replace("{world}", &self.dir)
            .replace("{server}", &format!("http://127.0.0.1:{}", self.port))
            .replace("{port}", &self.port)
            .replace("{protocol}", PROTOCOL_VERSION)
    }

    fn told(&self, text: &str) -> String {
        let mut text = text
            .replace(&self.dir, "{world}")
            .replace(&format!("http://127.0.0.1:{}", self.port), "{server}");
        if self.scenario.act == "preflight" {
            text = text
                .replace(&self.port, "{port}")
                .replace(PROTOCOL_VERSION, "{protocol}");
        }
        unnamed(&text)
    }

    fn say(&self, text: impl AsRef<str>) {
        let told = self.told(text.as_ref());
        self.said.lock().unwrap().push(told);
    }

    fn with(&self, name: &str) -> String {
        self.real(self.scenario.with[name].as_str().unwrap_or_default())
    }

    fn at(&self, path: &str) -> String {
        format!("{}/{path}", self.dir)
    }

    fn plant(&self) {
        let write = |path: &str, content: &str| {
            fs::create_dir_all(Path::new(path).parent().unwrap()).unwrap();
            write_program(path, content, 0o755);
        };
        for (path, content) in &self.scenario.files {
            write(&self.real(path), &self.real(content));
        }
        for (name, script) in &self.scenario.tools {
            write(
                &self.at(&format!("bin/{name}")),
                &self.real(&self.step(name, script)),
            );
        }
        for (name, script) in &self.scenario.machine {
            write(
                &self.at(&format!("bin/{name}")),
                &self.real(&format!("#!/bin/sh\n{script}")),
            );
        }
    }

    fn step(&self, name: &str, script: &str) -> String {
        let broken = match &self.scenario.break_how[..] {
            "exit" => "echo \"error: step $n broke\" >&2; exit 3",
            "kill" => "kill -9 $$",
            "cancel" => "echo > {world}/bin/.reached; exec sleep 1000",
            "after" => "trap 'exit 3' EXIT",
            _ => ":",
        };
        let at = self.scenario.break_at;
        format!(
            "#!/bin/sh\nn=$(($(cat {{world}}/bin/.count 2>/dev/null || echo 0) + 1))\necho $n > {{world}}/bin/.count\nprintf '%s\\n' \"{name} $*\" >> {{world}}/bin/.steps\nif [ $n = {at} ]; then {broken}; fi\n{script}"
        )
    }

    fn left(&self) -> Vec<String> {
        let mut left = Vec::new();
        self.walk(Path::new(&self.dir), &mut left);
        for path in self.scenario.files.keys() {
            if fs::symlink_metadata(self.real(path)).is_err() {
                left.push(format!("gone {}", path.trim_start_matches("{world}")));
            }
        }
        left.sort();
        left
    }

    fn walk(&self, path: &Path, left: &mut Vec<String>) {
        if path == Path::new(&self.at("bin")) {
            return;
        }
        let info = fs::symlink_metadata(path).unwrap();
        let mode = info.permissions().mode();
        let letters = (0..9).map(|bit| match mode & (0o400 >> bit) {
            0 => '-',
            _ => ['r', 'w', 'x'][bit % 3],
        });
        let kind = if info.is_dir() { 'd' } else { '-' };
        let mode: String = std::iter::once(kind).chain(letters).collect();
        let inside = path.to_str().unwrap().trim_start_matches(&self.dir[..]);
        let mut line = format!("{mode} {inside}");
        if info.is_file() {
            let content = tolerant_text(&fs::read(path).unwrap()).into_owned();
            let planted = self.scenario.files.get(&format!("{{world}}{inside}"));
            if planted.is_some_and(|planted| self.real(planted) == content) {
                return;
            }
            line += &format!(" {}", quote(&content));
        }
        if !inside.is_empty() {
            left.push(self.told(&line));
        }
        if info.is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                self.walk(&entry.unwrap().path(), left);
            }
        }
    }
}

/// Puts N for the random part of a staging folder's name.
fn unnamed(text: &str) -> String {
    let mut told = String::new();
    let mut rest = text;
    while let Some(at) = ["build-", "attn-preflight-"]
        .iter()
        .filter_map(|prefix| rest.find(prefix).map(|at| at + prefix.len()))
        .min()
    {
        let (before, after) = rest.split_at(at);
        told += before;
        let name = after
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(after.len());
        let ends = &after[name..];
        let is_name = name >= 6
            && (ends.is_empty() || ["/", ".log", ": "].iter().any(|end| ends.starts_with(end)));
        rest = match is_name {
            true => {
                told.push('N');
                ends
            }
            false => after,
        };
    }
    told + rest
}

async fn serve(
    listener: TcpListener,
    world: &'static World,
    cancel: impl Fn() + Clone + Send + 'static,
) {
    while let Ok((stream, _)) = listener.accept().await {
        let cancel = cancel.clone();
        tokio::spawn(async move { answer(stream, world, cancel).await });
    }
}

async fn answer(mut stream: TcpStream, world: &World, cancel: impl Fn()) {
    let mut asked = Vec::new();
    while !asked.ends_with(b"\r\n\r\n") {
        match stream.read_u8().await {
            Ok(byte) => asked.push(byte),
            Err(_) => return,
        }
    }
    let asked = String::from_utf8(asked).unwrap();
    let mut words = asked.split(' ');
    let (method, path) = (words.next().unwrap(), words.next().unwrap());
    let page = world.scenario.pages.get(path).cloned();
    let page = page.unwrap_or(Page {
        status: 404,
        ..Page::default()
    });
    if page.cancels {
        cancel();
        let _ = stream.read_u8().await;
        return;
    }
    let body = world.real(&page.body);
    let status = match page.status {
        404 => "404 Not Found",
        500 => "500 Internal Server Error",
        503 => "503 Service Unavailable",
        _ if !page.leads.is_empty() => "302 Found",
        _ => "200 OK",
    };
    let leads = match world.real(&page.leads) {
        to if to.is_empty() => to,
        to => format!("Location: {to}\r\n"),
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{leads}Connection: close\r\n\r\n",
        body.len()
    );
    let sent = match page.cut_after {
        _ if method == "HEAD" => "",
        0 => &body[..],
        cut => &body[..cut],
    };
    let _ = stream.write_all(format!("{head}{sent}").as_bytes()).await;
}

/// The process that lives in the world of one scenario. It does nothing in a run of all tests.
#[test]
fn one_scenario() {
    let Ok(scenario) = std::env::var(SCENARIO) else {
        return;
    };
    let scenario = serde_json::from_slice(&fs::read(scenario).unwrap()).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let world: &'static World = Box::leak(Box::new(World {
        dir: std::env::var(WORLD).unwrap(),
        port: listener.local_addr().unwrap().port().to_string(),
        scenario,
        said: Mutex::default(),
    }));
    unsafe {
        libc::umask(0o022);
        for (name, value) in &world.scenario.env {
            std::env::set_var(name, world.real(value));
        }
    }
    world.plant();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(live(world, listener));
}

async fn live(world: &'static World, listener: std::net::TcpListener) {
    let listener = TcpListener::from_std(listener).unwrap();
    let (ctx, cancel) = CancelCtx::background().with_cancel();
    let cancel = std::sync::Arc::new(cancel);
    let ends = {
        let cancel = cancel.clone();
        move || cancel.cancel()
    };
    tokio::spawn(serve(listener, world, ends.clone()));
    if world.scenario.break_how == "cancel" {
        let reached = world.at("bin/.reached");
        std::thread::spawn(move || {
            fs::read(reached).unwrap();
            ends();
        });
    }
    match &world.scenario.act[..] {
        "acquire" => acquires(world, &ctx).await,
        "update" => updates(world, &ctx).await,
        "ssh" => connects(world, &ctx).await,
        "preflight" => checks(world, &ctx).await,
        other => panic!("nothing does {other}"),
    }
    let steps = fs::read_to_string(world.at("bin/.steps")).ok();
    let steps: Option<Vec<String>> =
        steps.map(|steps| world.told(&steps).lines().map(String::from).collect());
    let answer = serde_json::json!({
        "said": *world.said.lock().unwrap(),
        "steps": steps,
        "left": world.left(),
    });
    fs::write(world.at("bin/.answer"), answer.to_string()).unwrap();
}

async fn checks(world: &World, ctx: &CancelCtx) {
    let opts = preflight::Options {
        agent: world.with("agent"),
        agent_source: world.with("agent_source"),
        model: world.with("model"),
        effort: world.with("effort"),
        effort_source: world.with("effort_source"),
        working_dir: world.with("working_dir"),
        app_path: world.with("app_path"),
        ..preflight::Options::default()
    };
    let report = preflight::run(ctx, &opts).await;
    world.say(attn_rt::golang::json(&report).unwrap());
}

fn ended(err: Option<&CtxError>) -> &'static str {
    match err {
        Some(CtxError::Canceled) => "canceled",
        _ => "by itself",
    }
}

async fn acquires(world: &World, ctx: &CancelCtx) {
    let build: Build = serde_json::from_value(world.scenario.with["build"].clone()).unwrap();
    let req = Request {
        build,
        channel: world.with("channel"),
        repository: world.with("repository"),
        release_source: world.with("release_source"),
        cache: world.at("cache"),
        platform: world.with("platform"),
        env: given(),
    };
    let got = acquire(ctx, &req, &mut |phase| world.say(format!("phase {phase}"))).await;
    match got {
        Ok(Binaries { attn, attnd, host }) => {
            world.say(format!("{attn} {attnd} {host}"));
            let kept = files::run(move |fs| cached(fs, &req.cache, &req.build, &req.platform));
            world.say(format!("cached: {}", kept.await.is_some()));
        }
        Err(err) => {
            world.say(format!("error: {err}"));
            world.say(format!("cause: {}", err.cause()));
            world.say(format!("ended: {}", ended(err.ended())));
        }
    }
}

fn given() -> Vec<String> {
    let path = std::env::var("PATH").unwrap();
    vec![format!("PATH={path}"), "GIVEN=yes".into()]
}

async fn updates(world: &World, ctx: &CancelCtx) {
    if let Err(said) = update(world, ctx).await {
        world.say(said);
    }
}

async fn update(world: &World, ctx: &CancelCtx) -> Result<(), String> {
    let install = Install::detect(Facts {
        channel: world.with("channel"),
        fingerprint: String::new(),
        repository: world.with("repository"),
        instance: world.with("instance"),
        enrolled: world.scenario.with["enrolled"]
            .as_bool()
            .unwrap_or_default(),
        executable: world.with("executable"),
    });
    world.say(format!(
        "{}, releases: {}",
        install.kind.label(),
        install.gets_releases()
    ));
    let path = world.at("update.log");
    let mut file = fs::File::create(&path).unwrap();
    if world.scenario.with["log_fails"]
        .as_bool()
        .unwrap_or_default()
    {
        file = fs::File::open(&path).unwrap();
    }
    let log = Log::new(file, &path);
    let env = given();
    let staged = world.with("staged");
    let plan = if staged.is_empty() {
        Plan::new(&install, &world.at("data"), &world.with("origin")).await
    } else {
        let install = install.clone();
        files::run(move |fs| Plan::of_staged(fs, &install, &staged)).await
    };
    let plan = plan.map_err(|err| format!("plan: {err}"))?;
    let quoted = [&plan.repository, &plan.dir, &plan.instance, &plan.root].map(|text| quote(text));
    world.say(format!(
        "plan: {} {} {}",
        plan.kind.as_str(),
        quoted.join(" "),
        plan.staged
    ));
    if install.gets_releases() {
        let (source, current) = (world.with("release_source"), world.with("current"));
        let line = Line::of_version(&current);
        let got = plan
            .download(ctx, &source, line, &current, &env, &log)
            .await;
        let (release, newer) = got.map_err(|err| format!("download: {err}"))?;
        let release = release.unwrap_or_default();
        world.say(format!(
            "download: {} {} {newer}",
            release.version, release.url
        ));
        if !newer {
            return Ok(());
        }
    } else {
        let commit = plan.checkout(ctx, &env, &log).await;
        let commit = commit.map_err(|err| format!("checkout: {err}"))?;
        world.say(format!("checkout: {}", quote(&commit)));
        let built = plan.build(ctx, &env, &log).await;
        built.map_err(|err| format!("build: {err}"))?;
    }
    let daemon = plan.staged_daemon();
    let build = read_staged_build(ctx, &daemon).await;
    let build = build.map_err(|err| format!("identity: {err}"))?;
    let said = [
        &build.version,
        &build.protocol_version,
        &build.source_fingerprint,
    ];
    world.say(format!(
        "identity: {}",
        said.map(|text| quote(text)).join(" ")
    ));
    let checked = check_database(ctx, &daemon, &world.at("data/attn.db"), &"9.9.9").await;
    checked.map_err(|err| format!("database: {err}"))?;
    world.say("ready");
    Ok(())
}

async fn connects(world: &World, ctx: &CancelCtx) {
    let calls = world.scenario.with["calls"].as_array().unwrap();
    for call in calls {
        let call = world.real(call.as_str().unwrap());
        let (what, rest) = call.split_once(' ').unwrap_or((&call, ""));
        let answer = match connect(world, ctx, what, rest).await {
            Ok(answer) => answer,
            Err(err) => match err.failure() {
                Some(failure) => format!(
                    "exit {}, connectable {}: {err}",
                    failure.exit_code,
                    failure.connectable()
                ),
                None => format!("error, {}: {err}", ended(err.ended())),
            },
        };
        world.say(format!("{what}: {answer}"));
    }
}

async fn connect(
    world: &World,
    ctx: &CancelCtx,
    what: &str,
    rest: &str,
) -> Result<String, outpostssh::Error> {
    let instance = world.with("instance");
    let client = Client {
        home: world.scenario.with["home"].as_bool().unwrap_or_default(),
        ..Client::new(
            &world.with("destination"),
            &world.at("control/master.sock"),
            &instance,
        )
    };
    let made = Binaries::within(&world.at("made"));
    let build = Build {
        version: "2.0.0".into(),
        source_fingerprint: "git:\"it's\" $HOME".into(),
        protocol_version: "<p>".into(),
    };
    let pusher = Pusher {
        machine_id: "m-mac".into(),
        name: "Sam's-`Mac`".into(),
    };
    let printed = |out: Vec<u8>| quote(&tolerant_text(&out));
    match what {
        "ensure" => client.ensure_master(ctx).await?,
        "exit" => client.exit_master(ctx).await?,
        "exit_instance" => exit_instance_masters(ctx, &instance).await?,
        "interactive" => return Ok(client.master_command().join(" ")),
        "path" => {
            let control = control_path(&instance, rest);
            return Ok(format!("{} {control}", client.install_path()));
        }
        "run" => return Ok(printed(client.run(ctx, rest).await?)),
        "stream" => {
            let mut line = |line: &str| world.say(format!("stream said {}", quote(line)));
            client.stream(ctx, rest, None, &mut line).await?;
        }
        "probe" => {
            let probe = client.probe(ctx).await?;
            let build = probe.build.map(|build| {
                let said = [
                    &build.version,
                    &build.source_fingerprint,
                    &build.protocol_version,
                ];
                said.map(|text| quote(text)).join(" ")
            });
            return Ok(format!(
                "{} {} {} {}",
                probe.platform,
                build.unwrap_or_else(|| "nothing".into()),
                probe.host_missing,
                attn_rt::golang::json(&probe.enrollment).unwrap()
            ));
        }
        "stage" => {
            let mut phase = |phase: &str| world.say(format!("stage phase {phase}"));
            client.stage(ctx, &made, &build, &mut phase).await?;
        }
        "switch" => {
            client
                .switch(ctx, &made, &build, rest == "mark", None)
                .await?
        }
        "switch_from" => {
            client
                .switch(ctx, &made, &build, true, Some(&pusher))
                .await?
        }
        "put_cache" => client.put_cache(ctx, &made, &build, "linux/amd64").await?,
        "stage_fleet" => {
            let without: Vec<String> = rest.split_whitespace().map(String::from).collect();
            return Ok(printed(
                client.stage_fleet(ctx, &build, &pusher, &without).await?,
            ));
        }
        "remove" => {
            let home = Home {
                daemon_id: rest.into(),
                name: "home".into(),
                ..Home::default()
            };
            client.remove(ctx, &Clock::default(), &home).await?;
        }
        "stop" => client.stop_daemon(ctx).await?,
        "logind" => return Ok(outpostssh::kill_user_processes(ctx).await?.to_string()),
        "bridge" | "reverse" => {
            let life = Lifetime::new();
            let mut raw = match what {
                "bridge" => client.bridge(ctx, &life).await?,
                _ => client.reverse_bridge(ctx, &life).await?,
            };
            let remote = raw.remote().to_string();
            let mut out = Vec::new();
            let exchanged = async {
                let _ = raw.write_all(rest.as_bytes()).await;
                let _ = raw.close_write().await;
                while let Some(chunk) = raw.read().await? {
                    out.extend(chunk);
                }
                Ok::<_, attn_links::bridge::Error>(())
            };
            exchanged
                .await
                .map_err(|err| match err.connection::<Failure>() {
                    Some(failure) => outpostssh::Error::from(failure.clone()),
                    None => outpostssh::Error::from(err.to_string()),
                })?;
            return Ok(format!("{remote} {}", printed(out)));
        }
        other => panic!("no call {other}"),
    }
    Ok("ok".into())
}

/// Runs a scenario in a process of its own, and says in what it went otherwise than Go's.
fn replay(scenario: &Scenario) -> Option<String> {
    let made = tempfile::Builder::new().prefix("links-").tempdir().unwrap();
    let dir = fs::canonicalize(made.path()).unwrap();
    let at = |name: &str| dir.join(name).to_str().unwrap().to_string();
    fs::create_dir(at("bin")).unwrap();
    if scenario.break_how == "cancel" {
        let made = Command::new("mkfifo").arg(at("bin/.reached")).status();
        assert!(made.unwrap().success());
    }
    fs::write(
        at("bin/.scenario"),
        serde_json::to_string(scenario).unwrap(),
    )
    .unwrap();
    let lived = Command::new(std::env::current_exe().unwrap())
        .args(["one_scenario", "--exact", "--nocapture"])
        .env_clear()
        .env(SCENARIO, at("bin/.scenario"))
        .env(WORLD, &dir)
        .env("PATH", at("bin") + ":/usr/bin:/bin")
        .env("HOME", at("home"))
        .env("ATTN_DATA_DIR", at("data"))
        .output()
        .unwrap();
    let name = &scenario.name;
    let Ok(answer) = fs::read(at("bin/.answer")) else {
        return Some(format!("{name}: no answer: {lived:?}"));
    };
    let answer: Scenario = serde_json::from_slice(&answer).unwrap();
    let parts = [
        ("said", &scenario.said, &answer.said),
        (
            "steps",
            &scenario.steps.clone().unwrap_or_default(),
            &answer.steps.clone().unwrap_or_default(),
        ),
        ("left", &scenario.left, &answer.left),
    ];
    let differs = parts.into_iter().find(|(_, go, rust)| go != rust);
    differs.map(|(part, go, rust)| {
        let of = |lines: &[String], others: &[String]| {
            let own = lines.iter().filter(|line| !others.contains(line));
            own.map(|line| format!("\n    {line}")).collect::<String>()
        };
        format!(
            "{name}: {part}\n  Go: {}\n  Rust: {}",
            of(go, rust),
            of(rust, go)
        )
    })
}

#[test]
fn every_step_leaves_what_gos_leaves() {
    let fits = |one: &Scenario| one.os.is_empty() || one.os == std::env::consts::OS;
    let scenarios: Vec<Scenario> = scenarios().into_values().filter(fits).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let wrong = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().unwrap().get() {
            scope.spawn(|| {
                while let Some(one) =
                    scenarios.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    wrong.lock().unwrap().extend(replay(one));
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(
        wrong.is_empty(),
        "{} of {} differ:\n{}",
        wrong.len(),
        scenarios.len(),
        wrong.join("\n")
    );
}
