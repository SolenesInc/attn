//! Go's package reads the environment at each call, and so does this one.

use std::sync::{LazyLock, OnceLock};

use attn_rt::files::{Fs, here};
use attn_rt::golang::text::{PathError, equal_fold, to_lower};
use attn_rt::golang::{filepath, quote, tolerant_json};
use serde_json::value::RawValue;

mod banner;
mod clienttoken;
mod instance_port;
mod routing_fence;

pub use banner::*;
pub use clienttoken::*;
pub use instance_port::*;
pub use routing_fence::*;

/// Empty when it is not set.
pub fn env(name: &str) -> String {
    std::env::var_os(name).map_or_else(String::new, |value| value.to_string_lossy().into_owned())
}

pub fn trimmed_env(name: &str) -> String {
    env(name).trim().to_string()
}

pub fn user_home_dir() -> Option<String> {
    Some(env("HOME")).filter(|home| !home.is_empty())
}

fn home_or_tmp() -> String {
    user_home_dir().unwrap_or_else(|| "/tmp".into())
}

/// This process's binary, as it was called when the process first asked. A path read after an update replaced the binary
/// would end in " (deleted)" on Linux, so a daemon asks at start.
pub fn executable() -> Option<&'static str> {
    static EXECUTABLE: LazyLock<Option<String>> = LazyLock::new(|| {
        let path = std::env::current_exe().ok()?.to_string_lossy().into_owned();
        let deleted = path.strip_suffix(" (deleted)").map(str::to_string);
        Some(deleted.unwrap_or(path))
    });
    EXECUTABLE.as_deref()
}

#[derive(Default)]
struct ConfigFile {
    db_path: String,
    socket_path: String,
}

/// config.json as it was when the process first asked for a path that it can set. A daemon asks at start.
fn config_file() -> &'static ConfigFile {
    static LOADED: OnceLock<ConfigFile> = OnceLock::new();
    LOADED.get_or_init(|| load_config().unwrap_or_default())
}

fn load_config() -> Option<ConfigFile> {
    let path = match env("ATTN_CONFIG_PATH") {
        named if named.is_empty() => filepath::join(&[&data_dir(), "config.json"]),
        named => named,
    };
    #[expect(
        clippy::disallowed_methods,
        reason = "startup config is read once synchronously"
    )]
    let raw = here(|fs| fs.read(&path)).ok()?;
    let mut loaded = ConfigFile::default();
    for (key, value) in fields_in_order(&raw)? {
        let Ok(value) = serde_json::from_str::<String>(value.get()) else {
            continue;
        };
        if equal_fold(&key, "db_path") {
            loaded.db_path = value;
        } else if equal_fold(&key, "socket_path") {
            loaded.socket_path = value;
        }
    }
    Some(loaded)
}

/// The fields of a JSON object as Go fills a struct from them: in the order they stand, repeated ones too.
fn fields_in_order(raw: &[u8]) -> Option<Vec<(String, Box<RawValue>)>> {
    struct Fields(Vec<(String, Box<RawValue>)>);
    impl<'de> serde::Deserialize<'de> for Fields {
        fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Fields, D::Error> {
            struct InOrder;
            impl<'de> serde::de::Visitor<'de> for InOrder {
                type Value = Fields;
                fn expecting(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    to.write_str("an object")
                }
                fn visit_map<A: serde::de::MapAccess<'de>>(
                    self,
                    mut map: A,
                ) -> Result<Fields, A::Error> {
                    let mut fields = Vec::new();
                    while let Some(field) = map.next_entry()? {
                        fields.push(field);
                    }
                    Ok(Fields(fields))
                }
            }
            from.deserialize_map(InOrder)
        }
    }
    let fields: Option<Fields> = serde_json::from_str(&tolerant_json(raw)).ok();
    fields.map(|Fields(fields)| fields)
}

/// ^[a-z0-9][a-z0-9-]{0,15}$
fn is_instance_name(name: &str) -> bool {
    let word = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    (1..=16).contains(&name.len()) && !name.starts_with('-') && name.bytes().all(word)
}

