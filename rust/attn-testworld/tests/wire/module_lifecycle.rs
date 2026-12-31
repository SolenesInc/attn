#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use attn_protocol::{
    Desktop, DesktopCreateMessage, DesktopSetCurrentMessage, InstallPluginMessage,
    ModuleDataChangedEvent, ModuleForkResult, ModuleInstallResult, ModuleListResult,
    ModuleNewResult, ModuleOpenResult, ModuleProgramsResult, ModuleRefreshMessage,
    ModuleRefreshResultEvent, ModuleRemoveResult, ModuleShowResult, ModuleSourceEvent,
    ModuleSourcesEvent, ModuleUndoResult, PluginActionResultMessage, ProfileActionResultMessage,
    ProfileCreateMessage, ProfileID, ProfileSelectMessage, SurfaceShotResult, TileRequestMessage,
    TileResultMessage,
};
use attn_test_programs::write_program;
use attn_testworld::{App, CLAUDE, World, can_be_run, git, register_sessions};
use serde::Serialize;
use serde_json::{Value, json};

use super::mcp::{mcp_endpoint, mcp_script_call};

struct GitHttpServer {
    addr: String,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl GitHttpServer {
    fn start(root: PathBuf) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let handle = thread::spawn(move || {
            for incoming in listener.incoming() {
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = incoming else {
                    break;
                };
                let root = root.clone();
                thread::spawn(move || serve_git_http(stream, &root));
            }
        });
        Self {
            addr,
            stop,
            thread: Some(handle),
        }
    }

    fn url(&self, repo: &str) -> String {
        format!("http://{}/{repo}", self.addr)
    }

    fn url_with_credentials(&self, user: &str, pass: &str, repo: &str) -> String {
        format!("http://{user}:{pass}@{}/{repo}", self.addr)
    }

    fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if !self.stop.swap(true, Ordering::SeqCst) {
            let _ = TcpStream::connect(&self.addr);
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for GitHttpServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn serve_git_http(mut stream: TcpStream, root: &Path) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let parts: Vec<&str> = request_line.trim_end().split(' ').collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0];
    let target = parts[1];
    let (path, query) = target.split_once('?').unwrap_or((target, ""));

    let mut content_length = 0usize;
    let mut content_type = String::new();
    let mut has_auth = false;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim();
            match name.as_str() {
                "content-length" => content_length = value.parse().unwrap_or(0),
                "content-type" => content_type = value.to_owned(),
                "authorization" => has_auth = true,
                _ => {}
            }
        }
    }
    let mut body = vec![0u8; content_length];
    if content_length > 0 && reader.read_exact(&mut body).is_err() {
        return;
    }
    if path.starts_with("/private") && !has_auth {
        let _ = stream.write_all(
            b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"test\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return;
    }

    let mut cmd = Command::new("git");
    cmd.arg("http-backend")
        .env("GIT_PROJECT_ROOT", root)
        .env("GIT_HTTP_EXPORT_ALL", "1")
        .env("PATH_INFO", path)
        .env("QUERY_STRING", query)
        .env("REQUEST_METHOD", method)
        .env("REMOTE_ADDR", "127.0.0.1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if !content_type.is_empty() {
        cmd.env("CONTENT_TYPE", &content_type);
    }
    if !body.is_empty() {
        cmd.env("CONTENT_LENGTH", body.len().to_string());
    }
    let Ok(mut child) = cmd.spawn() else {
        return;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&body);
    }
    let Ok(output) = child.wait_with_output() else {
        return;
    };
    let raw = output.stdout;
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| (pos, 4))
        .or_else(|| {
            raw.windows(2)
                .position(|w| w == b"\n\n")
                .map(|pos| (pos, 2))
        });
    let Some((header_end, skip)) = sep else {
        return;
    };
    let header_text = String::from_utf8_lossy(&raw[..header_end]);
    let resp_body = &raw[header_end + skip..];
    let mut status = "200 OK".to_owned();
    let mut headers = String::new();
    for line in header_text.lines() {
        if let Some(rest) = line.strip_prefix("Status:") {
            status = rest.trim().to_owned();
        } else if !line.trim().is_empty() {
            headers.push_str(line.trim_end());
            headers.push_str("\r\n");
        }
    }
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
        resp_body.len()
    );
    let _ = stream.write_all(resp_body);
}

fn init_bare_repo(root: &Path, name: &str) -> (PathBuf, PathBuf) {
    let bare = root.join(name);
    fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "--bare", "-b", "main"]);
    let work = root.join(format!("{name}-work"));
    fs::create_dir_all(&work).unwrap();
    git(&work, &["init", "-b", "main"]);
    git(&work, &["config", "user.email", "test@example.com"]);
    git(&work, &["config", "user.name", "Test"]);
    git(&work, &["remote", "add", "origin", bare.to_str().unwrap()]);
    (bare, work)
}

fn commit_and_push(work: &Path, branch: &str, files: &[(&str, &str)], message: &str) -> String {
    for (rel, content) in files {
        let path = work.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        if content.starts_with("#!") {
            write_program(path, content, 0o755);
        } else {
            fs::write(path, content).unwrap();
        }
    }
    git(work, &["add", "-A"]);
    git(work, &["commit", "-m", message]);
    git(
        work,
        &["push", "origin", &format!("HEAD:refs/heads/{branch}")],
    );
    git(work, &["rev-parse", "HEAD"]).trim().to_owned()
}

fn read_folder_snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    collect_folder_snapshot(dir, dir, &mut out);
    out
}

fn collect_folder_snapshot(root: &Path, current: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
    for entry in fs::read_dir(current).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_dir() {
            collect_folder_snapshot(root, &path, out);
            continue;
        }
        let mut rel = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if fs::metadata(&path).unwrap().permissions().mode() & 0o111 != 0 {
            rel.push('*');
        }
        out.insert(rel, fs::read(&path).unwrap());
    }
}

fn profile_act(app: &App, command: &impl Serialize, request: &str) -> ProfileActionResultMessage {
    let result = |told: &ProfileActionResultMessage| told.request_id == request;
    let told = app.request(command, "profile_action_result", result);
    assert!(told.success, "{request}: {:?}", told.error);
    told
}

fn current_desktop(w: &mut World) -> Desktop {
    let probe = w.app();
    let id = probe
        .initial
        .profiles
        .as_deref()
        .unwrap()
        .iter()
        .find(|p| p.id.as_str() == probe.selected_profile())
        .unwrap()
        .current_desktop_id
        .clone();
    let desktop = probe
        .initial
        .desktops
        .as_deref()
        .unwrap()
        .iter()
        .find(|d| d.id == id)
        .unwrap()
        .clone();
    probe.close();
    desktop
}

#[test]
fn an_install_and_reload_name_the_programs_started_and_those_that_stay_stopped() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");

    let manifest = r#"name = "feed"
