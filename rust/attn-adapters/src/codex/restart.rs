//! When the app-server of a profile is replaced, and what that does to who uses it.

use std::sync::Arc;
use std::time::Duration;

use attn_foundation::launchenv::merge_environment;
use attn_harness::Error;
use attn_harness::harness::{SessionID, TerminalID, environ};
use attn_network::codexshared::{CallError, Client, ClientInfo};
use attn_protocol::{SharedCodexBlocker, SharedCodexBlockerReason};
use attn_rt::golang::duration_string;
use attn_rt::golang::filepath::join;
use attn_rt::{CancelCtx, CtxError, process};
use serde_json::json;
use std::process::Stdio;

use super::hidden::{ThreadStatus, running_turn};
use super::shared::{
    CLIENT_NAME, CodexProxy, CodexServer, CodexShared, Link, Loaded, SERVER_CALL_LIMIT,
    SERVER_START_LIMIT, STOPPING, ServerSeen, call, read_thread, remove_socket,
};
use crate::release::released;
use crate::server::{
    self, After, Instance, RestartState, Server, Spec, Stopping, Subprocess, SubprocessTimes,
    Supervisor, Swapped, TailBuffer, last_line, profile_key, reload_terminal, run_subprocess,
};

pub const RESTART_GRACE: Duration = Duration::from_secs(60);
const RELEASE_GRACE: Duration = Duration::from_secs(5);
pub const START_COOLDOWN: Duration = Duration::from_secs(10);
const REFUSAL_LIMIT: usize = 4096;
const AGENT_ENV: [&str; 3] = ["ATTN_TERMINAL_ID=", "ATTN_SESSION_ID=", "ATTN_AGENT="];

fn urgency(reason: &SharedCodexBlockerReason) -> u8 {
    match reason {
        SharedCodexBlockerReason::Question => 0,
        SharedCodexBlockerReason::Approval => 1,
        SharedCodexBlockerReason::Starting => 2,
        SharedCodexBlockerReason::Turn => 3,
        SharedCodexBlockerReason::Unrecognized(_) => 4,
    }
}

/// A terminal whose Codex shows no conversation yet.
pub struct Starting {
    pub terminal: TerminalID,
    /// Empty when the terminal shows none.
    pub session: SessionID,
}

impl ThreadStatus {
    /// Why the conversation holds up a restart, if it does.
    fn blocks(&self) -> Option<SharedCodexBlockerReason> {
        if !self.active() {
            return None;
        }
        Some(if self.flagged("waitingOnApproval") {
            SharedCodexBlockerReason::Approval
        } else if self.flagged("waitingOnUserInput") {
            SharedCodexBlockerReason::Question
        } else {
            SharedCodexBlockerReason::Turn
        })
    }
}

impl ServerSeen {
    fn blocking(&self) -> Vec<(String, SharedCodexBlockerReason)> {
        let held = self.held.iter();
        held.filter_map(|(id, status)| Some((id.clone(), status.blocks()?)))
            .collect()
    }
}

pub fn restart_owed(applied: &Spec, desired: &Spec, restart: &RestartState) -> bool {
    let newer = released(&desired.version) && desired.version != applied.version;
    let (wanted, used) = (&desired.config_hash, &applied.config_hash);
    let configured = !wanted.is_empty() && !used.is_empty() && wanted != used;
    restart.requested || newer || configured
}

impl Server for CodexShared {
    type State = CodexServer;
    /// The Codex to start.
    type Prepared = String;

    fn supervisor(&self) -> &Supervisor<CodexServer> {
        &self.servers
    }

    fn state(&self, profile: &str, _terminal: &str) -> CodexServer {
        let socket = format!("{}.sock", profile_key(profile));
        CodexServer {
            socket: join(&[&self.dir(), &socket]),
            seen: Default::default(),
            events: Default::default(),
        }
    }

    async fn desired(&self, profile: &str) -> Option<Spec> {
        Some(self.desired_spec(profile).await)
    }

    async fn is_quiet(&self, link: &Link) -> bool {
        self.waiting_on(link).await.1
    }

    async fn is_needed(&self, link: &Link) -> bool {
        self.needed(&link.profile).await
    }

    fn should_restart(
        &self,
        link: &Instance<CodexServer>,
        applied: &Spec,
        desired: &Spec,
        restart: &RestartState,
    ) -> bool {
        link.state.client().is_some()
            && !applied.version.is_empty()
            && !restart.swapping
            && restart_owed(applied, desired, restart)
    }

