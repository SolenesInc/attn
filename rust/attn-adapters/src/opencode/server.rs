use std::collections::{BTreeMap, HashMap};
use std::io::ErrorKind;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::{embedfiles, launchenv, unixsock};
use attn_harness::Error;
use attn_harness::harness::{
    Reporter, SessionID, TerminalID, TerminalSpec, Turn, TurnEvent, environ, user_env,
};
use attn_protocol::Session;
use attn_rt::files::{self, Fs};
use attn_rt::gojson::{self, from_json};
use attn_rt::golang::filepath::join;
use attn_rt::golang::text::PathError;
use attn_rt::golang::{self, duration_string};
use attn_rt::{CancelCtx, CtxError, process, random};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::process::{Child, ChildStdin};
use tokio_util::sync::CancellationToken;

use super::api::Endpoint;
use super::caller::PROFILE_ENV;
use super::harness::{MACHINE_SCOPE, Runtime, profile_label, server_terminal};
use super::view::LINK_KIND;
use super::{Known, doing};
use crate::server::{
    self, Adopted, EnsureOps, Instance, Lease, Probe, Spec, Stopping, Subprocess, SubprocessTimes,
    TailBuffer, Waited, acquire_lease_on,
};

const SERVER_AGENT: &str = "opencode-server";
/// serverStartLimit in Go: a tripwire, as an installed 2.5.1 server wrote its address in under a second.
pub(super) const START_LIMIT: Duration = Duration::from_secs(30);
pub(super) const CALL_LIMIT: Duration = Duration::from_secs(5);
/// serverWarmLimit in Go: a tripwire, as a cold 2.5.1 server listed its configured providers within 1.7 s of its address
/// in 2 runs.
const WARM_LIMIT: Duration = Duration::from_secs(5);
/// serverWarmSettle in Go: the configured providers came 0.4 to 0.7 s after the built-in ones in 2 runs of 2.5.1.
const WARM_SETTLE: Duration = Duration::from_secs(1);
const WARM_POLL: Duration = Duration::from_millis(100);

const LAUNCH_SCRIPT: &str = r#"
umask 077
OPENCODE_SERVER_PASSWORD="$(cat "$1")"
export OPENCODE_SERVER_PASSWORD
address=$2
shift 2
exec "$@" > "$address"
"#;

macro_rules! observer {
    ($($name:literal),*) => {
        &[$(($name, include_bytes!(concat!("../../../../internal/harness/internal/opencode/observer/", $name)))),*]
    };
}
const OBSERVER: &[(&str, &[u8])] = observer!("server.js", "tui.js");

const SERVE: [&str; 6] = ["serve", "--stdio", "--hostname", "127.0.0.1", "--port", "0"];

const DIED: &str = "server exited";
const REPLACED: &str = "server replaced";

pub(super) fn died() -> CtxError {
    CtxError::Cause(DIED.into())
}

pub(super) fn replaced() -> CtxError {
    CtxError::Cause(REPLACED.into())
}

/// Where the server of a profile answers, while it does.
#[derive(Default)]
pub(super) struct ServerState(Mutex<Reached>);

#[derive(Default)]
struct Reached {
    at: Option<Endpoint>,
    /// Fires once the server has listed the models of every provider.
    warmed: Option<CancellationToken>,
}

pub(super) type ProfileServer = Arc<Instance<ServerState>>;

impl ServerState {
    pub fn endpoint(&self) -> Option<Endpoint> {
        self.0.lock().at.clone()
    }

    fn answers_at(&self, at: &Endpoint) -> bool {
        let reached = self.0.lock();
        let now = reached.at.as_ref();
        now.is_some_and(|now| now.url == at.url && now.password == at.password)
    }
}

pub(super) fn set(server: &ProfileServer, at: Endpoint) {
    let (binary, config) = (at.binary.clone(), at.config.clone());
    server.state.0.lock().at = Some(at);
    server.update_applied(|spec| {
        spec.binary = binary;
        spec.config_hash = config;
    });
}

pub(super) fn serves_generation(server: &ProfileServer, generation: u64, at: &Endpoint) -> bool {
    server.is_generation(generation) && server.state.answers_at(at)
}

pub(super) fn clear(server: &ProfileServer, cause: CtxError) {
    *server.state.0.lock() = Reached::default();
    server.clear(cause);
}