const INSTANCE_NAME_RULE: &str = "must match ^[a-z0-9][a-z0-9-]{0,15}$";

fn normalized(name: &str) -> String {
    to_lower(name.trim())
}

/// Empty for the production instance, and for a name that no instance can have.
pub fn instance() -> String {
    Some(normalized(&env("ATTN_INSTANCE")))
        .filter(|name| is_instance_name(name))
        .unwrap_or_default()
}

pub fn validate_instance() -> Result<(), String> {
    let raw = env("ATTN_INSTANCE");
    validate_instance_name(&raw).map_err(|_| {
        format!(
            "invalid ATTN_INSTANCE={}: {INSTANCE_NAME_RULE}",
            quote(raw.trim())
        )
    })
}

pub fn instance_label() -> String {
    Some(instance())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "default".into())
}

/// Empty for the production instance under any name.
fn derived_from(instance: &str) -> String {
    Some(normalized(instance))
        .filter(|name| name != "default" && is_instance_name(name))
        .unwrap_or_default()
}

fn of_instance(base: &str, separator: &str, instance: &str) -> String {
    match &derived_from(instance)[..] {
        "" => base.to_string(),
        name => format!("{base}{separator}{name}"),
    }
}

pub fn deep_link_scheme() -> String {
    deep_link_scheme_for_instance(&instance())
}

pub fn deep_link_scheme_for_instance(instance: &str) -> String {
    of_instance("attn", "-", instance)
}

pub fn bundle_identifier_for_instance(instance: &str) -> String {
    of_instance("com.attn.manager", ".", instance)
}

pub fn app_name_for_instance(instance: &str) -> String {
    of_instance("attn", "-", instance)
}

const MAC: bool = cfg!(target_os = "macos");

pub fn app_path_for_instance(instance: &str) -> String {
    let (home, name) = (home_or_tmp(), app_name_for_instance(instance));
    if MAC {
        return filepath::join(&[&home, "Applications", &format!("{name}.app")]);
    }
    filepath::join(&[&xdg_data_home(&home), &name])
}

fn xdg_data_home(home: &str) -> String {
    match trimmed_env("XDG_DATA_HOME") {
        named if named.is_empty() => filepath::join(&[home, ".local", "share"]),
        named => named,
    }
}

pub fn app_executable_for_instance(fs: &Fs, instance: &str) -> String {
    app_executable_in_tree(fs, &app_path_for_instance(instance))
}

pub fn app_executable_in_tree(fs: &Fs, app_path: &str) -> String {
    if !MAC {
        return filepath::join(&[app_path, "bin", "attn-app"]);
    }
    let native = filepath::join(&[app_path, "Contents", "MacOS", "attn-app"]);
    if fs.metadata(&native).is_ok() {
        return native;
    }
    filepath::join(&[app_path, "Contents", "MacOS", TAURI_APP_EXECUTABLE])
}

const TAURI_APP_EXECUTABLE: &str = "app";

pub fn build_identity_in_tree(app_path: &str) -> String {
    let folder = if MAC {
        "Contents/Resources"
    } else {
        "resources"
    };
    filepath::join(&[app_path, folder, "build-identity.json"])
}

pub fn app_daemon_binary_for_instance(instance: &str) -> String {
    app_daemon_binary_in_tree(&app_path_for_instance(instance))
}

pub fn app_cli_binary_for_instance(instance: &str) -> String {
    let daemon = app_daemon_binary_for_instance(instance);
    filepath::join(&[&filepath::dir(&daemon), "attn"])
}

pub fn app_daemon_binary_in_tree(app_path: &str) -> String {
    let folder = if MAC { "Contents/MacOS" } else { "bin" };
    filepath::join(&[app_path, folder, "attnd"])
}

pub fn validate_instance_name(name: &str) -> Result<(), String> {
    let normal = normalized(name);
    if normal.is_empty() || is_instance_name(&normal) {
        return Ok(());
    }
    Err(format!(
        "invalid instance name {}: {INSTANCE_NAME_RULE}",
        quote(name)
    ))
}