title = "Feed"

[data.inbox]

[program.adapter]
run  = ["./adapter"]
when = "always"

[program.sweeper]
run  = ["./adapter"]
when = "always"
"#;
    let adapter = |note: &str| {
        format!(
            "#!/bin/sh\necho '{{\"put\":[\"inbox\",\"note\"],\"value\":\"{note}\"}}'\nexec cat >/dev/null\n"
        )
    };
    let folder = w.write_folder(
        "feed",
        &[("module.toml", manifest), ("adapter", &adapter("one"))],
    );
    let first: ModuleInstallResult = cli.run("module install", json!({"source": folder}));
    assert_eq!(first.started, vec!["adapter", "sweeper"]);
    assert!(first.waiting.is_empty());

    let _: ModuleProgramsResult = cli.run(
        "module stop",
        json!({"module": "feed", "program": "sweeper"}),
    );

    w.write_folder(
        "feed",
        &[("module.toml", manifest), ("adapter", &adapter("two"))],
    );
    let reloaded: ModuleInstallResult = cli.run("module reload", json!({"module": "feed"}));
    assert_eq!(reloaded.started, vec!["adapter"]);
    assert_eq!(reloaded.waiting, vec!["sweeper"]);

    w.write_folder(
        "feed",
        &[("module.toml", manifest), ("adapter", &adapter("three"))],
    );
    let reinstalled: ModuleInstallResult = cli.run("module install", json!({"source": folder}));
    assert_eq!(reinstalled.started, vec!["adapter"]);
    assert_eq!(reinstalled.waiting, vec!["sweeper"]);
}

#[test]
fn modules_open_a_screen_on_the_current_desktop_once() {
    let mut w = World::with_fake_terminals();
    let app = w.trusted_app();
    let cli = w.client();
    register_sessions(&w, &cli, &["s1"]);
    app.set("modules_enabled", "true");
    let here = current_desktop(&mut w);

    let one_manifest = r#"name = "one"
title = "One"

[data.shown]

[screen.list]
surface = "shown"
place = "sidebar"

[screen.bar]
surface = "shown"
place = "title-bar"
"#;
    let two_manifest = r#"name = "two"
title = "Two"

[data.shown]

[screen.left]
surface = "shown"
place = "tile"

[screen.right]
surface = "shown"
place = "tile"
"#;
    w.install_module("one", &[("module.toml", one_manifest)]);
    w.install_module("two", &[("module.toml", two_manifest)]);

    let first: ModuleOpenResult = cli.run("module open", json!({"module": "one"}));
    assert!(first.added);
    assert_eq!(first.screen, "one/list");
    assert_eq!(first.desktop_id, here.id);

    let arranged = current_desktop(&mut w);
    assert_eq!(arranged.id, here.id);
    assert_eq!(arranged.active_pane_id, here.active_pane_id);

    let again: ModuleOpenResult =
        cli.run("module open", json!({"module": "one", "screen": "list"}));
    assert!(!again.added);
    assert_eq!(again.tile_id, first.tile_id);
    let now = current_desktop(&mut w);
    assert_eq!(
        serde_json::to_value(&now).unwrap(),
        serde_json::to_value(&arranged).unwrap()
    );

    for (args, code, said) in [
        (json!({"module": "two"}), "no_target", vec!["left", "right"]),
        (
            json!({"module": "one", "screen": "bar"}),
            "not_allowed",
            vec!["one/bar", "list"],
        ),
        (
            json!({"module": "one", "screen": "gone"}),
            "not_found",
            vec!["gone", "list"],
        ),
        (json!({"module": "gone"}), "not_found", vec!["gone"]),
    ] {
        let refused = cli.refusal("module open", args);
        assert_eq!(refused.code, code);
        for want in said {
            assert!(
                refused.message.contains(want),
                "expected {:?} in {:?}",
                want,
                refused.message
            );
        }
    }

    let profile_id = app.selected_profile();
    let elsewhere = profile_act(
        &app,
        &DesktopCreateMessage {
            profile_id: attn_protocol::ProfileRef::new(&profile_id),
            request_id: "new-desk".into(),
            ..DesktopCreateMessage::default()
        },
        "new-desk",
    )
    .profile
    .unwrap()
    .current_desktop_id;
    profile_act(
        &app,
        &DesktopSetCurrentMessage {
            desktop_id: here.id.clone(),
            profile_id: attn_protocol::ProfileRef::new(&profile_id),
            request_id: "back-here".into(),
            ..DesktopSetCurrentMessage::default()
        },
        "back-here",
    );
    let away: ModuleOpenResult = cli.run(
        "module open",
        json!({"module": "two", "screen": "left", "desktop": elsewhere}),
    );
    assert!(away.added);
    assert_eq!(away.desktop_id, elsewhere);
    assert_eq!(current_desktop(&mut w).id, here.id);

    let other_id = profile_act(
        &app,
        &ProfileCreateMessage {
            name: "Other".into(),
            request_id: "mk-other".into(),
            ..ProfileCreateMessage::new()
        },
        "mk-other",
    )
    .profile
    .unwrap()
    .id;
    profile_act(
        &app,
        &ProfileSelectMessage {
            profile_id: other_id.clone(),
            request_id: "sel-other".into(),
            ..ProfileSelectMessage::new()
        },
        "sel-other",
    );
    let theirs = profile_act(
        &app,
        &DesktopCreateMessage {
            profile_id: attn_protocol::ProfileRef::new(other_id.as_str()),
            request_id: "other-desk".into(),
            ..DesktopCreateMessage::default()
        },
        "other-desk",
    )
    .profile
    .unwrap()
    .current_desktop_id;
    profile_act(
        &app,
        &ProfileSelectMessage {
            profile_id: ProfileID::new(profile_id),
            request_id: "sel-home".into(),
            ..ProfileSelectMessage::new()
        },
        "sel-home",
    );
    let refused = cli.refusal_as(
        "s1",
        "module open",
        json!({"module": "two", "screen": "left", "desktop": theirs}),
    );
    assert!(
        refused.message.contains("belongs to profile \"Other\""),
        "got {:?}",
        refused.message
    );

    let tiny_png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    let shot_to = w.path("one.png");
    let shot_cli = w.client();
    let screen = first.screen.clone();
    let shot_path = shot_to.clone();
    let shot_thread = thread::spawn(move || {
        shot_cli.run_as::<SurfaceShotResult>(
            "s1",
            "surface shot",
            json!({"surface": screen, "to": shot_path}),
        )
    });
    let req: TileRequestMessage = app.await_event("tile_request", |m: &TileRequestMessage| {
        m.tile_id == first.tile_id
    });
    app.send(&TileResultMessage {
        request_id: req.request_id,
        success: true,
        png: Some(tiny_png_b64.into()),
        ..TileResultMessage::new()
    });
    let shot = shot_thread.join().unwrap();
    assert_eq!(shot.file, shot_to.to_str().unwrap());
    assert!(shot_to.exists());
}