/// An endpoint that no other server may take the place of until the lease ends.
pub(super) struct Held {
    pub at: Endpoint,
    pub lease: Lease<Runtime>,
}

from_json! {
    struct Address {
        url: String,
    }
}

fn read(fs: &Fs, path: &str) -> Result<Vec<u8>, PathError> {
    fs.read(path)
        .map_err(|err| PathError::new("open", path, err))
}

fn write(fs: &Fs, path: &str, content: &str) -> Result<(), PathError> {
    fs.write(path, content, 0o600)
        .map_err(|err| PathError::new("open", path, err))
}

fn rename(fs: &Fs, from: &str, to: &str) -> Result<(), PathError> {
    fs.rename(from, to)
        .map_err(|err| PathError::new("rename", &format!("{from} {to}"), err))
}

/// Writes the file beside its place first, so that nobody reads half of it.
pub(super) fn write_whole(fs: &Fs, path: &str, content: &str) -> Result<(), PathError> {
    let staging = format!("{path}.new");
    write(fs, &staging, content)?;
    rename(fs, &staging, path)
}

fn new_password() -> String {
    URL_SAFE_NO_PAD.encode(random::bytes(32))
}

fn read_endpoint(fs: &Fs, dir: &str) -> Result<Endpoint, Error> {
    let password = read(fs, &join(&[dir, "password"]))?;
    let data = read(fs, &join(&[dir, "address.json"]))?;
    let binary = match read(fs, &join(&[dir, "binary"])) {
        Err(err) if err.err.kind() != ErrorKind::NotFound => return Err(err.into()),
        binary => binary.unwrap_or_default(),
    };
    let config = join(&[dir, "config"]);
    let config = server::read_config_hash(fs, &config)
        .map_err(|err| PathError::new("open", &config, err))?;
    let url = url_of(&data).ok_or_else(|| {
        let written = golang::tolerant_text(&data);
        let written = golang::quote(written.trim());
        format!("read the server's address: {written}")
    })?;
    Ok(Endpoint {
        url,
        password: golang::tolerant_text(&password).trim().into(),
        binary: golang::tolerant_text(&binary).into_owned(),
        config,
    })
}

/// The address in what the server wrote, once it is whole.
pub(super) fn url_of(written: &[u8]) -> Option<String> {
    let address: Address = gojson::read(written)?;
    Some(address.url).filter(|url| !url.is_empty())
}

fn exists(fs: &Fs, path: &str) -> Result<bool, PathError> {
    match fs.metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(PathError::new("stat", path, err)),
    }
}

/// The user's environment, by name.
#[derive(Default)]
pub(super) struct UserEnv(HashMap<String, String>);

impl UserEnv {
    pub fn of(entries: &[String]) -> UserEnv {
        let entries = entries.iter().filter_map(|entry| entry.split_once('='));
        UserEnv(
            entries
                .map(|(name, value)| (name.into(), value.into()))
                .collect(),
        )
    }

    fn get(&self, name: &str) -> &str {
        self.0.get(name).map_or("", String::as_str)
    }

    fn or(&self, name: &str, otherwise: &[&str]) -> String {
        match self.get(name) {
            "" => join(otherwise),
            set => set.into(),
        }
    }

    fn data(&self) -> String {
        self.or("XDG_DATA_HOME", &[self.get("HOME"), ".local", "share"])
    }

    fn state(&self) -> String {
        self.or("XDG_STATE_HOME", &[self.get("HOME"), ".local", "state"])
    }

    /// What a view runs with, so that it shares no state with the user's own OpenCode.
    pub fn view_dirs(&self, profile_dir: &str) -> Vec<String> {
        let mise = self.or("MISE_STATE_DIR", &[&self.state(), "mise"]);
        vec![
            format!("XDG_STATE_HOME={}", join(&[profile_dir, "state"])),
            format!("MISE_STATE_DIR={mise}"),
        ]
    }

    fn bootstrap(&self, staging: &str) -> Vec<String> {
        let mise = self.or("MISE_DATA_DIR", &[&self.data(), "mise"]);
        let aqua = self.or("AQUA_ROOT_DIR", &[&self.data(), "aquaproj-aqua"]);
        vec![
            format!("XDG_DATA_HOME={}", join(&[staging, "data"])),
            format!("MISE_DATA_DIR={mise}"),
            format!("AQUA_ROOT_DIR={aqua}"),
            format!("OPENCODE_DB={}", join(&[staging, "opencode.db"])),
            format!("OPENCODE_SERVER_PASSWORD={}", new_password()),
        ]
    }
}