/// Empty for the production instance.
pub fn normalize_instance_name(name: &str) -> Result<String, String> {
    validate_instance_name(name)?;
    let normal = normalized(name);
    Ok(if normal == "default" {
        String::new()
    } else {
        normal
    })
}

pub fn data_dir() -> String {
    let named = trimmed_env("ATTN_DATA_DIR");
    if !named.is_empty() {
        return filepath::clean(&named);
    }
    assert!(
        !under_test(),
        "config: ATTN_DATA_DIR is not set under cargo test: a test must never resolve the real data folder. Run the code in a process whose environment names a folder of the test's own. Never redirect HOME to work around this"
    );
    default_data_dir(&instance())
}

/// Whether this process is a test binary: cargo ends the names of those, and of no binary that it installs, in a hash.
pub(crate) fn under_test() -> bool {
    let name = executable().map(filepath::base).unwrap_or_default();
    let hash = name.rsplit_once('-').map_or("", |(_, hash)| hash);
    hash.len() == 16 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn default_data_dir(instance: &str) -> String {
    let base = match user_home_dir() {
        Some(home) => filepath::join(&[&home, ".attn"]),
        None => "/tmp/.attn".into(),
    };
    of_instance_folder(base, instance)
}

fn of_instance_folder(base: String, instance: &str) -> String {
    if instance.is_empty() {
        return base;
    }
    format!("{base}-{instance}")
}

/// Points the daemon at a test's fake keychain by its URL, or at none with NO_KEYCHAIN, so a test never reaches the
/// machine's own keychain.
pub const TEST_KEYCHAIN_ENV: &str = "ATTN_TEST_KEYCHAIN";
pub const NO_KEYCHAIN: &str = "none";

pub const ANALYTICS_INGEST_URL_ENV: &str = "ATTN_ANALYTICS_INGEST_URL";
pub const CLOUD_URL_ENV: &str = "ATTN_CLOUD_URL";
pub const TYPESAFE_URL_ENV: &str = "ATTN_TYPESAFE_URL";
pub const BROUT_LISTEN_ENV: &str = "ATTN_BROUT_LISTEN";
const DEFAULT_ANALYTICS_INGEST_URL: &str = "https://attn-telemetry.caketroll.cloud";
const UNREACHABLE_ANALYTICS_INGEST: &str = "http://127.0.0.1:1";

pub fn analytics_ingest_url() -> String {
    let named = trimmed_env(ANALYTICS_INGEST_URL_ENV);
    if !named.is_empty() {
        return named.trim_end_matches('/').to_string();
    }
    match non_production_instance() {
        Some(_) => UNREACHABLE_ANALYTICS_INGEST.into(),
        None => DEFAULT_ANALYTICS_INGEST_URL.into(),
    }
}

pub fn typesafe_url() -> String {
    trimmed_env(TYPESAFE_URL_ENV)
        .trim_end_matches('/')
        .to_string()
}

pub fn brout_listen() -> String {
    trimmed_env(BROUT_LISTEN_ENV)
}

/// Why usage analytics of this daemon go nowhere, or None when they are uploaded.
pub fn analytics_ingest_off_reason() -> Option<String> {
    if !trimmed_env(ANALYTICS_INGEST_URL_ENV).is_empty() {
        return None;
    }
    let instance = non_production_instance()?;
    Some(format!(
        "Uploads go to {UNREACHABLE_ANALYTICS_INGEST}, where nothing listens, because this is {instance}, not production. Start its daemon with {ANALYTICS_INGEST_URL_ENV}=<url> to upload to an attn-ingest."
    ))
}

fn non_production_instance() -> Option<String> {
    let instance = instance();
    if !instance.is_empty() {
        return Some(format!("instance {instance}"));
    }
    let production = default_data_dir("");
    let folder = filepath::dir(&socket_path());
    if folder != production {
        return Some(format!("data folder {folder}"));
    }
    let database = filepath::clean(&db_path());
    (database != filepath::join(&[&production, "home.db"])).then(|| format!("database {database}"))
}

pub fn config_path() -> String {
    match trimmed_env("ATTN_CONFIG_PATH") {
        named if named.is_empty() => filepath::join(&[&data_dir(), "config.json"]),
        named => filepath::clean(&named),
    }
}

pub fn plugin_dir() -> String {
    match trimmed_env("ATTN_PLUGIN_DIR") {
        named if named.is_empty() => filepath::join(&[&data_dir(), "plugins"]),
        named => named,
    }
}

pub fn data_dir_for_instance(instance: &str) -> String {
    default_data_dir(&derived_from(instance))
}

pub fn socket_path_for_instance(instance: &str) -> String {
    filepath::join(&[&data_dir_for_instance(instance), "attn.sock"])
}

fn placed(variable: &str, in_file: impl FnOnce(&ConfigFile) -> &str, name: &str) -> String {
    let named = env(variable);
    if !named.is_empty() {
        return named;
    }
    match in_file(config_file()) {
        "" => filepath::join(&[&data_dir(), name]),
        named => named.to_string(),
    }
}

pub fn db_path() -> String {
    placed("ATTN_DB_PATH", |file| &file.db_path, "home.db")
}

pub fn socket_path() -> String {
    placed("ATTN_SOCKET_PATH", |file| &file.socket_path, "attn.sock")
}

const SESSION_HOME_ENV: &str = "ATTN_SESSION_HOME";
const SESSION_BINARY_ENV: &str = "ATTN_SESSION_BINARY";

pub fn validate_daemon_isolation(fs: &Fs, socket_path: &str) -> Result<(), String> {
    validate_daemon_database_isolation(fs, socket_path)?;
    validate_session_home(fs)
}

fn resolved(fs: &Fs, what: &str, path: &str) -> Result<String, String> {
    canonical_runtime_path(fs, path).map_err(|err| format!("resolve {what}: {err}"))
}

fn validate_daemon_database_isolation(fs: &Fs, socket_path: &str) -> Result<(), String> {
    let socket_dir = resolved(fs, "daemon socket root", &filepath::dir(socket_path.trim()))?;
    let data_dir = resolved(fs, "instance data dir", &data_dir())?;
    if socket_dir == data_dir {
        return Ok(());
    }
    let database = resolved(fs, "daemon DB path", &db_path())?;
    let own = filepath::join(&[&data_dir, "home.db"]);
    let own = resolved(fs, "instance DB path", &own)?;
    if database != own {
        return Ok(());
    }
    Err(format!(
        "refusing to start daemon with socket root {} while DB path still resolves to the {} instance store {}; set ATTN_DB_PATH to an isolated database or use ATTN_INSTANCE",
        quote(&socket_dir),
        instance_label(),
        quote(&own)
    ))
}

/// What attn sets for one session, and nothing that outlives the session may inherit.
pub const SESSION_SCOPED_ENV: [&str; 14] = [
    SESSION_HOME_ENV,
    SESSION_BINARY_ENV,
    "ATTN_TERMINAL_ID",
    "ATTN_SESSION_ID",
    "ATTN_AGENT",
    "ATTN_INSIDE_APP",
    "ATTN_WRAPPER_PATH",
    "ATTN_AGENT_CREDENTIAL",
    "ATTN_CLAUDE_MOD_SOCKET",
    "ATTN_RUNTIME_LIFECYCLE",
    "ATTN_HOST",
    "ATTN_PTY_HOST_NAME",
    "ATTN_CODEX_SHARED_PROFILE",
    "ATTN_OPENCODE_PROFILE",
];

pub fn instance_origin_path(data_dir: &str) -> String {
    filepath::join(&[data_dir, "origin.json"])
}

/// The worktree that an instance was made from, or empty.
pub fn instance_origin_worktree(fs: &Fs, data_dir: &str) -> String {
    let raw = fs.read(instance_origin_path(data_dir)).unwrap_or_default();
    let mut worktree = String::new();
    for (key, value) in fields_in_order(&raw).unwrap_or_default() {
        if !equal_fold(&key, "worktree") {
            continue;
        }
        match serde_json::from_str::<Option<String>>(value.get()) {
            Ok(Some(named)) => worktree = named,
            Ok(None) => {}
            Err(_) => return String::new(),
        }
    }
    worktree.trim().to_string()
}

pub fn routing_env(fs: &Fs, data_dir: &str) -> [String; 7] {
    [
        format!("ATTN_DATA_DIR={data_dir}"),
        format!("ATTN_INSTANCE={}", instance()),
        format!("ATTN_DB_PATH={}", db_path()),
        format!("ATTN_SOCKET_PATH={}", socket_path()),
        format!("ATTN_WS_PORT={}", ws_port(fs)),
        format!("ATTN_CONFIG_PATH={}", config_path()),
        format!("ATTN_PLUGIN_DIR={}", plugin_dir()),
    ]
}

pub fn session_marker_env(fs: &Fs, data_dir: &str) -> [String; 2] {
    let or_given = |path: &str| canonical_runtime_path(fs, path).unwrap_or_else(|_| path.into());
    let binary = executable().unwrap_or_default();
    [
        format!("{SESSION_HOME_ENV}={}", or_given(data_dir)),
        format!("{SESSION_BINARY_ENV}={}", or_given(binary)),
    ]
}

/// Whether this process is inside a session of the home that its own paths name. An instance that an agent tests is not.
pub fn is_in_a_session_of_this_home(fs: &Fs) -> bool {
    let home = trimmed_env(SESSION_HOME_ENV);
    let canonical = |path: &str| canonical_runtime_path(fs, path).ok();
    !home.is_empty() && canonical(&home).is_some_and(|home| canonical(&data_dir()) == Some(home))
}

pub fn validate_session_home(fs: &Fs) -> Result<(), String> {
    let home = trimmed_env(SESSION_HOME_ENV);
    if home.is_empty() || !derived_from(&instance()).is_empty() {
        return Ok(());
    }
    let home = resolved(fs, SESSION_HOME_ENV, &home)?;
    let routes = [
        ("ATTN_DATA_DIR", data_dir()),
        ("ATTN_DB_PATH", db_path()),
        ("ATTN_SOCKET_PATH", socket_path()),
    ];
    let mut inside = 0;
    let mut described = String::new();
    for (name, path) in &routes {
        let path = resolved(fs, name, path)?;
        let within = runtime_path_within(&path, &home);
        inside += usize::from(within);
        let place = if within { "inside" } else { "outside" };
        described += &format!("  {name}={path} ({place})\n");
    }
    if inside == 0 {
        return Ok(());
    }
    if inside == routes.len() {
        return validate_session_binary(fs, &home);
    }
    Err(format!(
        "refusing to start a daemon or open a database: this process is inside an attn session of {home}, and its paths point only partly there:\n{described}A partly inherited environment acts on that home's daemon or database.\nSelect an instance with `eval \"$(attn instance-env <name>)\"`, or point all three outside {home}"
    ))
}

fn validate_session_binary(fs: &Fs, home: &str) -> Result<(), String> {
    let executable = executable().ok_or("resolve this binary: the system does not name it")?;
    let this = resolved(fs, "this binary", executable)?;
    let session_binary = trimmed_env(SESSION_BINARY_ENV);
    if this == session_binary || this == daemon_beside_cli(&session_binary) {
        return Ok(());
    }
    Err(format!(
        "refusing to start a daemon or open the database on {home} from {this}.\nThis process is inside an attn session whose daemon runs from {session_binary}.\nA different build here would replace that daemon and migrate its database.\nTo test this build, select an instance: eval \"$({this} instance-env <name>)\"\nTo make it the installed build, run `make install`. To run it anyway, start it from a terminal outside attn"
    ))
}

fn daemon_beside_cli(binary: &str) -> String {
    if filepath::base(binary) != "attn" {
        return binary.to_string();
    }
    filepath::join(&[&filepath::dir(binary), "attnd"])
}

/// The path with its links resolved. The part that does not exist stays as it is written.
pub fn canonical_runtime_path(fs: &Fs, path: &str) -> Result<String, PathError> {
    let path = path.trim();
    if path.is_empty() {
        return Ok(String::new());
    }
    let absolute = filepath::abs(path)?;
    let mut existing = absolute.clone();
    let mut missing = Vec::new();
    loop {
        match filepath::eval_symlinks(fs, &existing) {
            Ok(resolved) => {
                let mut parts = vec![&resolved[..]];
                parts.extend(missing.iter().rev().map(String::as_str));
                return Ok(filepath::join(&parts));
            }
            Err(err) if err.err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        let parent = filepath::dir(&existing);
        if parent == existing {
            return Ok(absolute);
        }
        missing.push(filepath::base(&existing).to_string());
        existing = parent;
    }
}

pub fn state_path() -> String {
    let called = std::env::args_os().next().unwrap_or_default();
    let called = called.to_string_lossy();
    let binary = filepath::base(&called);
    let Some(home) = user_home_dir() else {
        return format!("/tmp/.{binary}-state.json");
    };
    let state = of_instance_folder(format!(".{binary}-state"), &instance());
    filepath::join(&[&home, &format!("{state}.json")])
}

pub fn app_local_data_dir_for_instance(instance: &str) -> String {
    let (home, bundle) = (home_or_tmp(), bundle_identifier_for_instance(instance));
    if MAC {
        return filepath::join(&[&home, "Library", "Application Support", &bundle]);
    }
    filepath::join(&[&xdg_data_home(&home), &bundle])
}

pub fn app_local_data_dir() -> String {
    app_local_data_dir_for_instance(&instance())
}

pub fn app_lock_path_for_instance(instance: &str) -> String {
    let label = Some(normalized(instance)).filter(|label| is_instance_name(label));
    let label = label.unwrap_or_else(|| "default".into());
    let lock = format!("app-{label}.lock");
    filepath::join(&[&home_or_tmp(), ".attn.locks", &lock])
}

pub fn log_path() -> String {
    filepath::join(&[&data_dir(), "daemon.log"])
}

pub fn ws_port(fs: &Fs) -> String {
    match trimmed_env("ATTN_WS_PORT") {
        named if named.is_empty() => ws_port_for_instance(fs, &instance()),
        named => named,
    }
}

/// 32-bit FNV-1a.
fn instance_fnv(instance: &str) -> u32 {
    instance.bytes().fold(0x811c_9dc5, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

pub fn mock_github_port_for_instance(instance: &str) -> String {
    match &derived_from(instance)[..] {
        "" => "19850".into(),
        name => (32000 + instance_fnv(name) % 1000).to_string(),
    }
}

pub fn ws_bind_address() -> String {
    match trimmed_env("ATTN_WS_BIND") {
        named if named.is_empty() => "127.0.0.1".into(),
        named => named,
    }
}

/// Empty when no app has written one yet.
pub fn browser_host_token(fs: &Fs) -> String {
    let named = trimmed_env("ATTN_BROWSER_HOST_TOKEN");
    if !named.is_empty() {
        return named;
    }
    let path = filepath::join(&[&data_dir(), "browser-host-token"]);
    let raw = fs.read(path).unwrap_or_default();
    String::from_utf8_lossy(&raw).trim().to_string()
}

pub fn pid_path() -> String {
    filepath::join(&[&filepath::dir(&socket_path()), "attn.pid"])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

pub fn debug_level() -> LogLevel {
    match &env("DEBUG")[..] {
        "trace" => LogLevel::Trace,
        "debug" | "1" | "true" => LogLevel::Debug,
        "info" => LogLevel::Info,
        "warn" => LogLevel::Warn,
        _ => LogLevel::Error,
    }
}

pub const DEFAULT_PPROF_PORT: u16 = 6060;

/// Where the diagnostics are served, always on loopback, or None when nobody asked for them.
pub fn pprof_addr() -> Option<String> {
    let asked = to_lower(&trimmed_env("ATTN_PPROF"));
    let port = match &asked[..] {
        "" | "0" | "off" | "false" | "no" => return None,
        "1" | "on" | "true" | "yes" => DEFAULT_PPROF_PORT,
        named => {
            let port = named.rsplit(':').next().unwrap_or_default();
            port.parse().ok().filter(|port| *port > 0)?
        }
    };
    Some(format!("127.0.0.1:{port}"))
}

pub fn conversations_dir() -> String {
    filepath::join(&[&data_dir(), "conversations"])
}