#[test]
fn module_commands_are_refused_while_modules_are_off() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    register_sessions(&w, &cli, &["s1"]);

    for (name, args) in [
        ("module guide", json!({})),
        ("module ls", json!({})),
        ("module new", json!({"module": "notes"})),
        ("module fork", json!({"module": "sessions"})),
        ("module install", json!({"source": "sessions"})),
        ("module update", json!({"module": "sessions"})),
        ("module reload", json!({"module": "sessions"})),
        ("module programs", json!({})),
        ("module run", json!({"module": "notes", "command": "go"})),
        (
            "module data get",
            json!({"module": "notes", "path": ["cards"]}),
        ),
    ] {
        let refused = cli.refusal(name, args);
        assert!(
            refused.message.contains("modules_enabled"),
            "{name}: {:?}",
            refused.message
        );
    }

    app.set("modules_enabled", "true");
    app.await_event("module_sources", |event: &ModuleSourcesEvent| {
        event
            .modules
            .iter()
            .any(|m| m.module == "sessions" && m.version == 0)
    });

    app.set("modules_enabled", "false");
    app.await_event("module_sources", |event: &ModuleSourcesEvent| {
        event.modules.is_empty()
    });
}

#[test]
fn the_module_guide_teaches_screens_and_the_types_of_what_they_read() {
    let mut w = World::new(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");

    let guide: String = cli.run("module guide", json!({}));
    for want in [
        "attn module fork",
        "attn module install",
        "attn module reload",
        "attn module open",
        "attn module guide luau",
        "attn module guide programs",
        "attn module guide types",
        "attn module guide surface",
        "## module.toml",
    ] {
        assert!(guide.contains(want), "overview lacks {want:?}");
    }
    assert!(!guide.contains("module pull"));
    assert!(!guide.contains("module push"));

    let luau: String = cli.run("module guide", json!({"part": "luau"}));
    for want in [
        "store.list(...parts, { order, row?, head? })",
        "## Draw with @rune/ui\n",
        "## When it goes wrong",
    ] {
        assert!(luau.contains(want), "luau lacks {want:?}");
    }

    let programs: String = cli.run("module guide", json!({"part": "programs"}));
    for want in ["ATTN_MODULE_FILES", r#"{"put":"#, r#"{"run":"#] {
        assert!(programs.contains(want), "programs lacks {want:?}");
    }

    let types: String = cli.run("module guide", json!({"part": "types"}));
    for want in [
        "export type Session = {",
        "\tseed_id: string?,",
        "\tturn_owed: boolean?,",
        "export type Seed = {",
        "export type Bed = {",
        "export type Desktop = {",
    ] {
        assert!(types.contains(want), "types lacks {want:?}");
    }

    let session = w.spawn(&app, CLAUDE, &w.path("guide-agent"), |_| {});
    let run = w.launched(&session);
    let (addr, auth) = mcp_endpoint(&run);
    for (name, script) in [
        ("overview", "return module_guide()"),
        ("luau", "return module_guide({part: \"luau\"})"),
        ("programs", "return module_guide({part: \"programs\"})"),
        ("surface", "return module_guide({part: \"surface\"})"),
    ] {
        let to_agents = mcp_script_call(&addr, &auth, "attn_record", script);
        assert!(
            !to_agents.contains("attn module"),
            "agent tool text for {name} still holds CLI form:\n{to_agents}"
        );
    }

    let refused = cli.refusal("module guide", json!({"part": "colors"}));
    assert_eq!(refused.code, "not_found");
}

fn mcp_do_json<T: serde::de::DeserializeOwned>(addr: &str, authorization: &str, script: &str) -> T {
    let text = mcp_script_call(addr, authorization, "attn_do", script);
    let body = text
        .trim()
        .strip_prefix("```")
        .and_then(|rest| rest.split_once('\n').map(|(_, rest)| rest))
        .and_then(|rest| rest.split_once("\n```").map(|(json, _)| json))
        .unwrap_or(text.trim());
    serde_json::from_str(body)
        .unwrap_or_else(|err| panic!("decode attn_do {script} ({err}): {text}"))
}

#[test]
fn an_agent_on_an_outpost_creates_installs_reloads_and_forks_a_module() {
    let mut home = World::new(&[]);
    let mut outpost = World::new(&[CLAUDE]);
    let app = home.app();
    let paired = home.pair_outpost(&app, "studio", &outpost);
    app.set("modules_enabled", "true");

    let manifest = "name = \"feed\"\ntitle = \"Feed\"\n\n[data.inbox]\n\n[data.kept]\nsaved = true\n\n[program.fetch]\nrun = [\"bin/fetch\"]\nwhen = \"on-call\"\n";
    let home_src = home.path("source");
    fs::create_dir_all(home_src.join("bin/data")).unwrap();
    fs::write(home_src.join("module.toml"), manifest).unwrap();
    write_program(home_src.join("bin/fetch"), "#!/bin/sh\nexit 0\n", 0o755);
    fs::write(home_src.join("bin/data/bytes"), [0x00u8, 0xffu8]).unwrap();

    let installed = home.attn(&["module", "install", home_src.to_str().unwrap()], "");
    assert!(installed.accepted, "{}", installed.stderr);
    assert!(installed.stdout.contains("feed: installed version 1 from "));
    assert!(installed.stdout.contains("started: fetch\n"));

    let listed: ModuleProgramsResult = home
        .client()
        .run("module programs", json!({"module": "feed"}));
    let progs_out = home.attn(&["module", "programs", "feed"], "");
    assert!(progs_out.accepted);
    assert!(progs_out.stdout.contains("LOG"));
    assert!(progs_out.stdout.contains(&listed.programs[0].log));

    let mut expected_files: BTreeMap<String, Vec<u8>> = BTreeMap::from([
        ("module.toml".into(), manifest.as_bytes().to_vec()),
        ("bin/fetch*".into(), b"#!/bin/sh\nexit 0\n".to_vec()),
        ("bin/data/bytes".into(), vec![0x00, 0xff]),
    ]);

    let work = outpost.path("work");
    fs::create_dir_all(&work).unwrap();
    let session = home.spawn(&app, CLAUDE, &work, |spawn| {
        spawn.host = Some(paired.id.clone());
    });
    let terminal = app.terminal(&session);
    let launched = outpost.next_launched();
    let (tool_addr, tool_auth) = mcp_endpoint(&launched);

    let forked = outpost.attn_in_terminal(
        &work,
        terminal.as_str(),
        &["module", "fork", "feed", "--to", "cli"],
    );
    assert!(forked.accepted, "{}", forked.stderr);
    assert!(forked.stdout.contains("feed: forked 3 files to "));
    assert!(
        forked
            .stdout
            .contains("next: edit them, then run attn module install ")
    );
    let copied = work.join("cli");
    assert_eq!(read_folder_snapshot(&copied), expected_files);

    let shown_after_fork: ModuleShowResult =
        home.client().run("module show", json!({"module": "feed"}));
    assert_eq!(shown_after_fork.module.running, 1);
    assert_eq!(
        shown_after_fork
            .module
            .source
            .as_ref()
            .and_then(|s| s.path.as_deref()),
        Some(home_src.to_str().unwrap())
    );

    let v2_fetch = "#!/bin/sh\n# outpost first\n";
    write_program(copied.join("bin/fetch"), v2_fetch, 0o755);
    let switched =
        outpost.attn_in_terminal(&work, terminal.as_str(), &["module", "install", "cli"]);
    assert!(switched.accepted, "{}", switched.stderr);
    assert!(switched.stdout.contains("feed: version 2 now runs from "));
    assert!(switched.stdout.contains("replaced: "));

    let shown_v2: ModuleShowResult = home.client().run("module show", json!({"module": "feed"}));
    assert_eq!(shown_v2.module.running, 2);
    let newest = shown_v2.module.versions.last().unwrap();
    assert_eq!(newest.version, 2);
    let maker = newest.made_by.as_ref().unwrap();
    assert_eq!(maker.kind, attn_protocol::ModuleMakerKind::Agent);
    assert_eq!(maker.session_id.as_deref(), Some(session.as_str()));
    let src_v2 = shown_v2.module.source.as_ref().unwrap();
    assert_eq!(src_v2.kind, attn_protocol::ModuleOriginKind::Folder);
    assert_eq!(src_v2.machine.as_deref(), Some("studio"));
    assert_eq!(src_v2.path.as_deref(), Some(copied.to_str().unwrap()));

    let show_text = home.attn(&["module", "show", "feed"], "");
    assert!(show_text.accepted);
    assert!(
        show_text.stdout.contains("Source:")
            && show_text
                .stdout
                .contains(&format!("studio:{}", copied.display())),
        "show:\n{}",
        show_text.stdout
    );

    let v3_fetch = "#!/bin/sh\n# outpost reload\n";
    write_program(copied.join("bin/fetch"), v3_fetch, 0o755);
    let reloaded = home.attn(&["module", "reload", "feed"], "");
    assert!(reloaded.accepted, "{}", reloaded.stderr);
    assert!(
        reloaded.stdout.contains("feed: reloaded version 3 from "),
        "reload:\n{}",
        reloaded.stdout
    );

    let unchanged = home.attn(&["module", "reload", "feed"], "");
    assert!(unchanged.accepted, "{}", unchanged.stderr);
    assert!(
        unchanged
            .stdout
            .contains("feed: already up to date at version 3 from ")
    );

    expected_files.insert("bin/fetch*".into(), v3_fetch.as_bytes().to_vec());
    let verify = home.path("verify-v3");
    let _: ModuleForkResult = home
        .client()
        .run("module fork", json!({"module": "feed", "to": verify}));
    assert_eq!(read_folder_snapshot(&verify), expected_files);

    paired.disconnect(&app, &mut outpost);
    let offline = home
        .client()
        .refusal("module reload", json!({"module": "feed"}));
    assert_eq!(offline.code, "offline");
    assert!(offline.message.contains("studio"));
    assert!(offline.message.contains("offline"));

    paired.reconnect(&app, &mut outpost);
    let back_online: ModuleInstallResult = home
        .client()
        .run("module reload", json!({"module": "feed"}));
    assert!(!back_online.ran);
    assert_eq!(back_online.version, 3);

    let tool_forked: ModuleForkResult = mcp_do_json(
        &tool_addr,
        &tool_auth,
        r#"return module_fork({module: "feed", to: "tool"})"#,
    );
    let tool_copied = work.join("tool");
    assert_eq!(tool_forked.module, "feed");
    assert_eq!(tool_forked.folder, tool_copied.to_str().unwrap());
    assert_eq!(read_folder_snapshot(&tool_copied), expected_files);

    let v4_fetch = "#!/bin/sh\n# outpost tool install\n";
    write_program(tool_copied.join("bin/fetch"), v4_fetch, 0o755);
    let tool_installed: ModuleInstallResult = mcp_do_json(
        &tool_addr,
        &tool_auth,
        r#"return module_install({source: "tool"})"#,
    );
    assert_eq!(tool_installed.module, "feed");
    assert_eq!(tool_installed.version, 4);
    assert!(tool_installed.made && tool_installed.ran);
    assert_eq!(
        tool_installed.source.kind,
        attn_protocol::ModuleOriginKind::Folder
    );
    assert_eq!(tool_installed.source.machine.as_deref(), Some("studio"));
    assert_eq!(
        tool_installed.source.path.as_deref(),
        Some(tool_copied.to_str().unwrap())
    );

    let shown_v4: ModuleShowResult = home.client().run("module show", json!({"module": "feed"}));
    assert_eq!(shown_v4.module.running, 4);
    let newest_v4 = shown_v4.module.versions.last().unwrap();
    assert_eq!(newest_v4.version, 4);
    let maker_v4 = newest_v4.made_by.as_ref().unwrap();
    assert_eq!(maker_v4.kind, attn_protocol::ModuleMakerKind::Agent);
    assert_eq!(maker_v4.session_id.as_deref(), Some(session.as_str()));

    expected_files.insert("bin/fetch*".into(), v4_fetch.as_bytes().to_vec());
    let verify_v4 = home.path("verify-v4");
    let _: ModuleForkResult = home
        .client()
        .run("module fork", json!({"module": "feed", "to": verify_v4}));
    assert_eq!(read_folder_snapshot(&verify_v4), expected_files);

    let made = outpost.attn_in_terminal(&work, terminal.as_str(), &["module", "new", "draft-cli"]);
    assert!(made.accepted, "{}", made.stderr);
    assert!(made.stdout.contains("draft-cli: created 2 files in "));
    assert!(made.stdout.contains("next: attn module install "));
    let draft_files = read_folder_snapshot(&work.join("draft-cli"));
    assert!(draft_files.contains_key("module.toml"));
    assert!(draft_files.contains_key("draft-cli.luau"));

    let made_tool: ModuleNewResult = mcp_do_json(
        &tool_addr,
        &tool_auth,
        r#"return module_new({module: "draft-tool", to: "starter"})"#,
    );
    let starter_dir = work.join("starter");
    assert_eq!(made_tool.module, "draft-tool");
    assert_eq!(made_tool.files, 2);
    assert_eq!(made_tool.folder, starter_dir.to_str().unwrap());
    let starter_files = read_folder_snapshot(&starter_dir);
    assert!(starter_files.contains_key("module.toml"));
    assert!(starter_files.contains_key("draft-tool.luau"));

    let listed_after_new: ModuleListResult = home.client().run("module ls", json!({}));
    assert!(
        !listed_after_new
            .modules
            .iter()
            .any(|m| m.name == "draft-cli" || m.name == "draft-tool")
    );

    for refused_args in [
        vec!["module", "new", "draft-cli"],
        vec!["module", "new", "feed", "--to", "collide-feed"],
        vec!["module", "new", "sessions", "--to", "collide-sessions"],
    ] {
        let ran = outpost.attn_in_terminal(&work, terminal.as_str(), &refused_args);
        assert!(!ran.accepted, "{refused_args:?} should be refused");
    }
}

#[test]
fn module_install_update_fork_and_restore_from_git_repositories() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");

    let git_root = w.path("git-repos");
    fs::create_dir_all(&git_root).unwrap();
    let (_bare, work) = init_bare_repo(&git_root, "pulse.git");

    let manifest = |title: &str, name: &str| {
        format!(
            "name = \"{name}\"\ntitle = \"{title}\"\n\n[data.view]\n\n[data.state]\nsaved = true\n\n[screen.view]\nsurface = \"view\"\nplace = \"tile\"\n\n[program.worker]\nrun = [\"./worker\"]\nwhen = \"always\"\n"
        )
    };
    let worker = |ver: &str| {
        format!(
            "#!/bin/sh\necho '{{\"put\":[\"state\",\"ver\"],\"value\":\"{ver}\"}}'\nexec cat >/dev/null\n"
        )
    };

    let c1 = commit_and_push(
        &work,
        "main",
        &[
            ("module.toml", &manifest("Pulse v1", "pulse")),
            ("worker", &worker("v1")),
        ],
        "v1",
    );
    git(&work, &["tag", "v1.0.0"]);
    git(&work, &["push", "origin", "v1.0.0"]);

    git(&work, &["checkout", "-b", "feature"]);
    let c_feat_1 = commit_and_push(
        &work,
        "feature",
        &[
            ("module.toml", &manifest("Pulse Feature 1", "pulse")),
            ("worker", &worker("feat1")),
        ],
        "feature 1",
    );
    git(&work, &["checkout", "main"]);

    let server = GitHttpServer::start(git_root.clone());
    let repo_url = server.url("pulse.git");

    let installed: ModuleInstallResult = cli.run("module install", json!({"source": repo_url}));
    assert_eq!(installed.module, "pulse");
    assert_eq!(installed.version, 1);
    assert!(installed.ran);
    assert!(installed.made);
    assert!(installed.previous_source.is_none());
    assert_eq!(installed.has_tile_screen, Some(true));
    assert_eq!(installed.started, vec!["worker"]);
    assert_eq!(installed.source.kind, attn_protocol::ModuleOriginKind::Git);
    assert_eq!(installed.source.url.as_deref(), Some(repo_url.as_str()));
    assert_eq!(installed.source.r#ref, None);
    assert_eq!(installed.source.commit.as_deref(), Some(c1.as_str()));

    app.await_event("module_data_changed", |event: &ModuleDataChangedEvent| {
        event.module == "pulse"
            && event
                .changes
                .iter()
                .any(|c| c.value == Some(Value::from("v1")))
    });

    let ls_text = w.attn(&["module", "ls"], "");
    assert!(ls_text.accepted);
    assert!(ls_text.stdout.contains("SOURCE"));
    assert!(ls_text.stdout.contains(&repo_url));
    let show_text = w.attn(&["module", "show", "pulse"], "");
    assert!(show_text.accepted);
    assert!(
        show_text.stdout.contains("Source:")
            && show_text
                .stdout
                .contains(&format!("{repo_url} ({})", &c1[..7])),
        "show:\n{}",
        show_text.stdout
    );

    let same: ModuleInstallResult = cli.run("module update", json!({"module": "pulse"}));
    assert!(!same.ran);
    assert!(!same.made);
    assert_eq!(same.version, 1);

    commit_and_push(
        &work,
        "main",
        &[(".github/ci.yml", "name: ci\n")],
        "add dotfile only",
    );
    let dotfile_only: ModuleInstallResult = cli.run("module update", json!({"module": "pulse"}));
    assert!(
        !dotfile_only.ran && !dotfile_only.made && dotfile_only.version == 1,
        "dotfile-only upstream commit must not make or run a new version: {dotfile_only:?}"
    );

    let git_reload = cli.refusal("module reload", json!({"module": "pulse"}));
    assert_eq!(git_reload.code, "wrong_source");
    assert!(git_reload.message.contains("was installed from Git"));

    let c2 = commit_and_push(
        &work,
        "main",
        &[
            ("module.toml", &manifest("Pulse v2", "pulse")),
            ("worker", &worker("v2")),
        ],
        "v2",
    );
    let updated: ModuleInstallResult = cli.run("module update", json!({"module": "pulse"}));
    assert!(updated.ran);
    assert_eq!(updated.version, 2);
    assert_eq!(updated.source.commit.as_deref(), Some(c2.as_str()));
    assert_eq!(updated.started, vec!["worker"]);

    let on_branch: ModuleInstallResult = cli.run(
        "module install",
        json!({"source": repo_url, "ref": "feature"}),
    );
    assert!(on_branch.ran);
    assert_eq!(on_branch.version, 3);
    assert_eq!(on_branch.source.r#ref.as_deref(), Some("feature"));
    assert_eq!(on_branch.source.commit.as_deref(), Some(c_feat_1.as_str()));
    assert!(on_branch.previous_source.is_some());

    git(&work, &["checkout", "feature"]);
    let c_feat_2 = commit_and_push(
        &work,
        "feature",
        &[
            ("module.toml", &manifest("Pulse Feature 2", "pulse")),
            ("worker", &worker("feat2")),
        ],
        "feature 2",
    );
    let feat_updated: ModuleInstallResult = cli.run("module update", json!({"module": "pulse"}));
    assert!(feat_updated.ran);
    assert_eq!(feat_updated.version, 4);
    assert_eq!(feat_updated.source.r#ref.as_deref(), Some("feature"));
    assert_eq!(
        feat_updated.source.commit.as_deref(),
        Some(c_feat_2.as_str())
    );

    let on_tag: ModuleInstallResult = cli.run(
        "module install",
        json!({"source": repo_url, "ref": "v1.0.0"}),
    );
    assert!(on_tag.ran);
    assert_eq!(on_tag.version, 5);
    assert_eq!(on_tag.source.r#ref.as_deref(), Some("v1.0.0"));
    assert_eq!(on_tag.source.commit.as_deref(), Some(c1.as_str()));

    let fork_dir = w.path("pulse-fork");
    let forked: ModuleForkResult =
        cli.run("module fork", json!({"module": "pulse", "to": fork_dir}));
    assert_eq!(forked.module, "pulse");
    assert!(can_be_run(&fork_dir.join("worker")));
    let shown_after_fork: ModuleShowResult = cli.run("module show", json!({"module": "pulse"}));
    assert_eq!(shown_after_fork.module.running, 5);
    assert_eq!(
        shown_after_fork
            .module
            .source
            .as_ref()
            .map(|s| s.kind.as_str()),
        Some("git")
    );

    fs::write(
        fork_dir.join("module.toml"),
        manifest("Pulse Local Fork", "pulse"),
    )
    .unwrap();
    let local_install: ModuleInstallResult = cli.run("module install", json!({"source": fork_dir}));
    assert_eq!(local_install.version, 6);
    assert_eq!(
        local_install.source.kind,
        attn_protocol::ModuleOriginKind::Folder
    );
    assert_eq!(
        local_install
            .previous_source
            .as_ref()
            .map(|s| s.kind.as_str()),
        Some("git")
    );
    let source_evt = app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "pulse" && event.version == 6
    });
    assert_eq!(
        source_evt.origin.as_ref().map(|o| o.kind.as_str()),
        Some("folder")
    );

    let wrong_update = cli.refusal("module update", json!({"module": "pulse"}));
    assert_eq!(wrong_update.code, "wrong_source");
    assert!(
        wrong_update
            .message
            .contains("was installed from local folder")
    );

    let private_refused = cli.refusal(
        "module install",
        json!({"source": server.url("private.git")}),
    );
    assert_eq!(private_refused.code, "clone_failed");

    let cred_url = server.url_with_credentials("alice", "s3cr3t-tok", "pulse.git");
    let cred_install: ModuleInstallResult = cli.run("module install", json!({"source": cred_url}));
    assert_eq!(
        cred_install.source.kind,
        attn_protocol::ModuleOriginKind::Git
    );
    let recorded_url = cred_install.source.url.as_deref().unwrap();
    assert!(recorded_url.contains("REDACTED"));
    assert!(!recorded_url.contains("s3cr3t-tok"));
    let redacted_refused = cli.refusal("module update", json!({"module": "pulse"}));
    assert_eq!(redacted_refused.code, "clone_failed");
    assert!(redacted_refused.message.contains("REDACTED"));
    assert!(!redacted_refused.message.contains("s3cr3t-tok"));

    let renamed_repo_work = init_bare_repo(&git_root, "renamed.git").1;
    commit_and_push(
        &renamed_repo_work,
        "main",
        &[("module.toml", "name = \"shape\"\ntitle = \"Shape\"\n")],
        "initial",
    );
    let renamed_url = server.url("renamed.git");
    let _: ModuleInstallResult = cli.run("module install", json!({"source": renamed_url}));
    commit_and_push(
        &renamed_repo_work,
        "main",
        &[("module.toml", "name = \"other-shape\"\ntitle = \"Other\"\n")],
        "rename",
    );
    let bad_name = cli.refusal("module update", json!({"module": "shape"}));
    assert_eq!(bad_name.code, "bad_manifest");
    assert!(bad_name.message.contains("other-shape"));
    assert!(bad_name.message.contains("shape"));

    let _: ModuleInstallResult = cli.run("module install", json!({"source": fork_dir}));
    server.stop();

    let restored: ModuleUndoResult = cli.run("module restore", json!({"module": "pulse"}));
    assert_eq!(restored.module.name, "pulse");
    let shown_restored: ModuleShowResult = cli.run("module show", json!({"module": "pulse"}));
    assert_eq!(
        shown_restored
            .module
            .source
            .as_ref()
            .map(|s| s.kind.as_str()),
        Some("git")
    );
    let undone: ModuleUndoResult = cli.run("module undo", json!({"module": "pulse"}));
    assert_eq!(undone.module.name, "pulse");
    let shown_undone: ModuleShowResult = cli.run("module show", json!({"module": "pulse"}));
    assert_eq!(
        shown_undone.module.source.as_ref().map(|s| s.kind.as_str()),
        Some("folder")
    );

    let builtin_update = cli.refusal("module update", json!({"module": "sessions"}));
    assert_eq!(builtin_update.code, "wrong_source");
    assert!(builtin_update.message.contains("built-in module"));

    let removed: ModuleRemoveResult = cli.run("module remove", json!({"module": "shape"}));
    assert_eq!(
        removed.source.as_ref().map(|s| s.kind.as_str()),
        Some("git")
    );
}

#[test]
fn module_and_plugin_install_refuse_each_others_repositories() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");

    let plugin_toml = "name = \"kit\"\nversion = \"0.1.0\"\nattn_api_version = 7\n";
    let module_toml = "name = \"tilemod\"\ntitle = \"Tile Mod\"\n";

    let plugin_folder = w.write_folder("plugin-folder", &[("attn-plugin.toml", plugin_toml)]);
    let module_folder = w.write_folder("module-folder", &[("module.toml", module_toml)]);

    let refused_mod_folder = cli.refusal("module install", json!({"source": plugin_folder}));
    assert_eq!(refused_mod_folder.code, "wrong_kind");
    assert!(
        refused_mod_folder
            .message
            .contains("is a plugin, not a module")
    );

    app.send(&InstallPluginMessage {
        source: module_folder.to_str().unwrap().into(),
        ..InstallPluginMessage::new()
    });
    let plugin_folder_res = app
        .await_event("plugin_action_result", |r: &PluginActionResultMessage| {
            r.action == "install"
        });
    assert!(!plugin_folder_res.success);
    assert!(
        plugin_folder_res
            .error
            .as_deref()
            .unwrap_or("")
            .contains("is a module, not a plugin")
    );

    let git_root = w.path("cross-kind-git");
    fs::create_dir_all(&git_root).unwrap();
    let (_b1, p_work) = init_bare_repo(&git_root, "kit.git");
    commit_and_push(
        &p_work,
        "main",
        &[("attn-plugin.toml", plugin_toml)],
        "init",
    );
    let (_b2, m_work) = init_bare_repo(&git_root, "tilemod.git");
    commit_and_push(&m_work, "main", &[("module.toml", module_toml)], "init");
    let server = GitHttpServer::start(git_root);

    let refused_mod_git = cli.refusal("module install", json!({"source": server.url("kit.git")}));
    assert_eq!(refused_mod_git.code, "wrong_kind");
    assert!(
        refused_mod_git
            .message
            .contains("is a plugin, not a module")
    );

    app.send(&InstallPluginMessage {
        source: server.url("tilemod.git"),
        ..InstallPluginMessage::new()
    });
    let plugin_git_res = app
        .await_event("plugin_action_result", |r: &PluginActionResultMessage| {
            r.action == "install"
        });
    assert!(!plugin_git_res.success);
    assert!(
        plugin_git_res
            .error
            .as_deref()
            .unwrap_or("")
            .contains("is a module, not a plugin")
    );
}

#[test]
fn module_reload_fork_source_replacement_undo_and_restore_edge_cases() {
    let checker_dir = tempfile::tempdir().unwrap();
    let checker = checker_dir.path().join("checker");
    write_program(&checker, "#!/bin/sh\nexit 0\n", 0o755);
    let mut w = World::with_env(&[], &[("ATTN_MODULE_CHECK_BIN", checker.to_str().unwrap())]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");

    let starter = w.path("notes");
    let made: ModuleNewResult = cli.run("module new", json!({"module": "notes", "to": starter}));
    assert_eq!(made.module, "notes");
    assert_eq!(made.files, 2);

    let bad_ref = cli.refusal("module install", json!({"source": starter, "ref": "main"}));
    assert_eq!(bad_ref.code, "bad_value");
    assert!(
        bad_ref.message.contains("Git ref") && bad_ref.message.contains("Git URL"),
        "bad_ref: {:?}",
        bad_ref.message
    );

    let first_cli = w.attn(&["module", "install", starter.to_str().unwrap()], "");
    assert!(first_cli.accepted, "{}", first_cli.stderr);
    assert!(
        first_cli
            .stdout
            .contains("notes: installed version 1 from "),
        "install:\n{}",
        first_cli.stdout
    );
    assert!(
        first_cli.stdout.contains(
            "next: run attn module open notes to show it, and attn module reload notes after edits"
        ),
        "install:\n{}",
        first_cli.stdout
    );

    let unchanged_reload: ModuleInstallResult =
        cli.run("module reload", json!({"module": "notes"}));
    assert!(!unchanged_reload.ran);
    assert_eq!(unchanged_reload.version, 1);

    let original_toml = fs::read_to_string(starter.join("module.toml")).unwrap();
    fs::write(
        starter.join("module.toml"),
        format!("{original_toml}\n# edited\n"),
    )
    .unwrap();
    let changed_reload: ModuleInstallResult = cli.run("module reload", json!({"module": "notes"}));
    assert!(changed_reload.ran);
    assert_eq!(changed_reload.version, 2);

    fs::write(
        starter.join("module.toml"),
        original_toml.replace("\"notes\"", "\"other\""),
    )
    .unwrap();
    let bad_name = cli.refusal("module reload", json!({"module": "notes"}));
    assert_eq!(bad_name.code, "bad_manifest");
    assert!(bad_name.message.contains("other"));
    assert!(bad_name.message.contains("notes"));

    fs::remove_dir_all(&starter).unwrap();
    let missing = cli.refusal("module reload", json!({"module": "notes"}));
    assert_eq!(missing.code, "not_found");
    assert!(missing.message.contains("was not found"));

    let non_empty = w.write_folder("non-empty", &[("keep.txt", "stay")]);
    let refused_fork = cli.refusal("module fork", json!({"module": "notes", "to": non_empty}));
    assert_eq!(refused_fork.code, "exists");

    let recovered = w.path("notes-recovered");
    let forked: ModuleForkResult =
        cli.run("module fork", json!({"module": "notes", "to": recovered}));
    assert_eq!(forked.files, 2);
    let shown_before_switch: ModuleShowResult = cli.run("module show", json!({"module": "notes"}));
    assert_eq!(
        shown_before_switch
            .module
            .source
            .as_ref()
            .and_then(|s| s.path.as_deref()),
        Some(starter.to_str().unwrap())
    );

    let switched = w.attn(&["module", "install", recovered.to_str().unwrap()], "");
    assert!(switched.accepted, "{}", switched.stderr);
    assert!(switched.stdout.contains("notes: version 3 now runs from "));
    assert!(switched.stdout.contains("replaced: "));
    assert!(!switched.stdout.contains("next: run attn module open"));

    let _: ModuleUndoResult = cli.run("module undo", json!({"module": "notes"}));
    let shown_undone: ModuleShowResult = cli.run("module show", json!({"module": "notes"}));
    assert_eq!(shown_undone.module.running, 2);
    assert_eq!(
        shown_undone
            .module
            .source
            .as_ref()
            .and_then(|s| s.path.as_deref()),
        Some(starter.to_str().unwrap())
    );

    let no_upstream = cli.refusal("module restore", json!({"module": "notes"}));
    assert_eq!(no_upstream.code, "not_built_in");
    assert!(
        no_upstream
            .message
            .contains("no built-in, plugin, or Git version")
    );

    let builtin_reload = cli.refusal("module reload", json!({"module": "sessions"}));
    assert_eq!(builtin_reload.code, "wrong_source");
    assert!(builtin_reload.message.contains("built-in module"));

    let sessions_fork = w.path("sessions-fork");
    let _: ModuleForkResult = cli.run(
        "module fork",
        json!({"module": "sessions", "to": sessions_fork}),
    );
    let sessions_toml = fs::read_to_string(sessions_fork.join("module.toml")).unwrap();
    fs::write(
        sessions_fork.join("module.toml"),
        sessions_toml.replace("Sessions", "My Sessions"),
    )
    .unwrap();
    let _: ModuleInstallResult = cli.run("module install", json!({"source": sessions_fork}));
    let restored = w.attn(&["module", "restore", "sessions"], "");
    assert!(restored.accepted, "{}", restored.stderr);
    assert!(restored.stdout.contains("sessions: restored to built-in"));

    let removed_out = w.attn(&["module", "remove", "notes"], "");
    assert!(removed_out.accepted, "{}", removed_out.stderr);
    assert!(removed_out.stdout.contains("its files stay in "));

    let legacy_folder = w.write_folder(
        "legacy",
        &[("module.toml", "name = \"legacy\"\ntitle = \"Legacy\"\n")],
    );
    let _: ModuleInstallResult = cli.run("module install", json!({"source": legacy_folder}));
    let profile_id = app.selected_profile();
    let history_path = w
        .data()
        .join("modules")
        .join(&profile_id)
        .join(".versions")
        .join("legacy")
        .join("versions.json");
    let mut history: Value =
        serde_json::from_str(&fs::read_to_string(&history_path).unwrap()).unwrap();
    for version in history["versions"].as_array_mut().unwrap() {
        version.as_object_mut().unwrap().remove("origin");
    }
    fs::write(
        &history_path,
        serde_json::to_string_pretty(&history).unwrap(),
    )
    .unwrap();
    w.restart();
    let cli = w.client();
    let legacy_reload = cli.refusal("module reload", json!({"module": "legacy"}));
    assert_eq!(legacy_reload.code, "wrong_source");
    assert!(legacy_reload.message.contains("has no recorded source"));
    let legacy_update = cli.refusal("module update", json!({"module": "legacy"}));
    assert_eq!(legacy_update.code, "wrong_source");
    assert!(legacy_update.message.contains("has no recorded source"));
}

#[test]
fn module_refresh_reloads_folder_updates_git_and_refuses_errors() {
    let checker_dir = tempfile::tempdir().unwrap();
    let checker = checker_dir.path().join("checker");
    write_program(&checker, "#!/bin/sh\nexit 0\n", 0o755);
    let mut w = World::with_env(&[], &[("ATTN_MODULE_CHECK_BIN", checker.to_str().unwrap())]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");

    let demo = w.write_folder(
        "demo",
        &[
            (
                "module.toml",
                "name = \"demo\"\ntitle = \"Demo\"\n\n[screen.main]\nscript = \"main.luau\"\nplace = \"tile\"\n",
            ),
            (
                "main.luau",
                "local ui = require(\"@rune/ui\")\nreturn { render = function() return ui.text(\"v1\") end }\n",
            ),
        ],
    );
    let installed: ModuleInstallResult = cli.run("module install", json!({"source": demo}));
    assert_eq!(installed.version, 1);

    let refresh =
        |conn: &App, module: &str, action: &str, req_id: &str| -> ModuleRefreshResultEvent {
            let req = ModuleRefreshMessage {
                module: module.into(),
                action: action.into(),
                request_id: Some(req_id.into()),
                ..ModuleRefreshMessage::new()
            };
            conn.request(
                &req,
                "module_refresh_result",
                |ev: &ModuleRefreshResultEvent| ev.request_id.as_deref() == Some(req_id),
            )
        };

    let same = refresh(&app, "demo", "reload", "reload-same");
    assert!(same.success, "{:?}", same.error);
    assert_eq!(same.version, Some(1));
    assert_eq!(same.changed, Some(false));

    fs::write(
        demo.join("main.luau"),
        "local ui = require(\"@rune/ui\")\nreturn { render = function() return ui.text(\"v2\") end }\n",
    )
    .unwrap();
    let changed = refresh(&app, "demo", "reload", "reload-v2");
    assert!(changed.success, "{:?}", changed.error);
    assert_eq!(changed.version, Some(2));
    assert_eq!(changed.changed, Some(true));
    let source: ModuleSourceEvent = app.await_event("module_source", |ev: &ModuleSourceEvent| {
        ev.module == "demo" && ev.version == 2
    });
    assert_eq!(
        source.origin.as_ref().map(|o| o.kind.as_str()),
        Some("folder")
    );

    let wrong = refresh(&app, "demo", "update", "update-folder");
    assert!(!wrong.success);
    let wrong_err = wrong.error.unwrap_or_default();
    assert!(wrong_err.contains("attn module reload demo"), "{wrong_err}");
    assert!(!wrong_err.contains("{attn "), "{wrong_err}");

    fs::remove_dir_all(&demo).unwrap();
    let missing = refresh(&app, "demo", "reload", "reload-missing");
    assert!(!missing.success);
    let missing_err = missing.error.unwrap_or_default();
    assert!(missing_err.contains("was not found"), "{missing_err}");
    assert!(
        missing_err.contains("attn module install <new-path>"),
        "{missing_err}"
    );
    assert!(
        missing_err.contains("attn module fork demo"),
        "{missing_err}"
    );
    assert!(!missing_err.contains("{attn "), "{missing_err}");

    let git_root = w.path("git-refresh");
    let (_, work) = init_bare_repo(&git_root, "upkeep.git");
    commit_and_push(
        &work,
        "main",
        &[
            (
                "module.toml",
                "name = \"upkeep\"\ntitle = \"Upkeep\"\n\n[screen.main]\nscript = \"main.luau\"\nplace = \"tile\"\n",
            ),
            (
                "main.luau",
                "local ui = require(\"@rune/ui\")\nreturn { render = function() return ui.text(\"git-v1\") end }\n",
            ),
        ],
        "v1",
    );
    let server = GitHttpServer::start(git_root);
    let url = server.url("upkeep.git");
    let git_installed: ModuleInstallResult = cli.run("module install", json!({"source": url}));
    assert_eq!(git_installed.version, 1);

    let git_same = refresh(&app, "upkeep", "update", "update-same");
    assert!(git_same.success, "{:?}", git_same.error);
    assert_eq!(git_same.version, Some(1));
    assert_eq!(git_same.changed, Some(false));

    commit_and_push(
        &work,
        "main",
        &[(
            "main.luau",
            "local ui = require(\"@rune/ui\")\nreturn { render = function() return ui.text(\"git-v2\") end }\n",
        )],
        "v2",
    );
    let git_updated = refresh(&app, "upkeep", "update", "update-v2");
    assert!(git_updated.success, "{:?}", git_updated.error);
    assert_eq!(git_updated.version, Some(2));
    assert_eq!(git_updated.changed, Some(true));
    let git_source: ModuleSourceEvent = app
        .await_event("module_source", |ev: &ModuleSourceEvent| {
            ev.module == "upkeep" && ev.version == 2
        });
    assert_eq!(
        git_source.origin.as_ref().map(|o| o.kind.as_str()),
        Some("git")
    );

    let wrong_git = refresh(&app, "upkeep", "reload", "reload-git");
    assert!(!wrong_git.success);
    let wrong_git_err = wrong_git.error.unwrap_or_default();
    assert!(
        wrong_git_err.contains("attn module update upkeep"),
        "{wrong_git_err}"
    );
    assert!(!wrong_git_err.contains("{attn "), "{wrong_git_err}");

    let builtin = refresh(&app, "sessions", "reload", "reload-builtin");
    assert!(!builtin.success);
    let builtin_err = builtin.error.unwrap_or_default();
    assert!(builtin_err.contains("built-in module"), "{builtin_err}");
    assert!(
        builtin_err.contains("attn module fork sessions"),
        "{builtin_err}"
    );
    assert!(!builtin_err.contains("{attn "), "{builtin_err}");

    let bad_action = refresh(&app, "upkeep", "bogus", "bad-action");
    assert!(!bad_action.success);
    assert!(
        bad_action
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("expected \"reload\" or \"update\"")
    );

    let created = profile_act(
        &app,
        &ProfileCreateMessage {
            name: "Other".into(),
            request_id: "create-other".into(),
            ..ProfileCreateMessage::new()
        },
        "create-other",
    );
    let other_id = created.profile.expect("created profile").id;
    let other_app = w.app();
    profile_act(
        &other_app,
        &ProfileSelectMessage {
            profile_id: other_id,
            request_id: "select-other".into(),
            ..ProfileSelectMessage::new()
        },
        "select-other",
    );
    let cross_profile = refresh(&other_app, "upkeep", "update", "other-profile");
    assert!(!cross_profile.success);
    assert!(
        cross_profile
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("no module upkeep")
    );
    other_app.close();
    server.stop();
}