/// Go's map: OpenCode's configuration as attn writes it, with its names in order.
pub(super) fn config_content(observer: &str, servers: Option<BTreeMap<String, Value>>) -> String {
    let mut config = BTreeMap::from([("plugins", json!([observer]))]);
    if let Some(servers) = servers {
        config.insert("mcp", json!({ "servers": servers }));
    }
    golang::json(&config).unwrap_or_default()
}

/// OpenCode's first start in an empty folder, which makes its database.
struct Bootstrap {
    address: String,
    input: Option<ChildStdin>,
    refusal: TailBuffer,
}

impl Bootstrap {
    fn last_words(&self) -> String {
        server::last_line(&self.refusal.text()).into()
    }
}

impl Subprocess for Bootstrap {
    fn started(&mut self, process: &mut Child) {
        self.input = process.stdin.take();
    }

    async fn poll(&mut self, _ctx: &CancelCtx) -> Result<(), Option<Error>> {
        let address = self.address.clone();
        let printed = files::run(move |fs| read(fs, &address)).await;
        match printed {
            Ok(printed) if printed.ends_with(b"\n") => Ok(()),
            Ok(_) => Err(None),
            Err(err) => Err(Some(err.into())),
        }
    }

    fn stop(&mut self) -> bool {
        self.input = None;
        true
    }

    fn exited(&mut self, waited: &str) -> Error {
        let said = self.last_words();
        format!("OpenCode exited before it opened its database ({waited}): {said}").into()
    }

    fn timed_out(&mut self, last: Error) -> Error {
        let limit = duration_string(START_LIMIT);
        doing(format!("OpenCode did not open its database within {limit}"))(last)
    }

    fn stop_failed(&mut self, waited: &str) -> Result<(), Error> {
        let said = self.last_words();
        Err(format!("OpenCode did not close its database cleanly ({waited}): {said}").into())
    }

    fn stop_timed_out(&mut self, _late: Option<CtxError>) -> Result<(), Error> {
        let limit = duration_string(START_LIMIT);
        Err(format!("OpenCode did not exit within {limit} after attn closed its input").into())
    }
}

/// Brings up the server of a profile for one caller.
struct BringUp<'a> {
    r: &'a Arc<Runtime>,
    ctx: &'a CancelCtx,
    server: ProfileServer,
    binary: String,
    user: &'a str,
    resolved: &'a mut Option<Endpoint>,
}

impl Waited for BringUp<'_> {
    async fn probe(&mut self) -> Probe {
        let at = match self.r.read_endpoint(&self.server.profile).await {
            Ok(at) => at,
            Err(err) => return Probe::Waiting(Some(err)),
        };
        if let Err(err) = verify(self.ctx, &at).await {
            return Probe::Waiting(Some(err));
        }
        self.r.connected(&self.server, at.clone());
        self.r.sweep(self.ctx, &self.server.profile, &at).await;
        *self.resolved = Some(at);
        Probe::Ready
    }

    async fn exited(&mut self, _last: Option<Error>) -> Error {
        let profile = profile_label(&self.server.profile);
        format!("the OpenCode server of profile {profile} exited before answering; run `opencode serve --stdio` yourself to see why").into()
    }

    async fn timed_out(&mut self, last: Option<Error>) -> Error {
        let profile = profile_label(&self.server.profile);
        let limit = duration_string(START_LIMIT);
        let late =
            format!("the OpenCode server of profile {profile} did not answer within {limit}");
        match last {
            Some(last) => doing(late)(last),
            None => late.into(),
        }
    }
}

