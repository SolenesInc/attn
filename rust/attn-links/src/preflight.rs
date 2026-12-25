//! Checks, before an agent is started, that this instance's app, daemon, tools and folders fit together.

mod daemon;
mod launch;
mod machine;

use attn_foundation::config;
use attn_harness::headless;
use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use serde::Serialize;

use daemon::{Health, daemon_agents, daemon_health};
use machine::{app_protocol, go_cache_paths, require_socket, writable, writable_cache};

pub const STATUS_PASS: &str = "pass";
pub const STATUS_WARN: &str = "warn";
pub const STATUS_FAIL: &str = "fail";

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub agent: String,
    pub agent_source: String,
    pub model: String,
    pub model_source: String,
    pub effort: String,
    pub effort_source: String,
    pub working_dir: String,
    pub app_path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ResolvedValue {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub value: String,
    pub source: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Launch {
    pub agent: ResolvedValue,
    pub model: ResolvedValue,
    pub effort: ResolvedValue,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Routing {
    pub instance: String,
    pub label: String,
    pub data_dir: String,
    pub socket: String,
    pub ws_port: String,
    pub bundle_id: String,
    pub app_path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Check {
    pub name: String,
    pub status: &'static str,
    pub summary: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub action: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    pub status: &'static str,
    pub routing: Routing,
    pub launch: Launch,
    pub checks: Vec<Check>,
}

impl Report {
    pub fn ok(&self) -> bool {
        self.status != STATUS_FAIL
    }
}

fn pass(name: &str, summary: impl Into<String>) -> Check {
    Check {
        name: name.into(),
        status: STATUS_PASS,
        summary: summary.into(),
        action: String::new(),
    }
}

fn fail(name: &str, summary: impl Into<String>, action: impl Into<String>) -> Check {
    Check {
        status: STATUS_FAIL,
        action: action.into(),
        ..pass(name, summary)
    }
}

fn warn(name: &str, summary: impl Into<String>, action: impl Into<String>) -> Check {
    Check {
        status: STATUS_WARN,
        ..fail(name, summary, action)
    }
}

pub async fn run(ctx: &CancelCtx, opts: &Options) -> Report {
    let (mut routing, unroutable) = files::run(resolve_routing).await;
    if !opts.app_path.trim().is_empty() {
        routing.app_path = filepath::clean(opts.app_path.trim());
    }
    let launch = Launch::of(opts);
    let mut checks = Vec::new();

    let agents = daemon_agents(ctx, &routing.ws_port).await;
    checks.extend(launch.check(&agents).await);
    checks.extend(check_paths(opts, &routing).await);
    checks.extend(check_go_caches(ctx).await);
    checks.push(check_socket(&routing, unroutable).await);

    let app = app_protocol(ctx, &routing.app_path).await;
    checks.push(match &app {
        Err(err) => fail(
            "protocol.cli_app",
            format!("could not read the installed app protocol: {err}"),
            "Build and install this instance's app, then rerun preflight.",
        ),
        Ok(app) if app != attn_protocol::PROTOCOL_VERSION => fail(
            "protocol.cli_app",
            format!(
                "CLI protocol {} does not match installed app protocol {app}",
                attn_protocol::PROTOCOL_VERSION
            ),
            "Rebuild and install the selected instance from this checkout.",
        ),
        Ok(app) => pass(
            "protocol.cli_app",
            format!("CLI and installed app use protocol {app}"),
        ),
    });

    let health = daemon_health(ctx, &routing.ws_port).await;
    checks.extend(check_daemon(&routing, &health, app.ok()));
    checks.push(pass("headless.tasks", headless_tasks(&health)));

    let has = |status| checks.iter().any(|check| check.status == status);
    let status = [STATUS_FAIL, STATUS_WARN]
        .into_iter()
        .find(|status| has(*status));
    Report {
        status: status.unwrap_or(STATUS_PASS),
        routing,
        launch,
        checks,
    }
}

async fn check_paths(opts: &Options, routing: &Routing) -> Vec<Check> {
    let named = opts.working_dir.trim().to_string();
    let (data_dir, app_path) = (routing.data_dir.clone(), routing.app_path.clone());
    files::outside(move |fs| {
        let working_dir = if named.is_empty() {
            filepath::working_dir().unwrap_or_default()
        } else {
            named
        };
        let paths = [
            (
                "path.working_directory",
                working_dir,
                "Choose a writable checkout or fix its permissions.",
            ),
            (
                "path.instance_data",
                data_dir,
                "Install or initialize the selected non-production instance, then fix the data directory permissions.",
            ),
            (
                "path.applications",
                filepath::dir(&app_path),
                "Create a writable app install directory for the selected instance.",
            ),
        ];
        let checked = paths.map(|(name, path, action)| match writable(fs, &path) {
            Err(err) => fail(name, format!("{path} is not writable: {err}"), action),
            Ok(()) => pass(name, path),
        });
        checked.to_vec()
    })
    .await
}

async fn check_go_caches(ctx: &CancelCtx) -> Vec<Check> {
    let paths = match go_cache_paths(ctx).await {
        Ok(paths) => paths,
        Err(err) => {
            return vec![fail(
                "path.go_caches",
                format!("could not resolve Go cache paths: {err}"),
                "Run `go env GOCACHE GOMODCACHE` and fix the reported tool or cache-path problem.",
            )];
        }
    };
    files::outside(move |fs| {
        let named = ["path.go_build_cache", "path.go_module_cache"]
            .into_iter()
            .zip(paths);
        let checked = named.map(|(name, path)| match writable_cache(fs, &path) {
            Err(err) => fail(
                name,
                format!("{path} is not writable: {err}"),
                "Point Go at a writable cache or fix this directory's permissions.",
            ),
            Ok(()) => pass(name, path),
        });
        checked.collect()
    })
    .await
}

async fn check_socket(routing: &Routing, unroutable: Option<String>) -> Check {
    if let Some(err) = unroutable {
        return fail(
            "routing.socket",
            format!("could not canonicalize active routing paths: {err}"),
            "Use absolute paths for ATTN_DATA_DIR and ATTN_SOCKET_PATH, or fix inaccessible symlink ancestors.",
        );
    }
    let socket = routing.socket.clone();
    files::run(move |fs| match require_socket(fs, &socket) {
        Err(err) => fail(
            "routing.socket",
            format!("expected daemon socket {socket} is unavailable: {err}"),
            "Start the daemon for the active instance and verify ATTN_INSTANCE/ATTN_SOCKET_PATH routing.",
        ),
        Ok(()) => pass("routing.socket", socket),
    })
    .await
}

fn check_daemon(
    routing: &Routing,
    health: &Result<Health, String>,
    app: Option<String>,
) -> [Check; 3] {
    let health = match health {
        Ok(health) => health,
        Err(err) => {
            return [
                fail(
                    "daemon.readiness",
                    format!("daemon health is unavailable: {err}"),
                    "Start the daemon for the active instance and rerun preflight.",
                ),
                fail(
                    "routing.daemon",
                    format!(
                        "daemon health is unavailable on 127.0.0.1:{}: {err}",
                        routing.ws_port
                    ),
                    "Start the daemon for the active instance and verify the selected port is reachable.",
                ),
                fail(
                    "protocol.app_daemon",
                    "app/daemon protocol compatibility could not be verified",
                    "Start the selected instance's daemon and rerun preflight.",
                ),
            ];
        }
    };
    let readiness = match health.status.trim() {
        "ok" => pass("daemon.readiness", "daemon startup is complete"),
        status => fail(
            "daemon.readiness",
            format!("daemon status is {}", attn_rt::golang::quote(status)),
            "Wait for daemon startup to finish, then rerun preflight.",
        ),
    };
    let Health {
        instance,
        data_dir,
        socket_path: socket,
        ..
    } = health;
    let port = health.port();
    let is_ours = *instance == routing.label
        && *data_dir == routing.data_dir
        && *socket == routing.socket
        && port == routing.ws_port;
    let route = if !health.routing_path_error.is_empty() {
        fail(
            "routing.daemon",
            format!(
                "daemon could not canonicalize its routing paths: {}",
                health.routing_path_error
            ),
            "Use absolute daemon routing paths or fix inaccessible symlink ancestors, then restart this instance's daemon.",
        )
    } else if is_ours {
        let route = format!("instance={instance} socket={socket} port={port}");
        pass("routing.daemon", route)
    } else {
        fail(
            "routing.daemon",
            format!(
                "daemon routing mismatch: instance={instance} data_dir={data_dir} socket={socket} port={port}"
            ),
            "Select the intended instance with `attn instance-env`, clear inherited routing overrides, and restart only that instance's daemon.",
        )
    };
    let protocol = &health.protocol;
    let speaks = match app {
        None => fail(
            "protocol.app_daemon",
            "app/daemon protocol compatibility could not be verified because the app protocol is unavailable",
            "Build and install this instance's app, then rerun preflight.",
        ),
        Some(app) if app == *protocol => pass(
            "protocol.app_daemon",
            format!("installed app and daemon use protocol {protocol}"),
        ),
        Some(app) => fail(
            "protocol.app_daemon",
            format!("installed app protocol {app} does not match daemon protocol {protocol}"),
            "Restart the daemon from the selected instance's installed app.",
        ),
    };
    [readiness, route, speaks]
}

fn headless_tasks(health: &Result<Health, String>) -> String {
    match health.as_ref().map(|health| health.headless_tasks.trim()) {
        Ok(mode) if !mode.is_empty() => format!("daemon headless tasks {mode}"),
        _ => format!(
            "daemon mode unavailable; this CLI resolves headless tasks {}",
            headless::describe()
        ),
    }
}

/// Where this process finds its instance, and why a path of it could not be made canonical.
fn resolve_routing(fs: &Fs) -> (Routing, Option<String>) {
    let instance = config::instance();
    let canonical = |path: String| match config::canonical_runtime_path(fs, &path) {
        Ok(path) => (path, None),
        Err(err) => {
            let path = path.trim();
            let path = filepath::abs(path).unwrap_or_else(|_| filepath::clean(path));
            (path, Some(err.to_string()))
        }
    };
    let (data_dir, no_data_dir) = canonical(config::data_dir());
    let (socket, no_socket) = canonical(config::socket_path());
    let unroutable = (no_data_dir.is_some() || no_socket.is_some()).then(|| {
        let words = |err: Option<String>| err.unwrap_or_else(|| "<nil>".into());
        format!(
            "data_dir: {}; socket: {}",
            words(no_data_dir),
            words(no_socket)
        )
    });
    let label = if instance.is_empty() {
        "default".into()
    } else {
        instance.clone()
    };
    let routing = Routing {
        label,
        data_dir,
        socket,
        ws_port: config::ws_port(fs),
        bundle_id: config::bundle_identifier_for_instance(&instance),
        app_path: config::app_path_for_instance(&instance),
        instance,
    };
    (routing, unroutable)
}
