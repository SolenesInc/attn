//! What a home knows of each outpost now: the dial that keeps its bridge, how that goes, and an install that runs there.

mod dialing;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use attn_links::bridge::{self, Conn, Error, NotDialed, Pin, RECONNECT_INTERVAL, Refusal, State};
use attn_links::outpostssh;
use attn_protocol::{OutpostNotebook, OutpostUpdate, SessionID};
use attn_rt::{CancelCtx, CancelGuard};
use attn_store::Machine;
use parking_lot::{Mutex, MutexGuard};
use tokio::sync::{Notify, mpsc, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::bridge_session::BridgeSession;
use crate::daemon::{Features, Step};
use crate::documents::Shown;

pub const PHASE_CONNECTING: &str = "connecting";
pub const PHASE_DONE: &str = "done";
pub const PHASE_FAILED: &str = "failed";
pub const PHASE_RESTARTING: &str = "restarting";

pub const REACHABLE: &str = "reachable";
pub const REACH_CONNECTING: &str = "connecting";
pub const UNREACHABLE: &str = "unreachable";

// Go's own receipt: six doublings of the reconnect interval, 2 s to 128 s, keep the retries of an unreachable outpost
// rare. A repair resets the delay at once.
const MAX_RETRY_DELAY: Duration = Duration::from_secs(128);

pub fn register(f: &mut Features) {
    f.step(Step::ConfigureOutposts, |d, _| async move {
        d.configure_outposts().await;
        Ok(())
    });
}

/// How long the dial of an outpost waits before it tries again.
pub struct RetryDelay(Duration);

impl Default for RetryDelay {
    fn default() -> RetryDelay {
        RetryDelay(RECONNECT_INTERVAL)
    }
}

impl RetryDelay {
    /// The wait after one more failure, which is `floor` or longer.
    pub fn next(&mut self, floor: Duration) -> Duration {
        let delay = floor.max(self.0);
        self.0 = (delay * 2).min(MAX_RETRY_DELAY);
        delay
    }
}

/// The ssh that failed, wherever in the error it is.
pub fn ssh_failure(err: &Error) -> Option<&outpostssh::Failure> {
    if let Some(refusal) = err.refusal() {
        let under = refusal.err.as_deref()?;
        if let Some(under) = under.downcast_ref::<Error>() {
            return ssh_failure(under);
        }
        return under.downcast_ref::<outpostssh::Error>()?.failure();
    }
    let ssh = err.connection::<outpostssh::Error>();
    ssh.map_or_else(|| err.connection(), outpostssh::Error::failure)
}

/// An error of ssh among the errors of a bridge.
pub fn of_ssh(err: outpostssh::Error) -> Error {
    if let Some(refusal) = err.refusal() {
        return refusal.clone().into();
    }
    match err.ended() {
        Some(ended) => ended.clone().into(),
        None => std::io::Error::other(err).into(),
    }
}

/// Whether a person can mend it by connecting once in a terminal.
pub fn connectable(err: Option<&Error>) -> bool {
    err.and_then(ssh_failure)
        .is_some_and(outpostssh::Failure::connectable)
}

/// What a failed dial means for the state that the outpost is shown in.
pub struct Failed {
    pub state: State,
    pub floor: Duration,
    pub build: String,
}

impl Failed {
    pub fn of(err: &Error) -> Failed {
        let refused = err.refusal();
        let (state, floor) = match refused.is_some() || connectable(Some(err)) {
            true => (State::Refused, bridge::REFUSED_RETRY_INTERVAL),
            false => (State::Lost, Duration::ZERO),
        };
        let build = refused.map_or_else(String::new, |refusal| match &refusal.peer {
            Some(peer) => peer.build.to_string(),
            None => match refusal.reason.as_str() {
                "install" => "nothing installed".into(),
                "build" => "older build".into(),
                _ => String::new(),
            },
        });
        Failed {
            state,
            floor,
            build,
        }
    }
}

#[derive(Clone)]
pub struct DialView {
    pub state: State,
    pub since: String,
    pub build: String,
    pub host_missing: bool,
    pub last_error: Option<Error>,
    pub last_error_at: String,
    pub connectable: bool,
    pub notebook: Option<OutpostNotebook>,
    pub platform: String,
    pub session: Option<Arc<BridgeSession>>,
    pub command: Option<SessionID>,
}

/// The work that keeps the bridge to one outpost.
pub struct Dial {
    pub ctx: CancelCtx,
    cancel: CancelGuard,
    done: CancellationToken,
    /// Tells how the terminal in which a person connects ended.
    command_exit: mpsc::Sender<i32>,
    view: Mutex<DialView>,
}

impl Dial {
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// Says that the dial has ended when it is dropped.
    pub fn running(self: &Arc<Self>) -> Running {
        Running(self.clone())
    }

    pub async fn ended(&self) {
        self.done.cancelled().await;
    }

    pub fn view(&self) -> DialView {
        self.view.lock().clone()
    }
}

pub struct Running(Arc<Dial>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.cancel();
        self.0.done.cancel();
    }
}