impl EnsureOps<Runtime> for BringUp<'_> {
    async fn adopt(&mut self, ctx: &CancelCtx, _running: bool) -> Result<Adopted, Error> {
        let (r, server, binary) = (self.r, &self.server, &self.binary);
        let Some(mut at) = r.live(ctx, server).await? else {
            return Ok(Adopted::Restart);
        };
        if at.binary.is_empty() {
            at.binary = binary.clone();
            set(server, at.clone());
        }
        let config = server::digest(&r.server_env(&server.profile).await);
        if at.binary != *binary || at.config != config {
            let (profile, runs) = (profile_label(&server.profile), &at.binary);
            if !r.used_besides(server, self.user).await {
                r.logf(&format!("replacing the server of profile {profile}, which runs {runs}, with {binary} and attn's current configuration"));
                clear(server, replaced());
                return Ok(Adopted::Restart);
            }
            r.logf(&format!("the server of profile {profile} keeps {runs} and its configuration until no other session uses it; {binary} waits"));
        }
        *self.resolved = Some(at);
        Ok(Adopted::Ready)
    }

    async fn start(&mut self, ctx: &CancelCtx) -> Result<(), Error> {
        self.r.start(ctx, &self.server, &self.binary).await
    }

    fn probe_failed(&mut self) {
        server::idle_soon(self.r, &self.server.profile);
    }
}

async fn verify(ctx: &CancelCtx, at: &Endpoint) -> Result<(), Error> {
    let (ctx, _limit) = ctx.with_timeout(CALL_LIMIT);
    at.verify(&ctx).await
}

impl Runtime {
    pub fn server(&self, profile: &str) -> ProfileServer {
        server::instance(self, profile)
    }

    pub fn dir(&self) -> String {
        join(&[self.host.data_dir(), "opencode"])
    }

    pub fn profile_dir(&self, profile: &str) -> String {
        join(&[&self.dir(), &server::profile_key(profile)])
    }

    fn observer_dir(&self) -> String {
        join(&[&self.dir(), "observer"])
    }

    async fn running(&self, ctx: &CancelCtx, terminal: &str) -> bool {
        server::running(self, ctx, terminal).await
    }

    pub fn connected(self: &Arc<Self>, server: &ProfileServer, at: Endpoint) {
        let applied = Spec {
            binary: at.binary.clone(),
            config_hash: at.config.clone(),
            ..Spec::default()
        };
        let key = server::Server::refusal_key(&**self, &applied);
        *server.state.0.lock() = Reached {
            at: Some(at.clone()),
            warmed: None,
        };
        if server.profile == MACHINE_SCOPE {
            server.connect(replaced(), applied);
            server.clear_refusal(&key);
            return;
        }
        let life = self.host.life();
        let (generation, ctx) = server.advance(life.ctx(), replaced(), applied);
        server.clear_refusal(&key);
        let following = self.clone().follow(ctx, server.clone(), at, generation);
        if !life.go("opencodeServerEvents", following) {
            server.cancel_generation(CtxError::Cause(Known::Stopping.to_string()));
        }
    }

    pub async fn desired_spec(&self, profile: &str) -> Option<Spec> {
        let binary = self.binary("").await.ok()?;
        Some(Spec {
            binary,
            config_hash: server::digest(&self.server_env(profile).await),
            ..Spec::default()
        })
    }

    pub async fn swap_drifted(&self, server: &ProfileServer, desired: &Spec) -> Result<(), Error> {
        let (ctx, _limit) = CancelCtx::background().with_timeout(CALL_LIMIT);
        if self.running(&ctx, server.terminal.as_str()).await {
            self.close_views_of(&server.profile).await;
            let terminals = self.host.terminals();
            terminals.remove(&ctx, server.terminal.as_str()).await?;
            let (profile, binary) = (profile_label(&server.profile), &desired.binary);
            clear(server, replaced());
            server.clear_requested();
            self.logf(&format!("stopped the drifted server of profile {profile} once quiet; the next session starts {binary} with attn's current configuration"));
            return Ok(());
        }
        clear(server, replaced());
        server.clear_requested();
        Ok(())
    }

    pub async fn stop_idle_server(
        &self,
        ctx: &CancelCtx,
        server: &ProfileServer,
    ) -> Result<(), Error> {
        self.close_views_of(&server.profile).await;
        self.host
            .terminals()
            .remove(ctx, server.terminal.as_str())
            .await?;
        clear(server, replaced());
        self.logf(&format!(
            "stopped the server of profile {}; nothing uses it",
            profile_label(&server.profile)
        ));
        Ok(())
    }

    async fn close_views_of(&self, profile: &str) {
        for terminal in self.views_of(profile) {
            self.close_view(terminal.as_str()).await;
        }
    }

    pub async fn ensure(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        configured: &str,
        user: &str,
    ) -> Result<Endpoint, Error> {
        let (at, _) = self.bring_up(ctx, profile, configured, user, false).await?;
        Ok(at)
    }