    async fn prepare_swap(
        self: &Arc<Self>,
        link: &Link,
        desired: &Spec,
        _now: bool,
    ) -> Result<String, Error> {
        let binary = self.binary("").await;
        let named = binary.as_ref().map_or("", |binary| &binary[..]).to_string();
        let checked = async {
            let binary = binary?;
            let terminals = self.host.terminals();
            terminals.require_startable(self.host.life().ctx()).await?;
            let version = self.preflight(link, &binary).await?;
            if released(&desired.version) && version != desired.version {
                let installed = &desired.version;
                return Err(
                    format!("it starts as Codex {version}, not the installed {installed}").into(),
                );
            }
            Ok(binary)
        };
        let checked: Result<String, Error> = checked.await;
        checked.inspect_err(|err| {
            self.logf(&format!(
                "the app-server of profile {} keeps running {}: {} at {named} refused to start: {err}",
                link.profile,
                link.applied().version,
                desired.version,
            ));
        })
    }

    async fn swap(
        self: &Arc<Self>,
        link: &Link,
        _desired: &Spec,
        now: bool,
        binary: String,
    ) -> Swapped {
        let profile = &link.profile;
        let Some(client) = link.state.client() else {
            self.logf(&format!("the app-server of profile {profile} went away before its restart; the next connection starts the installed Codex"));
            link.clear_requested();
            return Swapped::default();
        };
        let starting = self.starting_views(profile);
        self.drop_views(profile, &starting);
        let ctx = self.host.life().ctx();
        if now {
            self.interrupt_waiting(ctx, link, &client).await;
            link.set_force_at(self.host.clock().wall() + RESTART_GRACE);
            self.versions_changed(&[profile]).await;
        } else if let Some(busy) = self.busy(ctx, link, &client).await {
            self.logf(&format!(
                "the restart of the app-server of profile {profile} waits: {busy}"
            ));
            return Swapped::default();
        }
        let previous = link.applied().version;
        self.stop(link, RESTART_GRACE).await;
        if ctx.err().is_some() {
            return Swapped::default();
        }
        let started = async {
            self.start_server(ctx, link, &binary).await?;
            self.connect(ctx, link).await
        };
        let started = started.await;
        link.clear_requested();
        let shared = self.clone();
        let after: After = Box::pin(async move { shared.relaunch_starting(starting).await });
        let refused = match started {
            Ok(()) => {
                let version = link.applied().version;
                self.logf(&format!(
                    "restarted the app-server of profile {profile} from {previous} on {version}"
                ));
                None
            }
            Err(err) => {
                self.logf(&format!(
                    "restarting the app-server of profile {profile} on {binary}: {err}"
                ));
                self.servers.record_start_failure(link, &err.to_string());
                Some(err)
            }
        };
        Swapped {
            after: Some(after),
            refused,
        }
    }

    async fn stop_idle(self: &Arc<Self>, _ctx: &CancelCtx, link: &Link) -> Result<(), Error> {
        self.stop(link, RELEASE_GRACE).await;
        self.logf(&format!(
            "stopped the app-server of profile {}; nothing uses it",
            link.profile
        ));
        Ok(())
    }

    async fn on_exit(self: &Arc<Self>, _ctx: &CancelCtx, link: &Link) -> Option<After> {
        self.logf(&format!(
            "the app-server of profile {} exited; the next connection starts it again",
            link.profile
        ));
        self.forget(link).await;
        None
    }

    fn refusal_key(&self, desired: &Spec) -> String {
        format!("{}|{}", desired.version, desired.config_hash)
    }

    async fn state_changed(self: &Arc<Self>, profile: &str) {
        self.versions_changed(&[profile]).await;
    }
}

impl CodexShared {
    pub(super) async fn desired_spec(&self, profile: &str) -> Spec {
        let version = self.known.lock().installed.clone();
        Spec {
            version,
            config_hash: self.config_hash(profile).await,
            ..Spec::default()
        }
    }

    async fn forget(self: &Arc<Self>, link: &Link) {
        let (gone, client) = {
            let mut seen = link.state.seen.lock();
            (seen.hold(Vec::new()), seen.control.take())
        };
        link.clear(CtxError::Canceled);
        if let Some(client) = client {
            client.close();
        }
        self.lose(link, gone);
        self.server_gone(&link.profile).await;
        self.versions_changed(&[&link.profile]).await;
    }

    async fn stop(self: &Arc<Self>, link: &Link, grace: Duration) {
        server::stop_process(&**self, link, grace).await;
        self.forget(link).await;
    }

