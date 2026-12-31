use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use attn_harness::Error;
use attn_harness::harness::{Exited, Host};
use attn_rt::golang::duration_string;
use attn_rt::golang::text::os_error;
use attn_rt::{BoxFuture, CancelCtx, Clock, pausepoint};
use parking_lot::Mutex;
use tokio::sync::oneshot;

use super::instance::{Asked, Claim, Drain, Instance, Next, RestartState, Spec};
use super::{not_found, terminal_id};

const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(25);
const DEFAULT_STOP_GRACE: Duration = Duration::from_secs(5);
const EXIT_LIMIT: Duration = Duration::from_secs(2);

/// A harness that runs a server for each profile. The functions of this module start, share, replace and stop it.
///
/// `Instance::ensuring` is held while `stop_idle`, `swap` and `on_exit` run, so none of them may take it.
pub trait Server: Sized + Send + Sync + 'static {
    type State: Send + Sync + 'static;
    /// What `prepare_swap` hands to `swap`.
    type Prepared: Send + 'static;

    fn supervisor(&self) -> &Supervisor<Self::State>;

    fn state(&self, profile: &str, terminal: &str) -> Self::State;

    /// What the server of the profile should run, or None when that cannot be said now.
    fn desired(&self, profile: &str) -> impl Future<Output = Option<Spec>> + Send;

    /// Whether replacing the server now interrupts nobody.
    fn is_quiet(&self, server: &Arc<Instance<Self::State>>) -> impl Future<Output = bool> + Send;

    fn is_needed(&self, server: &Arc<Instance<Self::State>>) -> impl Future<Output = bool> + Send;

    fn should_restart(
        &self,
        _server: &Instance<Self::State>,
        applied: &Spec,
        desired: &Spec,
        restart: &RestartState,
    ) -> bool {
        restart.requested || applied.drifted(desired)
    }

    /// Runs before anything is stopped. An error refuses the swap.
    fn prepare_swap(
        self: &Arc<Self>,
        server: &Arc<Instance<Self::State>>,
        desired: &Spec,
        now: bool,
    ) -> impl Future<Output = Result<Self::Prepared, Error>> + Send;

    fn swap(
        self: &Arc<Self>,
        server: &Arc<Instance<Self::State>>,
        desired: &Spec,
        now: bool,
        prepared: Self::Prepared,
    ) -> impl Future<Output = Swapped> + Send;

    fn stop_idle(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        server: &Arc<Instance<Self::State>>,
    ) -> impl Future<Output = Result<(), Error>> + Send;

    /// What it gives runs once the next start need not wait for it.
    fn on_exit(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        server: &Arc<Instance<Self::State>>,
    ) -> impl Future<Output = Option<After>> + Send;

    /// Names what a refused restart asked for: the refusal holds until something else is desired.
    fn refusal_key(&self, desired: &Spec) -> String {
        let Spec {
            binary,
            version,
            config_hash,
        } = desired;
        format!("{binary}|{version}|{config_hash}")
    }

    fn state_changed(self: &Arc<Self>, _profile: &str) -> impl Future<Output = ()> + Send {
        async {}
    }
}

/// Work that follows once the lock on the server is let go.
pub type After = BoxFuture<()>;

/// How a swap went. One that was put off has no error, because an error refuses the restart.
#[derive(Default)]
pub struct Swapped {
    pub after: Option<After>,
    pub refused: Option<Error>,
}

pub struct Config {
    pub name: &'static str,
    pub terminal_prefix: &'static str,
    pub host: Arc<dyn Host>,
    pub stop_grace: Duration,
    pub start_timeout: Duration,
    /// How long a server that failed to start is not started again. Zero starts it at once.
    pub start_cooldown: Duration,
    pub idle_pause_point: Option<&'static str>,
    pub exit_pause_point: Option<&'static str>,
}

pub struct Supervisor<S> {
    config: Config,
    instances: Mutex<HashMap<String, Arc<Instance<S>>>>,
}

/// Goes on evenly when somebody sets the machine's clock.
fn now() -> Duration {
    Clock::default().monotonic()
}