    pub async fn ensure_held(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
    ) -> Result<Held, Error> {
        let (at, lease) = self.bring_up(ctx, profile, "", "", true).await?;
        let lease = lease.expect("a lease was asked for");
        Ok(Held { at, lease })
    }

    async fn bring_up(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        configured: &str,
        user: &str,
        lease: bool,
    ) -> Result<(Endpoint, Option<Lease<Runtime>>), Error> {
        if !self.serves(profile).await {
            return Err(Known::Off.into());
        }
        if profile.is_empty() {
            return Err(Known::NoProfile.into());
        }
        let binary = self.binary(configured).await?;
        let mut resolved = None;
        let ops = |server| BringUp {
            r: self,
            ctx,
            server,
            binary,
            user,
            resolved: &mut resolved,
        };
        let ensured = server::ensure(self, ctx, profile, lease, ops).await?;
        let at = resolved.expect("a server that answers has an endpoint");
        Ok((at, ensured.lease))
    }

    /// The server of the profile, brought up if it does not run.
    pub async fn reach_held(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
    ) -> Result<Held, Error> {
        if profile.is_empty() {
            return Err(Known::NoProfile.into());
        }
        match self.held_if_running(ctx, profile).await {
            Some(held) => Ok(held),
            None => self.ensure_held(ctx, profile).await,
        }
    }

    pub async fn held_if_running(self: &Arc<Self>, ctx: &CancelCtx, profile: &str) -> Option<Held> {
        let server = self.server(profile);
        let _ensuring = server.ensuring.lock().await;
        let at = server.state.endpoint()?;
        if !self.running(ctx, server.terminal.as_str()).await {
            return None;
        }
        let lease = acquire_lease_on(self, &server).await;
        Some(Held { at, lease })
    }

    async fn reload_server(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        server: &ProfileServer,
    ) -> Result<(), Error> {
        let held = {
            let _ensuring = server.ensuring.lock().await;
            let Some(at) = self.live(ctx, server).await? else {
                return Ok(());
            };
            let lease = acquire_lease_on(self, server).await;
            Held { at, lease }
        };
        let reloaded = {
            let (ctx, _limit) = ctx.with_timeout(CALL_LIMIT);
            held.at.reload(&ctx).await
        };
        if reloaded.is_ok() {
            let mut reached = server.state.0.lock();
            if reached.at.as_ref() == Some(&held.at) {
                reached.warmed = None;
            }
        }
        drop(held.lease);
        reloaded
    }

    pub async fn reload_models(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
    ) -> Result<(), Error> {
        if !profile.is_empty() {
            return self.reload_server(ctx, &self.server(profile)).await;
        }
        for server in self.sup.all() {
            if server.profile == MACHINE_SCOPE {
                continue;
            }
            if let Err(err) = self.reload_server(ctx, &server).await {
                self.logf(&format!(
                    "reload configuration of profile {}'s server: {err}",
                    profile_label(&server.profile)
                ));
            }
        }
        Ok(())
    }

    /// Where the server answers, taking up one that an earlier daemon started.
    async fn live(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        server: &ProfileServer,
    ) -> Result<Option<Endpoint>, Error> {
        let (profile, terminal) = (&server.profile, server.terminal.as_str());
        if !self.running(ctx, terminal).await {
            return Ok(None);
        }
        if let Some(at) = server.state.endpoint() {
            return Ok(Some(at));
        }
        let at = match self.read_endpoint(profile).await {
            Ok(at) => at,
            Err(err) => {
                let profile = profile_label(profile);
                self.logf(&format!("the server of profile {profile} in terminal {terminal} left no address ({err}); starting another"));
                return Ok(None);
            }
        };
        verify(ctx, &at).await.map_err(doing(format!(
            "the OpenCode server of profile {} does not answer",
            profile_label(profile)
        )))?;
        self.host.terminals().adopt(ctx, terminal).await;
        self.connected(server, at.clone());
        self.sweep(ctx, profile, &at).await;
        Ok(Some(at))
    }

    pub async fn used_besides(&self, server: &ProfileServer, user: &str) -> bool {
        if server.has_leases() {
            return true;
        }
        for session in self.host.sessions().list().await {
            if session.id.as_str() != user && self.runs_here(&session, &server.profile).await {
                return true;
            }
        }
        false
    }