/// The bridge that is in use, and what a client is told about the outpost.
pub fn reach(home: bool, dial: Option<&DialView>) -> (Option<Arc<BridgeSession>>, &'static str) {
    let Some(view) = dial.filter(|_| home) else {
        return (None, UNREACHABLE);
    };
    if matches!(view.state, State::Lost | State::Refused) {
        return (None, UNREACHABLE);
    }
    match &view.session {
        Some(session) if session.active() => (Some(session.clone()), REACHABLE),
        None if view.state == State::Connecting => (None, REACH_CONNECTING),
        _ => (None, UNREACHABLE),
    }
}

/// One install on an outpost, or its first pairing.
pub struct Push {
    pub ctx: CancelCtx,
    cancel: Cancels,
    done: CancellationToken,
    started: Instant,
    view: Mutex<PushView>,
}

enum Cancels {
    Install(CancelGuard),
    /// A first pairing is a part of its dial, so the two end together.
    Pairing(Arc<Dial>),
}

#[derive(Clone)]
struct PushView {
    id: String,
    state: OutpostUpdate,
    running: bool,
    install_failed: bool,
}

impl Push {
    pub fn cancel(&self) {
        match &self.cancel {
            Cancels::Install(cancel) => cancel.cancel(),
            Cancels::Pairing(dial) => dial.cancel(),
        }
    }

    pub async fn ended(&self) {
        self.done.cancelled().await;
    }

    pub fn mark_ended(&self) {
        self.done.cancel();
    }

    pub fn install_failed(&self) {
        self.view.lock().install_failed = true;
    }

    pub fn took(&self) -> Duration {
        self.started.elapsed()
    }
}

/// What a machine that dialed this home came with.
pub struct Arrival {
    pub dialed: Result<Conn, Error>,
    pub seen: Option<Pin>,
    /// Cancelled once the bridge is the one in use, which lets the peer's channels in.
    pub recorded: CancellationToken,
}

impl Arrival {
    pub fn of(dialed: Result<(Conn, Pin), Box<NotDialed>>, recorded: CancellationToken) -> Arrival {
        let (dialed, seen) = match dialed {
            Ok((conn, pin)) => (Ok(conn), Some(pin)),
            Err(failed) => (Err(failed.err), failed.seen),
        };
        Arrival {
            dialed,
            seen,
            recorded,
        }
    }

    pub async fn close(self) {
        if let Ok(conn) = self.dialed {
            conn.close().await;
        }
    }
}

/// The newest arrival of one machine that its dial has not taken.
#[derive(Default)]
pub struct Arrivals {
    newest: Mutex<Option<Arrival>>,
    came: Notify,
}

impl Arrivals {
    /// Gives back the one that it replaces, for the caller to close.
    #[must_use]
    pub fn put(&self, arrival: Arrival) -> Option<Arrival> {
        let replaced = self.newest.lock().replace(arrival);
        self.came.notify_one();
        replaced
    }

    pub async fn next(&self) -> Arrival {
        loop {
            let newest = self.newest.lock().take();
            match newest {
                Some(arrival) => return arrival,
                None => self.came.notified().await,
            }
        }
    }

    pub fn take(&self) -> Option<Arrival> {
        self.newest.lock().take()
    }
}

#[derive(Default)]
struct Known {
    dials: HashMap<String, Arc<Dial>>,
    pushes: HashMap<String, Arc<Push>>,
    arrivals: HashMap<String, Arc<Arrivals>>,
}

/// What one report about a bridge changed, for the caller to tell of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Updated {
    pub changed: bool,
    pub connected: bool,
}