impl<S> Supervisor<S> {
    pub fn new(config: Config) -> Supervisor<S> {
        Supervisor {
            config,
            instances: Mutex::default(),
        }
    }

    /// The profile's server is not started again until the cooldown has passed.
    pub fn record_start_failure(&self, server: &Instance<S>, failure: &str) {
        server.fail_start(now(), failure);
    }

    fn host(&self) -> &dyn Host {
        &*self.config.host
    }

    fn logf(&self, line: &str) {
        self.host().logf(&format!("{}: {line}", self.config.name));
    }

    /// The server of the profile, if one was ever asked for.
    pub fn get(&self, profile: &str) -> Option<Arc<Instance<S>>> {
        self.instances.lock().get(profile).cloned()
    }

    pub fn by_terminal(&self, terminal: &str) -> Option<Arc<Instance<S>>> {
        let instances = self.instances.lock();
        let mut all = instances.values();
        all.find(|server| server.terminal.as_str() == terminal)
            .cloned()
    }

    pub fn profiles(&self) -> Vec<String> {
        self.instances.lock().keys().cloned().collect()
    }

    pub fn all(&self) -> Vec<Arc<Instance<S>>> {
        self.instances.lock().values().cloned().collect()
    }

    pub fn runs_terminal(&self, terminal: &str) -> bool {
        terminal.starts_with(self.config.terminal_prefix)
    }
}

/// The server of the profile. It may not run yet.
pub fn instance<T: Server>(harness: &T, profile: &str) -> Arc<Instance<T::State>> {
    let supervisor = harness.supervisor();
    let mut instances = supervisor.instances.lock();
    if let Some(server) = instances.get(profile) {
        return server.clone();
    }
    let terminal = terminal_id(supervisor.config.terminal_prefix, profile);
    let state = harness.state(profile, terminal.as_str());
    let server = Arc::new(Instance::new(profile, terminal, state));
    instances.insert(profile.into(), server.clone());
    server
}

pub async fn running<T: Server>(harness: &T, ctx: &CancelCtx, terminal: &str) -> bool {
    let terminals = harness.supervisor().host().terminals();
    if !terminals.live(ctx).await.contains(terminal) {
        return false;
    }
    match terminals.info(ctx, terminal).await {
        Ok(Some(info)) => info.running,
        Ok(None) => true,
        Err(_) => false,
    }
}

/// Keeps a server from being stopped or replaced until it is dropped. The end of the last one stops a server that nobody
/// needs, and begins a swap that waited for it.
#[must_use]
pub struct Lease<T: Server> {
    harness: Arc<T>,
    server: Arc<Instance<T::State>>,
}

impl<T: Server> Drop for Lease<T> {
    fn drop(&mut self) {
        if !self.server.end_lease() {
            return;
        }
        let supervisor = self.harness.supervisor();
        let profile = self.server.profile.clone();
        idle_soon(&self.harness, &profile);
        let name = format!("{}Quiet", supervisor.config.name);
        let harness = self.harness.clone();
        supervisor.host().life().go(&name, async move {
            reconcile_when_quiet(&harness, &profile).await;
        });
    }
}

pub async fn acquire_lease<T: Server>(harness: &Arc<T>, profile: &str) -> Lease<T> {
    acquire_lease_on(harness, &instance(&**harness, profile)).await
}

/// Waits while the server drains.
pub async fn acquire_lease_on<T: Server>(
    harness: &Arc<T>,
    server: &Arc<Instance<T::State>>,
) -> Lease<T> {
    server.begin_lease().await;
    Lease {
        harness: harness.clone(),
        server: server.clone(),
    }
}

pub enum Probe {
    /// Not yet, and why, if that is known.
    Waiting(Option<Error>),
    Ready,
    /// The server answered, and what it answered ends the wait.
    Failed(Error),
}

/// How to tell that a server answers, and what to say when it does not. The last error is None when no probe gave one.
pub trait Waited: Send {
    fn probe(&mut self) -> impl Future<Output = Probe> + Send;