    async fn read_endpoint(&self, profile: &str) -> Result<Endpoint, Error> {
        let dir = self.profile_dir(profile);
        files::run(move |fs| read_endpoint(fs, &dir)).await
    }

    async fn start(
        &self,
        ctx: &CancelCtx,
        server: &ProfileServer,
        binary: &str,
    ) -> Result<(), Error> {
        let (profile, terminal) = (&server.profile, server.terminal.as_str());
        let label = profile_label(profile);
        let terminals = self.host.terminals();
        let removed = terminals.remove(ctx, terminal).await;
        removed.map_err(doing("clear the previous OpenCode server"))?;
        let dir = self.profile_dir(profile);
        let folders = [self.dir(), dir.clone(), join(&[&dir, "state"])];
        let made = files::run(move |fs| {
            let mut folders = folders.iter();
            folders.try_for_each(|dir| unixsock::ensure_private_dir(fs, dir))
        });
        made.await?;
        let ready = self.bootstrap(ctx, &dir, binary).await;
        ready.map_err(doing(format!(
            "prepare the OpenCode database of profile {label}"
        )))?;
        self.write_observer().await?;
        self.forget_address(&dir, binary).await?;
        let env = self.server_env(profile).await;
        let config = join(&[&dir, "config"]);
        let hash = server::digest(&env);
        let kept = files::run(move |fs| {
            server::write_config_hash(fs, &config, &hash)
                .map_err(|err| PathError::new("open", &config, err))
        });
        kept.await?;
        let spec = TerminalSpec {
            id: server.terminal.clone(),
            agent: SERVER_AGENT.into(),
            label: "OpenCode server".into(),
            executable: binary.into(),
            argv: launch_argv(&dir, binary),
            env,
            dir,
        };
        let started = terminals.start(ctx, spec).await;
        started.map_err(doing("start the OpenCode server"))?;
        self.logf(&format!(
            "started the server of profile {label} in terminal {terminal}"
        ));
        Ok(())
    }

    /// Takes away the address of the server before, and gives the next one a password.
    async fn forget_address(&self, dir: &str, binary: &str) -> Result<(), PathError> {
        let (dir, binary) = (dir.to_string(), binary.to_string());
        let forgotten = files::run(move |fs| {
            let address = join(&[&dir, "address.json"]);
            match fs.remove_file(&address) {
                Err(err) if err.kind() != ErrorKind::NotFound => {
                    return Err(PathError::new("remove", &address, err));
                }
                _ => {}
            }
            write(fs, &join(&[&dir, "password"]), &new_password())?;
            write(fs, &join(&[&dir, "binary"]), &binary)
        });
        forgotten.await
    }

    pub async fn server_env(&self, profile: &str) -> Vec<String> {
        let database = join(&[&self.profile_dir(profile), "opencode.db"]);
        let mut env = vec![format!("OPENCODE_DB={database}")];
        let mut servers = None;
        if profile != MACHINE_SCOPE {
            servers = Some(self.mcp_servers(profile).await);
            env.push(format!("{PROFILE_ENV}={profile}"));
        }
        let content = config_content(&self.observer_dir(), servers);
        env.push(format!("OPENCODE_CONFIG_CONTENT={content}"));
        env
    }

    async fn user_env(&self) -> UserEnv {
        let mut entries = environ();
        entries.extend(self.host.login_env().await);
        UserEnv::of(&entries)
    }

    pub async fn view_dirs(&self, profile: &str) -> Vec<String> {
        self.user_env().await.view_dirs(&self.profile_dir(profile))
    }

    /// Has OpenCode make its database, where there is none yet.
    pub async fn bootstrap(&self, ctx: &CancelCtx, dir: &str, binary: &str) -> Result<(), Error> {
        let database = join(&[dir, "opencode.db"]);
        let staging = join(&[dir, "bootstrap"]);
        let fresh = {
            let (database, staging) = (database.clone(), staging.clone());
            files::run(move |fs| -> Result<bool, Error> {
                if exists(fs, &database)? {
                    return Ok(false);
                }
                remove_all(fs, &staging)?;
                unixsock::ensure_private_dir(fs, &staging)?;
                Ok(true)
            })
        };
        if !fresh.await? {
            return Ok(());
        }
        let made = self.bootstrap_in(ctx, &staging, &database, binary).await;
        let _ = files::run(move |fs| remove_all(fs, &staging)).await;
        made
    }