    async fn relaunch_starting(&self, starting: Vec<Starting>) {
        const WHY: &str = "restarting shared Codex";
        for Starting { terminal, session } in starting {
            if reload_terminal(
                &*self.host,
                "shared Codex",
                terminal.as_str(),
                session.as_str(),
                WHY,
            )
            .await
            {
                self.logf(&format!("relaunched terminal {terminal}, whose Codex showed no conversation when its app-server restarted"));
            }
        }
    }

    /// The sessions that a restart would interrupt, each with the reason that matters most, and whether there is none.
    pub(super) async fn waiting_on(&self, link: &Link) -> (Vec<SharedCodexBlocker>, bool) {
        let (blocking, parents) = {
            let seen = link.state.seen.lock();
            (seen.blocking(), seen.parents.clone())
        };
        let starting = self.starting_views(&link.profile);
        let quiet = blocking.is_empty() && starting.is_empty();
        let mut blockers = Vec::new();
        for (conversation, reason) in blocking {
            let mut shown_by = Some(&conversation);
            for _ in 0..8 {
                let Some(conversation) = shown_by else { break };
                let session = self.holder(&link.profile, conversation).await;
                if !session.is_empty() {
                    blockers.push((session, reason));
                    break;
                }
                shown_by = parents.get(conversation);
            }
        }
        let sessions = starting.into_iter().map(|starting| starting.session);
        let shown = sessions.filter(|session| !session.is_empty());
        blockers.extend(shown.map(|session| (session, SharedCodexBlockerReason::Starting)));
        blockers.sort_by(|(a, why), (b, other)| {
            a.cmp(b).then_with(|| urgency(why).cmp(&urgency(other)))
        });
        blockers.dedup_by(|(a, _), (b, _)| a == b);
        let blockers = blockers
            .into_iter()
            .map(|(session_id, reason)| SharedCodexBlocker { session_id, reason });
        (blockers.collect(), quiet)
    }

    pub(super) async fn blockers_changed(self: &Arc<Self>, link: &Link) {
        let restart = link.restart();
        let profile = &link.profile;
        if restart.swapping || restart.requested || server::drift_pending(&**self, profile).await {
            self.versions_changed(&[profile]).await;
        }
        server::reconcile_when_quiet(self, profile).await;
    }

    pub(super) fn views_changed(self: &Arc<Self>, profile: &str) {
        if let Some(link) = self.servers.get(profile) {
            let (shared, changed) = (self.clone(), link.clone());
            link.state.events.run(&*self.host, async move {
                shared.blockers_changed(&changed).await;
            });
        }
    }

    fn starting_views(&self, profile: &str) -> Vec<Starting> {
        let mut terminals: Vec<TerminalID> = {
            let known = self.known.lock();
            let views = known.views.values();
            views
                .filter(|view| view.profile == profile && view.seen.lock().is_starting())
                .map(|view| view.terminal.clone())
                .collect()
        };
        terminals.sort();
        let sessions = self.host.sessions();
        let starting = terminals.into_iter().map(|terminal| Starting {
            session: sessions.showing(terminal.as_str()).unwrap_or_default(),
            terminal,
        });
        starting.collect()
    }

    fn drop_views(&self, profile: &str, keep: &[Starting]) {
        let dropped: Vec<Arc<CodexProxy>> = {
            let known = self.known.lock();
            let kept = |terminal: &TerminalID| keep.iter().any(|kept| kept.terminal == *terminal);
            let views = known.views.values();
            views
                .filter(|view| view.profile == profile && !kept(&view.terminal))
                .flat_map(|view| view.seen.lock().proxies.clone())
                .collect()
        };
        for proxy in dropped {
            proxy.drop_connection();
        }
    }

    /// Asks the server itself whether a conversation runs a turn. Answers what keeps it from a restart.
    async fn busy(&self, ctx: &CancelCtx, link: &Link, client: &Client) -> Option<String> {
        let (ctx, _limit) = ctx.with_timeout(SERVER_CALL_LIMIT);
        let loaded = async {
            let loaded = client.call(&ctx, "thread/loaded/list", &json!({})).await?;
            Ok::<_, CallError>(loaded.read_object::<Loaded>()?.data)
        };
        let loaded = match loaded.await {
            Ok(loaded) => loaded,
            Err(err) => return Some(format!("listing its conversations: {err}")),
        };
        for conversation in loaded {
            let status = match read_thread(&ctx, client, &conversation).await {
                Ok(thread) => thread.status,
                Err(err) => return Some(format!("reading conversation {conversation}: {err}")),
            };
            let active = status.active();
            if let Some(held) = link.state.seen.lock().held.get_mut(&conversation) {
                *held = status;
            }
            if active {
                return Some(format!("conversation {conversation} runs a turn"));
            }
        }
        None
    }