    fn exited(&mut self, last: Option<Error>) -> impl Future<Output = Error> + Send;

    fn timed_out(&mut self, last: Option<Error>) -> impl Future<Output = Error> + Send;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Adopted {
    /// Nothing usable runs.
    Restart,
    NeedsProbe,
    Ready,
}

/// How to bring up one server.
pub trait EnsureOps<T: Server>: Waited {
    fn already_connected(&mut self) -> bool {
        false
    }

    fn adopt(
        &mut self,
        ctx: &CancelCtx,
        running: bool,
    ) -> impl Future<Output = Result<Adopted, Error>> + Send;

    fn start(&mut self, ctx: &CancelCtx) -> impl Future<Output = Result<(), Error>> + Send;

    /// What to say while a server that failed to start is not started again.
    fn cooling_down(&mut self, _elapsed: Duration, failure: String) -> Error {
        failure.into()
    }

    fn probe_failed(&mut self) {}
}

/// A server that answers, with the lease that was asked for.
pub struct Ensured<T: Server> {
    pub server: Arc<Instance<T::State>>,
    pub lease: Option<Lease<T>>,
}

/// Brings up the profile's server unless it answers already. `ops` makes what does it, for that server. One caller does it
/// at a time, and the others find it done.
pub async fn ensure<T: Server, O: EnsureOps<T>>(
    harness: &Arc<T>,
    ctx: &CancelCtx,
    profile: &str,
    lease: bool,
    ops: impl FnOnce(Arc<Instance<T::State>>) -> O,
) -> Result<Ensured<T>, Error> {
    let server = instance(&**harness, profile);
    let mut ops = ops(server.clone());
    let _ensuring = server.ensuring.lock().await;
    if !ops.already_connected() {
        bring_up(harness, ctx, &server, &mut ops).await?;
    }
    let lease = match lease {
        true => Some(acquire_lease_on(harness, &server).await),
        false => None,
    };
    Ok(Ensured {
        server: server.clone(),
        lease,
    })
}

async fn bring_up<T: Server>(
    harness: &Arc<T>,
    ctx: &CancelCtx,
    server: &Arc<Instance<T::State>>,
    ops: &mut impl EnsureOps<T>,
) -> Result<(), Error> {
    let supervisor = harness.supervisor();
    let config = &supervisor.config;
    let is_running = running(&**harness, ctx, server.terminal.as_str()).await;
    let adopted = ops.adopt(ctx, is_running).await?;
    if adopted == Adopted::Ready {
        return Ok(());
    }
    if adopted == Adopted::Restart {
        if let Some((elapsed, failure)) = server.cooled_down(config.start_cooldown, now()) {
            return Err(ops.cooling_down(elapsed, failure));
        }
        ops.start(ctx).await?;
    }
    let answered = poll_ready(
        &**harness,
        ctx,
        server.terminal.as_str(),
        config.start_timeout,
        ops,
    )
    .await;
    let Err(err) = answered else {
        return Ok(());
    };
    let still_running = running(&**harness, ctx, server.terminal.as_str()).await;
    if !still_running && !config.start_cooldown.is_zero() {
        supervisor.record_start_failure(server, &err.to_string());
    }
    ops.probe_failed();
    Err(err)
}

/// Asks again until the server answers, its terminal ends, or the time is up. Zero sets no limit.
pub async fn poll_ready<T: Server>(
    harness: &T,
    ctx: &CancelCtx,
    terminal: &str,
    limit: Duration,
    waited: &mut impl Waited,
) -> Result<(), Error> {
    let deadline = now() + limit;
    loop {
        let last = match waited.probe().await {
            Probe::Ready => return Ok(()),
            Probe::Failed(err) => return Err(err),
            Probe::Waiting(last) => last,
        };
        if let Some(ended) = ctx.err() {
            return Err(ended.into());
        }
        if !limit.is_zero() && now() > deadline {
            return Err(waited.timed_out(last).await);
        }
        if !running(harness, ctx, terminal).await {
            return Err(waited.exited(last).await);
        }
        ctx.wait(attn_rt::realtime::io_sleep(DEFAULT_POLL_INTERVAL))
            .await?;
    }
}

/// The terminal of a server has exited.
pub async fn terminal_exited<T: Server>(harness: &Arc<T>, terminal: &str, exited: Exited) {
    let server = harness.supervisor().by_terminal(terminal);
    let after = match &server {
        Some(server) => {
            server.mark_exited();
            let _ensuring = server.ensuring.lock().await;
            remove_exited(harness, Some(server), terminal, exited).await
        }
        None => remove_exited(harness, None, terminal, exited).await,
    };
    if let Some(after) = after {
        after.await;
    }
}

async fn remove_exited<T: Server>(
    harness: &Arc<T>,
    server: Option<&Arc<Instance<T::State>>>,
    terminal: &str,
    exited: Exited,
) -> Option<After> {
    let supervisor = harness.supervisor();
    let (ctx, _limit) = CancelCtx::background().with_timeout(EXIT_LIMIT);
    if running(&**harness, &ctx, terminal).await {
        return None;
    }
    let terminals = supervisor.host().terminals();
    if let Err(err) = terminals.remove_exited(&ctx, terminal, exited).await {
        supervisor.logf(&format!(
            "remove the exited server terminal {terminal}: {err}"
        ));
    }
    let after = match server {
        Some(server) => harness.on_exit(&ctx, server).await,
        None => None,
    };
    if let Some(point) = supervisor.config.exit_pause_point {
        pausepoint::at(point).await;
    }
    after
}

/// Stops the profile's server in a task of its own, if nobody needs it by then.
pub fn idle_soon<T: Server>(harness: &Arc<T>, profile: &str) {
    if profile.is_empty() {
        return;
    }
    let supervisor = harness.supervisor();
    let name = format!("{}Idle", supervisor.config.name);
    let (harness, profile) = (harness.clone(), profile.to_string());
    supervisor.host().life().go(&name, async move {
        release_if_idle(&harness, &profile).await;
    });
}

pub async fn release_if_idle<T: Server>(harness: &Arc<T>, profile: &str) {
    let supervisor = harness.supervisor();
    let Some(server) = supervisor.get(profile) else {
        return;
    };
    let _ensuring = server.ensuring.lock().await;
    if harness.is_needed(&server).await {
        return;
    }
    stop_if_idle(harness, &server).await;
    if let Some(point) = supervisor.config.idle_pause_point {
        pausepoint::at(point).await;
    }
}

async fn stop_if_idle<T: Server>(harness: &Arc<T>, server: &Arc<Instance<T::State>>) {
    let supervisor = harness.supervisor();
    let Some(_draining) = server.begin_idle_drain() else {
        return;
    };
    if harness.is_needed(server).await {
        return;
    }
    let grace = match supervisor.config.stop_grace {
        Duration::ZERO => DEFAULT_STOP_GRACE,
        grace => grace,
    };
    let (ctx, _limit) = CancelCtx::background().with_timeout(grace);
    if !running(&**harness, &ctx, server.terminal.as_str()).await {
        return;
    }
    if let Err(err) = harness.stop_idle(&ctx, server).await {
        supervisor.logf(&format!(
            "stop the server of profile {}: {err}",
            server.profile
        ));
    }
}

/// Asks the server's process to end, and kills it after the grace or when attn stops. A grace of zero is the
/// configuration's.
pub async fn stop_process<T: Server>(
    harness: &T,
    server: &Arc<Instance<T::State>>,
    grace: Duration,
) {
    let supervisor = harness.supervisor();
    let host = supervisor.host();
    let grace = match grace {
        Duration::ZERO => supervisor.config.stop_grace,
        grace => grace,
    };
    let exited = server.exit_signal();
    let ctx = CancelCtx::background();
    let profile = &server.profile;
    let pid = match host.terminals().info(&ctx, server.terminal.as_str()).await {
        Ok(None) => {
            supervisor.logf(&format!(
                "the PTY backend reports no process ids; killing the server of profile {profile}"
            ));
            return kill_process(harness, &ctx, server).await;
        }
        Err(err) if !not_found(&err) => {
            supervisor.logf(&format!(
                "reading the process of the server of profile {profile}: {err}; killing it"
            ));
            return kill_process(harness, &ctx, server).await;
        }
        Ok(Some(info)) if info.running && info.pid > 0 => info.pid,
        Ok(Some(_)) | Err(_) => return,
    };
    // SAFETY: it takes two numbers.
    if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::ESRCH) {
            supervisor.logf(&format!(
                "signalling the server of profile {profile} (pid {pid}): {}",
                os_error(&err)
            ));
        }
    }
    tokio::select! {
        biased;
        () = exited.cancelled() => return,
        () = attn_rt::realtime::io_sleep(grace) => supervisor.logf(&format!(
            "the server of profile {profile} still ran {} after SIGTERM; killing it",
            duration_string(grace)
        )),
        () = host.life().done().cancelled() => supervisor.logf(&format!(
            "attn is stopping while the server of profile {profile} drains; killing it"
        )),
    }
    kill_process(harness, &ctx, server).await;
}