    async fn bootstrap_in(
        &self,
        ctx: &CancelCtx,
        staging: &str,
        database: &str,
        binary: &str,
    ) -> Result<(), Error> {
        let address = join(&[staging, "address.json"]);
        let output = {
            let address = address.clone();
            files::run(move |fs| {
                use std::os::unix::fs::OpenOptionsExt;
                let mut how = std::fs::OpenOptions::new();
                how.create(true).write(true).truncate(true).mode(0o600);
                fs.open(&how, &address)
                    .map_err(|err| PathError::new("open", &address, err))
            })
        };
        let output = output.await?;
        let overlay = self.user_env().await.bootstrap(staging);
        let env = launchenv::merge_environment(&user_env(&*self.host).await, &overlay);
        let mut command = process::command(binary);
        command
            .args(SERVE)
            .current_dir(staging)
            .env_clear()
            .envs(env.iter().filter_map(|entry| entry.split_once('=')))
            .stdin(Stdio::piped())
            .stdout(Stdio::from(output))
            .stderr(Stdio::piped());
        let mut program = Bootstrap {
            address,
            input: None,
            refusal: TailBuffer::new(0),
        };
        let refusal = program.refusal.clone();
        let times = SubprocessTimes {
            start: START_LIMIT,
            stop: None,
        };
        let ran = server::run_subprocess(
            ctx,
            &*self.host,
            "opencodeBootstrapWait",
            command,
            &refusal,
            times,
            &mut program,
        );
        ran.await.map_err(|err| match err.is::<Stopping>() {
            true => Known::Stopping.into(),
            false => err,
        })?;
        let (made, database) = (join(&[staging, "opencode.db"]), database.to_string());
        files::run(move |fs| -> Result<(), Error> {
            fs.metadata(&made).map_err(|err| {
                let err = PathError::new("stat", &made, err).into();
                doing("OpenCode exited without creating its database")(err)
            })?;
            for suffix in ["-wal", "-shm", ""] {
                let (from, to) = (format!("{made}{suffix}"), format!("{database}{suffix}"));
                match rename(fs, &from, &to) {
                    Err(err) if suffix.is_empty() || err.err.kind() != ErrorKind::NotFound => {
                        return Err(err.into());
                    }
                    _ => {}
                }
            }
            Ok(())
        })
        .await
    }

    async fn sweep(&self, ctx: &CancelCtx, profile: &str, at: &Endpoint) {
        let (ctx, _limit) = ctx.with_timeout(CALL_LIMIT);
        if let Err(err) = super::oneshot::sweep_calls(&ctx, at).await {
            let profile = profile_label(profile);
            self.logf(&format!("could not delete the model calls a stopped daemon left on the server of profile {profile}: {err}"));
        }
    }

    /// Waits until the server lists the models of every provider, once for each time that it starts.
    pub async fn warm(&self, ctx: &CancelCtx, server: &ProfileServer, at: &Endpoint) {
        let warmed = {
            let mut reached = server.state.0.lock();
            if reached.at.as_ref() != Some(at) {
                return;
            }
            match &reached.warmed {
                Some(warmed) => Err(warmed.clone()),
                None => Ok(reached.warmed.insert(CancellationToken::new()).clone()),
            }
        };
        let _warmed = match warmed {
            Ok(mine) => mine.drop_guard(),
            Err(others) => {
                let _ = ctx.wait(others.cancelled()).await;
                return;
            }
        };
        let (ctx, _limit) = ctx.with_timeout(WARM_LIMIT);
        let (mut listed, mut since) = (0, attn_rt::realtime::now());
        while ctx.err().is_none() {
            let Ok(models) = at.models(&ctx).await else {
                return;
            };
            if models.len() != listed {
                (listed, since) = (models.len(), attn_rt::realtime::now());
            } else if listed > 0 && since.elapsed() >= WARM_SETTLE {
                return;
            }
            let _ = ctx.wait(attn_rt::realtime::io_sleep(WARM_POLL)).await;
        }
    }

    pub async fn write_observer(&self) -> Result<(), Error> {
        let dir = self.observer_dir();
        let written = files::run(move |fs| {
            unixsock::ensure_private_dir(fs, &dir)?;
            embedfiles::install(fs, &dir, OBSERVER, 0o600)
        });
        let written = written.await.map_err(Error::from);
        written.map_err(doing("write attn's OpenCode view observer"))
    }