pub struct Outposts {
    /// One change of the list of outposts at a time, from its first read to its last write.
    pub actions: tokio::sync::Mutex<()>,
    /// Held from the read of an outpost's unfinished connection terminals until its dial waits for them, and while the
    /// end of one looks for that dial. Without it an end between the two is lost, and the dial waits for good.
    pub commands: tokio::sync::Mutex<()>,
    known: Mutex<Known>,
    changed: watch::Sender<()>,
}

impl Default for Outposts {
    fn default() -> Outposts {
        Outposts {
            actions: Default::default(),
            commands: Default::default(),
            known: Default::default(),
            changed: watch::Sender::new(()),
        }
    }
}

fn is(current: Option<&Arc<Dial>>, dial: &Arc<Dial>) -> bool {
    current.is_some_and(|current| Arc::ptr_eq(current, dial))
}

impl Outposts {
    /// Hears of each change after this call. Ask before reading what the change is waited for on.
    pub fn changes(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    fn notify(&self, _known: &MutexGuard<'_, Known>) {
        self.changed.send_replace(());
    }

    pub fn dial(&self, id: &str) -> Option<Arc<Dial>> {
        self.known.lock().dials.get(id).cloned()
    }

    pub fn dials(&self) -> Vec<(String, Arc<Dial>)> {
        let known = self.known.lock();
        let dials = known.dials.iter();
        dials.map(|(id, dial)| (id.clone(), dial.clone())).collect()
    }

    /// The outpost at the other end of a bridge that is in use.
    pub fn session_of(&self, conn: &Conn) -> Option<Arc<BridgeSession>> {
        let known = self.known.lock();
        let mut sessions = known.dials.values().filter_map(|dial| {
            let view = dial.view.lock();
            view.session.clone()
        });
        sessions.find(|session| session.conn().is(conn))
    }

    /// Makes the dial of an outpost and puts it in the place of the one before, whose outcome it keeps showing. The
    /// caller holds `commands`. The receiver is there when the dial has to wait for a connection terminal.
    pub fn begin(
        &self,
        parent: &CancelCtx,
        row: &Machine,
        commands: &[SessionID],
        now: String,
    ) -> (Arc<Dial>, Option<mpsc::Receiver<i32>>) {
        let (ctx, cancel) = parent.with_cancel();
        let (command_exit, exits) = mpsc::channel(1);
        let mut view = DialView {
            state: match row.reverse() {
                true => State::Lost,
                false => State::Connecting,
            },
            since: now,
            build: String::new(),
            host_missing: false,
            last_error: None,
            last_error_at: String::new(),
            connectable: false,
            notebook: None,
            platform: row.platform.clone(),
            session: None,
            command: commands.first().cloned(),
        };
        let mut known = self.known.lock();
        if let Some(previous) = known.dials.get(&row.id) {
            let previous = previous.view();
            view.build = previous.build;
            view.last_error = previous.last_error;
            view.last_error_at = previous.last_error_at;
            view.connectable = previous.connectable;
            if !previous.platform.is_empty() {
                view.platform = previous.platform;
            }
            if !commands.is_empty() && previous.state == State::Refused {
                (view.state, view.since) = (previous.state, previous.since);
            }
        }
        let waits = view.command.is_some();
        let dial = Arc::new(Dial {
            ctx,
            cancel,
            done: CancellationToken::new(),
            command_exit,
            view: Mutex::new(view),
        });
        known.dials.insert(row.id.clone(), dial.clone());
        (dial, waits.then_some(exits))
    }

    /// Takes in how the bridge of a dial goes. None when another dial has taken its place.
    pub fn update(
        &self,
        id: &str,
        dial: &Arc<Dial>,
        state: State,
        build: &str,
        err: Option<&Error>,
        now: impl Fn() -> String,
    ) -> Option<Updated> {
        let known = self.known.lock();
        if !is(known.dials.get(id), dial) {
            return None;
        }
        let mut view = dial.view.lock();
        let connectable = connectable(err);
        let mut changed = view.state != state || view.connectable != connectable;
        view.connectable = connectable;
        let connected = changed && state == State::Connected;
        if changed {
            (view.state, view.since) = (state, now());
        }
        if !build.is_empty() && view.build != build {
            view.build = build.into();
            changed = true;
        }
        if state == State::Connected && view.last_error.take().is_some() {
            view.last_error_at.clear();
            changed = true;
        }
        if let Some(err) = err {
            let before = view.last_error.as_ref().map(Error::error_kind);
            if before.unwrap_or_default() != err.error_kind() {
                view.last_error_at = now();
                changed = true;
            }
            view.last_error = Some(err.clone());
        }
        drop(view);
        if changed {
            self.notify(&known);
        }
        Some(Updated { changed, connected })
    }

    /// Makes the bridge the one in use, or none. False when another dial has taken the place of this one.
    pub fn set_session(
        &self,
        id: &str,
        dial: &Arc<Dial>,
        session: Option<Arc<BridgeSession>>,
    ) -> bool {
        let known = self.known.lock();
        if !is(known.dials.get(id), dial) {
            return false;
        }
        let mut view = dial.view.lock();
        if let Some(before) = &view.session
            && !session.as_ref().is_some_and(|now| Arc::ptr_eq(now, before))
        {
            before.cancel();
        }
        if session.is_some() && matches!(view.state, State::Lost | State::Refused) {
            view.state = State::Connecting;
        }
        view.session = session;
        drop(view);
        self.notify(&known);
        true
    }

    /// Whether that changed what is shown of the outpost.
    pub fn set_host_missing(&self, id: &str, missing: bool) -> bool {
        let known = self.known.lock();
        known.dials.get(id).is_some_and(|dial| {
            std::mem::replace(&mut dial.view.lock().host_missing, missing) != missing
        })
    }

    /// Whether the platform is news, and has to be saved.
    pub fn set_platform(&self, id: &str, platform: &str) -> bool {
        let known = self.known.lock();
        known.dials.get(id).is_none_or(|dial| {
            std::mem::replace(&mut dial.view.lock().platform, platform.into()) != platform
        })
    }

    /// Shows how the outpost's copies of the Notebook are.
    pub fn set_notebook(&self, id: &str, now: OutpostNotebook) -> Shown {
        let known = self.known.lock();
        let Some(dial) = known.dials.get(id) else {
            return Shown::Same;
        };
        let shown = {
            let mut view = dial.view.lock();
            let shown = Shown::between(view.notebook.as_ref(), &now);
            view.notebook = Some(now);
            shown
        };
        if shown == Shown::Changed {
            self.notify(&known);
        }
        shown
    }

    pub fn platform(&self, row: &Machine) -> String {
        let shown = self.dial(&row.id).map(|dial| dial.view().platform);
        shown
            .filter(|platform| !platform.is_empty())
            .unwrap_or_else(|| row.platform.clone())
    }

    /// Moves what is known of an outpost to the id that its own machine has.
    pub fn rekey(&self, old: &str, new: &str, dial: &Arc<Dial>) {
        let mut known = self.known.lock();
        if is(known.dials.get(old), dial) {
            known.dials.remove(old);
            known.dials.insert(new.into(), dial.clone());
        }
        if let Some(push) = known.pushes.remove(old) {
            push.view.lock().id = new.into();
            known.pushes.insert(new.into(), push);
        }
        self.notify(&known);
    }

    pub fn forget_dial(&self, id: &str) {
        let mut known = self.known.lock();
        known.dials.remove(id);
        self.notify(&known);
    }

    /// Tells the dial that the terminal in which a person connected has ended. The caller holds `commands`.
    pub fn release_command(&self, session: &SessionID, id: &str, code: i32) {
        let known = self.known.lock();
        let Some(dial) = known.dials.get(id) else {
            return;
        };
        let mut view = dial.view.lock();
        if view.command.as_ref() == Some(session) {
            view.command = None;
            let _ = dial.command_exit.try_send(code);
        }
    }

    /// The install that runs on the outpost. One that has shown its outcome, or nothing yet, shows that it connects
    /// again, and then the bool is true.
    pub fn join_push(&self, id: &str) -> Option<bool> {
        let known = self.known.lock();
        let mut view = known.pushes.get(id)?.view.lock();
        if !view.running {
            return None;
        }
        let shown = view.state.phase.as_str();
        let joined = matches!(shown, "" | PHASE_DONE | PHASE_FAILED);
        if joined {
            view.state = OutpostUpdate {
                phase: PHASE_CONNECTING.into(),
                ..Default::default()
            };
        }
        Some(joined)
    }

    /// Starts an install, unless one runs.
    pub fn begin_push(&self, parent: &CancelCtx, id: &str) -> Option<Arc<Push>> {
        let mut known = self.known.lock();
        if known.push_runs(id) {
            return None;
        }
        let (ctx, cancel) = parent.with_cancel();
        Some(known.new_push(ctx, Cancels::Install(cancel), id, Default::default()))
    }

    /// Starts the first pairing of an outpost, which installs attn there when it has to. Not after an install that
    /// failed: a person starts the next one.
    pub fn begin_add(&self, dial: &Arc<Dial>, id: &str) -> Option<Arc<Push>> {
        let mut known = self.known.lock();
        let before = known.pushes.get(id).map(|push| push.view.lock().clone());
        if before
            .as_ref()
            .is_some_and(|before| before.running || before.install_failed)
        {
            return None;
        }
        let shown = before.map(|before| before.state).unwrap_or_default();
        let cancel = Cancels::Pairing(dial.clone());
        Some(known.new_push(dial.ctx.clone(), cancel, id, shown))
    }

    /// The id of the outpost when that changed what is shown of it.
    pub fn set_push(&self, push: &Arc<Push>, now: OutpostUpdate) -> Option<String> {
        let known = self.known.lock();
        let mut view = push.view.lock();
        let shown = known.pushes.get(&view.id);
        let current = shown.is_some_and(|shown| Arc::ptr_eq(shown, push));
        let outcome = |state: &OutpostUpdate| state.outcome.clone().unwrap_or_default();
        let changed = view.state.phase != now.phase || outcome(&view.state) != outcome(&now);
        view.state = now;
        (current && changed).then(|| view.id.clone())
    }

    pub fn stop_running(&self, push: &Push) {
        push.view.lock().running = false;
    }

    pub fn shown_push(&self, id: &str) -> Option<OutpostUpdate> {
        let push = self.known.lock().pushes.get(id).cloned()?;
        let state = push.view.lock().state.clone();
        (!state.phase.is_empty()).then_some(state)
    }

    /// Cancels the install on one outpost. Its end is for the caller to await.
    pub fn cancel_push(&self, id: &str) -> Option<Arc<Push>> {
        let push = self.known.lock().pushes.remove(id)?;
        push.cancel();
        Some(push)
    }

    pub fn cancel_pushes(&self) -> Vec<Arc<Push>> {
        let pushes = std::mem::take(&mut self.known.lock().pushes);
        pushes.values().for_each(|push| push.cancel());
        pushes.into_values().collect()
    }

    pub fn arrivals(&self, id: &str) -> Arc<Arrivals> {
        let mut known = self.known.lock();
        known.arrivals.entry(id.into()).or_default().clone()
    }

    /// The arrival that nobody took, for the caller to close.
    #[must_use]
    pub fn forget_arrivals(&self, id: &str) -> Option<Arrival> {
        let arrivals = self.known.lock().arrivals.remove(id)?;
        arrivals.take()
    }
}

impl Known {
    fn push_runs(&self, id: &str) -> bool {
        let push = self.pushes.get(id);
        push.is_some_and(|push| push.view.lock().running)
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "it times a copy over the network, to show its progress"
    )]
    fn new_push(
        &mut self,
        ctx: CancelCtx,
        cancel: Cancels,
        id: &str,
        state: OutpostUpdate,
    ) -> Arc<Push> {
        let push = Arc::new(Push {
            ctx,
            cancel,
            done: CancellationToken::new(),
            started: Instant::now(),
            view: Mutex::new(PushView {
                id: id.into(),
                state,
                running: true,
                install_failed: false,
            }),
        });
        self.pushes.insert(id.into(), push.clone());
        push
    }
}

/// Why the outpost cannot have this identity: another outpost of this home has it.
pub fn conflict(
    rows: &[Machine],
    id: &str,
    host_key: &str,
    daemon_id: &str,
    machine_id: &str,
) -> Option<Refusal> {
    let same = |own: &str, asked: &str| !asked.is_empty() && own == asked;
    let row = rows.iter().find(|row| {
        row.id != id
            && (same(&row.host_key, host_key)
                || same(&row.daemon_id, daemon_id)
                || same(&row.id, machine_id))
    })?;
    Some(Refusal::new(
        "duplicate",
        format!(
            "same outpost as {} ({}), daemon {}; remove one of these outpost rows",
            row.name, row.destination, row.daemon_id
        ),
    ))
}

pub fn check_destination(destination: &str) -> Result<(), String> {
    let refused = destination.is_empty()
        || destination.trim() != destination
        || destination.starts_with('-')
        || destination.contains(['\r', '\n', '\0']);
    match refused {
        true => Err("ssh destination must be nonempty, must not start with a dash, and must not contain surrounding whitespace or control characters".into()),
        false => Ok(()),
    }
}