pub async fn kill_process<T: Server>(
    harness: &T,
    ctx: &CancelCtx,
    server: &Arc<Instance<T::State>>,
) {
    let supervisor = harness.supervisor();
    let terminals = supervisor.host().terminals();
    let killed = terminals
        .kill(ctx, server.terminal.as_str(), libc::SIGKILL)
        .await;
    if let Err(err) = killed
        && !not_found(&err)
    {
        supervisor.logf(&format!(
            "killing the server of profile {}: {err}",
            server.profile
        ));
    }
}

fn should_restart<T: Server>(
    harness: &T,
    server: &Instance<T::State>,
    applied: &Spec,
    desired: &Spec,
    restart: &RestartState,
) -> bool {
    let refused = !restart.refusal.is_empty() && restart.refused_on == harness.refusal_key(desired);
    !restart.swapping && !refused && harness.should_restart(server, applied, desired, restart)
}

/// Whether the profile's server waits to be replaced.
pub async fn drift_pending<T: Server>(harness: &T, profile: &str) -> bool {
    let Some(server) = harness.supervisor().get(profile) else {
        return false;
    };
    let Some(desired) = harness.desired(profile).await else {
        return false;
    };
    let seen = server.look();
    seen.connected && should_restart(harness, &server, &seen.applied, &desired, &seen.restart)
}