    pub async fn serves(&self, profile: &str) -> bool {
        self.enabled().await || self.has_session(profile).await
    }

    pub async fn has_session(&self, profile: &str) -> bool {
        for session in self.host.sessions().list().await {
            if self.runs_here(&session, profile).await {
                return true;
            }
        }
        false
    }

    /// Whether the session's conversation lives in this machine's server of the profile.
    pub async fn runs_here(&self, session: &Session, profile: &str) -> bool {
        session.profile_id.as_str() == profile
            && self.launched(session.id.as_str()).await
            && !self.host.sessions().remote(session.id.as_str()).await
    }

    pub async fn launched(&self, session: &str) -> bool {
        use attn_harness::harness::{Kind, Lifetime};
        let known = self.host.sessions().lifetime(session).await;
        known.is_some_and(|(agent, kind, lifetime)| {
            agent == super::harness::ID && kind == Kind::Terminal && lifetime == Lifetime::InServer
        })
    }

    pub async fn server_exited(self: &Arc<Self>, server: &ProfileServer) -> Option<server::After> {
        let answered = server.state.endpoint().is_some();
        clear(server, died());
        if !answered || self.host.life().ended() {
            return None;
        }
        let views = self.views_of(&server.profile);
        if views.is_empty() {
            return None;
        }
        let (r, profile) = (self.clone(), server.profile.clone());
        Some(Box::pin(async move {
            r.logf(&format!(
                "the server of profile {} exited; relaunching its {} terminals on a new one",
                profile_label(&profile),
                views.len()
            ));
            r.relaunch(views);
        }))
    }

    /// The daemon came back and the profile's server had gone: tells the sessions that were in a turn and that no terminal
    /// shows. A relaunch tells the others.
    pub async fn server_missing(&self, ctx: &CancelCtx, profile: &str) {
        let sessions = self.host.sessions();
        let live = self.host.terminals().live(ctx).await;
        let views = self.host.records().terminal_views(LINK_KIND).await;
        let views = views.unwrap_or_default().into_iter();
        let shown: Vec<SessionID> = views
            .filter(|view| view.profile == profile && live.contains(&view.terminal))
            .filter_map(|view| sessions.showing(view.terminal.as_str()))
            .collect();
        for session in sessions.list().await {
            if !self.runs_here(&session, profile).await
                || !super::events::in_turn(&session.state)
                || shown.contains(&session.id)
            {
                continue;
            }
            let now = self.host.clock().wall();
            let from = Reporter::Session(session.id);
            let events = self.host.events();
            events.turn(&from, now, super::events::cut_short()).await;
            let ended = TurnEvent {
                turn: Turn::Ended,
                status: true,
                inferred: true,
                ..TurnEvent::default()
            };
            events.turn(&from, now, ended).await;
        }
    }

    pub async fn relaunch_orphans(self: &Arc<Self>, ctx: &CancelCtx) {
        for (profile, views) in self.views_by_profile() {
            if self.running(ctx, server_terminal(&profile).as_str()).await {
                continue;
            }
            let (label, count) = (profile_label(&profile), views.len());
            self.logf(&format!("the server of profile {label} exited while attn was down; relaunching its {count} terminals"));
            self.relaunch(views);
        }
    }

    fn relaunch(self: &Arc<Self>, terminals: Vec<TerminalID>) {
        let r = self.clone();
        self.host.life().go("opencodeServerLost", async move {
            let reason = "OpenCode's server exited";
            server::reload_terminals(&*r.host, "opencode", &terminals, reason).await;
        });
    }
}

fn launch_argv(dir: &str, binary: &str) -> Vec<String> {
    let (password, address) = (join(&[dir, "password"]), join(&[dir, "address.json"]));
    let script = ["/bin/sh", "-c", LAUNCH_SCRIPT, "attn-opencode-server"];
    let script = script.into_iter().chain([&password[..], &address, binary]);
    script.chain(SERVE).map(String::from).collect()
}

/// Go's os.RemoveAll: what is not there is removed.
fn remove_all(fs: &Fs, dir: &str) -> Result<(), PathError> {
    match fs.remove_dir_all(dir) {
        Err(err) if err.kind() != ErrorKind::NotFound => Err(PathError::new("unlinkat", dir, err)),
        _ => Ok(()),
    }
}