    async fn interrupt_waiting(&self, ctx: &CancelCtx, link: &Link, client: &Client) {
        let blocking = link.state.seen.lock().blocking();
        for (conversation, _) in blocking
            .into_iter()
            .filter(|(_, why)| *why != SharedCodexBlockerReason::Turn)
        {
            let (ctx, _limit) = ctx.with_timeout(SERVER_CALL_LIMIT);
            let interrupted = async {
                if let Some(turn) = running_turn(&ctx, client, &conversation).await? {
                    let params = json!({"threadId": conversation, "turnId": turn});
                    call(&ctx, client, "turn/interrupt", &params).await?;
                }
                Ok::<_, CallError>(())
            };
            if let Err(err) = interrupted.await {
                self.logf(&format!("stopping the turn of conversation {conversation}, which waits on an answer nobody can give during the restart: {err}"));
            }
        }
    }

    /// Starts the Codex beside the running one, and answers its version once it answers.
    async fn preflight(&self, link: &Link, binary: &str) -> Result<String, Error> {
        self.ensure_dir().await?;
        let socket = format!("{}-preflight.sock", profile_key(&link.profile));
        let socket = join(&[&self.dir(), &socket]);
        remove_socket(&socket).await?;
        let started = self.start_preflight(link, binary, &socket).await;
        let _ = remove_socket(&socket).await;
        started
    }

    async fn start_preflight(
        &self,
        link: &Link,
        binary: &str,
        socket: &str,
    ) -> Result<String, Error> {
        let env = merge_environment(&environ(), &self.host.login_env().await);
        let env = merge_environment(&env, &AGENT_ENV.map(String::from));
        let env = merge_environment(&env, &self.host.spawn_routing_env());
        let mut command = process::command(binary);
        command
            .args(self.server_args(&link.profile, socket).await)
            .current_dir(self.dir())
            .env_clear()
            .envs(env.iter().filter_map(|entry| entry.split_once('=')))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let refusal = TailBuffer::new(REFUSAL_LIMIT);
        let mut preflight = Preflight {
            shared: self,
            socket,
            refusal: refusal.clone(),
            version: String::new(),
        };
        let times = SubprocessTimes {
            start: SERVER_START_LIMIT,
            stop: Some(RELEASE_GRACE),
        };
        let ran = run_subprocess(
            self.host.life().ctx(),
            &*self.host,
            "codexPreflightWait",
            command,
            &refusal,
            times,
            &mut preflight,
        );
        match ran.await {
            Ok(()) => Ok(preflight.version),
            Err(err) if err.is::<Stopping>() => Err(STOPPING.into()),
            Err(err) => Err(err),
        }
    }

    pub async fn request_restart(self: &Arc<Self>, profile: &str, now: bool) -> Result<(), Error> {
        let none = || {
            format!(
                "no shared Codex app-server runs in profile {profile}; the next shared Codex terminal starts one on the installed Codex"
            )
        };
        if self.connected_client(profile).is_none() {
            return Err(none().into());
        }
        self.refresh_installed().await;
        match server::request_restart(self, profile, now).await {
            true => Ok(()),
            false => Err(none().into()),
        }
    }
}

struct Preflight<'a> {
    shared: &'a CodexShared,
    socket: &'a str,
    refusal: TailBuffer,
    version: String,
}

impl Subprocess for Preflight<'_> {
    async fn poll(&mut self, ctx: &CancelCtx) -> Result<(), Option<Error>> {
        let (ctx, _limit) = ctx.with_timeout(SERVER_CALL_LIMIT);
        let info = ClientInfo {
            name: CLIENT_NAME.into(),
            version: "1".into(),
        };
        let life = self.shared.host.life();
        let client = Client::connect(&ctx, life, self.socket, &info, None).await;
        let client = client.map_err(|err| Some(err.into()))?;
        self.version = client.server_version().into();
        client.close();
        Ok(())
    }

    fn exited(&mut self, waited: &str) -> Error {
        match last_line(&self.refusal.text()) {
            "" => format!("it exited before answering: {waited}").into(),
            line => line.into(),
        }
    }

    fn timed_out(&mut self, last: Error) -> Error {
        let limit = duration_string(SERVER_START_LIMIT);
        format!("it did not answer within {limit}: {last}").into()
    }
}