/// Begins to replace the profile's server when it runs something else than it should and nobody would notice.
pub async fn reconcile_when_quiet<T: Server>(harness: &Arc<T>, profile: &str) {
    let Some(server) = harness.supervisor().get(profile) else {
        return;
    };
    loop {
        let seen = server.look();
        if !seen.replaceable() || !harness.is_quiet(&server).await {
            return;
        }
        let Some(desired) = harness.desired(profile).await else {
            return;
        };
        if !should_restart(&**harness, &server, &seen.applied, &desired, &seen.restart) {
            return;
        }
        match server.claim_swap(&seen) {
            Claim::Claimed => return begin_swap(harness, &server, desired, false).await,
            Claim::NotNow => return,
            Claim::Changed => {}
        }
    }
}

pub async fn reconcile_all_when_quiet<T: Server>(harness: &Arc<T>) {
    for profile in harness.supervisor().profiles() {
        reconcile_when_quiet(harness, &profile).await;
    }
}

/// Replaces the profile's server at once, or when that interrupts nobody. False when there is none to replace.
pub async fn request_restart<T: Server>(harness: &Arc<T>, profile: &str, now: bool) -> bool {
    let Some(server) = harness.supervisor().get(profile) else {
        return false;
    };
    let Some(desired) = harness.desired(profile).await else {
        return false;
    };
    match server.ask_restart(now) {
        None => return false,
        Some(Asked::Now) => begin_swap(harness, &server, desired, true).await,
        Some(Asked::AfterThisSwap) => harness.state_changed(profile).await,
        Some(Asked::WhenQuiet) => {
            harness.state_changed(profile).await;
            reconcile_when_quiet(harness, profile).await;
        }
    }
    true
}

/// The swap is marked as under way. Dropped, it goes on.
async fn begin_swap<T: Server>(
    harness: &Arc<T>,
    server: &Arc<Instance<T::State>>,
    desired: Spec,
    now: bool,
) {
    let supervisor = harness.supervisor();
    let name = format!("{}Restart", supervisor.config.name);
    let (tell, told) = oneshot::channel();
    let swap = run_swap(harness.clone(), server.clone(), desired, now, tell);
    if !supervisor.host().life().go(&name, swap) {
        server.abandon_swap();
    }
    let _ = told.await;
}

fn run_swap<T: Server>(
    harness: Arc<T>,
    server: Arc<Instance<T::State>>,
    desired: Spec,
    now: bool,
    tell: oneshot::Sender<()>,
) -> BoxFuture<()> {
    Box::pin(async move {
        harness.state_changed(&server.profile).await;
        let _ = tell.send(());
        let deferred = swap(&harness, &server, &desired, now).await;
        finish_swap(&harness, &server, &desired, deferred).await;
    })
}

/// Says whether the swap was given up because the server is in use.
async fn swap<T: Server>(
    harness: &Arc<T>,
    server: &Arc<Instance<T::State>>,
    desired: &Spec,
    now: bool,
) -> bool {
    let refuse =
        |err: Error| server.record_refusal(&harness.refusal_key(desired), &err.to_string());
    let prepared = match harness.prepare_swap(server, desired, now).await {
        Ok(prepared) => prepared,
        Err(err) => {
            refuse(err);
            return false;
        }
    };
    let swapped = {
        let _ensuring = server.ensuring.lock().await;
        let draining = match drain(harness, server, desired, now).await {
            Ok(draining) => draining,
            Err(deferred) => return deferred,
        };
        if !now && !harness.is_quiet(server).await {
            return true;
        }
        let swapped = harness.swap(server, desired, now, prepared).await;
        drop(draining);
        swapped
    };
    if let Some(after) = swapped.after {
        after.await;
    }
    if let Some(err) = swapped.refused {
        refuse(err);
    }
    false
}

/// Keeps new leases out for a swap, or says whether the server is in use.
async fn drain<'a, T: Server>(
    harness: &Arc<T>,
    server: &'a Arc<Instance<T::State>>,
    desired: &Spec,
    now: bool,
) -> Result<super::instance::Draining<'a, T::State>, bool> {
    loop {
        if !now && !harness.is_quiet(server).await {
            return Err(true);
        }
        let seen = server.look();
        if !seen.connected {
            return Err(false);
        }
        if !now && seen.leased {
            return Err(true);
        }
        let asked = RestartState {
            swapping: false,
            ..seen.restart.clone()
        };
        if !now && !should_restart(&**harness, server, &seen.applied, desired, &asked) {
            return Err(false);
        }
        match server.begin_swap_drain(now, &seen.applied, &seen.restart) {
            Drain::Acquired(draining) => return Ok(draining),
            Drain::Leased => return Err(true),
            Drain::Disconnected => return Err(false),
            Drain::Changed => {}
        }
    }
}

async fn finish_swap<T: Server>(
    harness: &Arc<T>,
    server: &Arc<Instance<T::State>>,
    desired: &Spec,
    deferred: bool,
) {
    let next = server.end_swap(deferred);
    let profile = &server.profile;
    harness.state_changed(profile).await;
    match next {
        Next::Force => match harness.desired(profile).await {
            Some(next) => begin_swap(harness, server, next, true).await,
            None => server.unmark_swap(),
        },
        Next::Recheck => reconcile_when_quiet(harness, profile).await,
        Next::Nothing => {
            let next = harness.desired(profile).await;
            if next.is_some_and(|next| next != *desired) {
                reconcile_when_quiet(harness, profile).await;
            }
        }
    }
}
