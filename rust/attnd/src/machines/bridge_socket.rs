//! This machine as an outpost: the bridge to its home, how that goes, and the dial when this machine is the one that calls.

use std::sync::Arc;

use attn_foundation::{config, setting};
use attn_links::bridge::{Conn, Error, Handler, Handlers, Identity};
use attn_rt::{CancelCtx, CancelGuard, CtxError, Lifetime};
use attn_schema::sqlite::hostname;
use parking_lot::Mutex;
use tokio::sync::{Notify, watch};
use tokio_util::sync::CancellationToken;

use super::bridge_session::BridgeSession;
use super::outpost_update::own_build;
use crate::daemon::{Daemon, End};

pub const OFF: &str = "off";
pub const DIALING: &str = "dialing";
pub const BRIDGED: &str = "bridged";
pub const REFUSED: &str = "refused";

/// One run of the socket on which homes come in.
pub struct Listener {
    pub ctx: CancelCtx,
    cancel: CancelGuard,
    done: CancellationToken,
}

impl Listener {
    pub fn new(parent: &CancelCtx) -> Arc<Listener> {
        let (ctx, cancel) = parent.with_cancel();
        Arc::new(Listener {
            ctx,
            cancel,
            done: CancellationToken::new(),
        })
    }

    pub fn end(&self) {
        self.cancel.cancel();
        self.done.cancel();
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub async fn ended(&self) {
        self.done.cancelled().await;
    }
}

/// The work that keeps this machine in touch with a home that cannot dial it.
pub struct HomeDial {
    pub destination: String,
    /// The name under which this machine joins. None once the home knows it.
    joining: Mutex<Option<String>>,
    pub ctx: CancelCtx,
    cancel: CancelGuard,
    done: CancellationToken,
    pub retry: Notify,
    outcome: watch::Sender<Option<Result<(), Error>>>,
}

impl HomeDial {
    pub fn new(parent: &CancelCtx, destination: &str, joining: Option<String>) -> Arc<HomeDial> {
        let (ctx, cancel) = parent.with_cancel();
        Arc::new(HomeDial {
            destination: destination.into(),
            joining: Mutex::new(joining),
            ctx,
            cancel,
            done: CancellationToken::new(),
            retry: Notify::new(),
            outcome: watch::Sender::new(None),
        })
    }

    pub fn joining(&self) -> String {
        self.joining.lock().clone().unwrap_or_default()
    }

    pub fn joined(&self) {
        *self.joining.lock() = None;
    }

    /// Dials again now, without waiting out the delay.
    pub fn kick(&self) {
        self.retry.notify_one();
    }

    /// Only the first outcome counts.
    pub fn report(&self, outcome: Result<(), Error>) {
        self.outcome.send_if_modified(|first| {
            let news = first.is_none();
            if news {
                *first = Some(outcome);
            }
            news
        });
    }

    /// How the first try went.
    pub async fn outcome(&self, ctx: &CancelCtx) -> Result<(), Error> {
        let mut outcome = self.outcome.subscribe();
        let first = ctx.wait(outcome.wait_for(Option::is_some)).await?;
        let first = first.map(|first| first.clone());
        first
            .ok()
            .flatten()
            .unwrap_or(Err(CtxError::Canceled.into()))
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn end(&self) {
        self.done.cancel();
    }

    pub async fn ended(&self) {
        self.done.cancelled().await;
    }
}

/// What a client is told of the bridge to the home.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HomeState {
    pub state: String,
    pub last_error: String,
    /// The reason word of a home that refused this machine.
    pub refusal: String,
    error_kind: String,
}

#[derive(Default)]
struct Bridges {
    listener: Option<Arc<Listener>>,
    current: Option<Arc<BridgeSession>>,
    /// One for each bridge that has not ended.
    sessions: Vec<Arc<BridgeSession>>,
    /// What each new bridge took the place of, until that has ended.
    superseded: Vec<(Conn, Arc<BridgeSession>)>,
    dial: Option<Arc<HomeDial>>,
    shown: HomeState,
}

/// The settings that a report changed, for the caller to tell of.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reported {
    pub state: bool,
    pub error: bool,
}

pub struct Outpost {
    bridges: Mutex<Bridges>,
    changed: watch::Sender<()>,
}

impl Default for Outpost {
    fn default() -> Outpost {
        Outpost {
            bridges: Default::default(),
            changed: watch::Sender::new(()),
        }
    }
}

fn same<T>(one: Option<&Arc<T>>, other: &Arc<T>) -> bool {
    one.is_some_and(|one| Arc::ptr_eq(one, other))
}

impl Bridges {
    fn session(&mut self, life: &Lifetime, run: &Listener, conn: &Conn) -> Arc<BridgeSession> {
        self.sessions.retain(|session| session.active());
        let known = self.sessions.iter().find(|session| session.conn().is(conn));
        if let Some(session) = known {
            return session.clone();
        }
        let session = BridgeSession::new(life, &run.ctx, conn.clone(), "");
        self.sessions.push(session.clone());
        session
    }

    fn take_superseded(&mut self, by: &Conn) -> Option<Arc<BridgeSession>> {
        let at = self.superseded.iter().position(|(conn, _)| conn.is(by))?;
        Some(self.superseded.swap_remove(at).1)
    }
}

/// The bridge of a home that this machine has taken, and the one before it.
pub struct Accepted {
    pub session: Option<Arc<BridgeSession>>,
    pub previous: Option<Arc<BridgeSession>>,
}

impl Outpost {
    /// Hears of each change after this call. Ask before reading what the change is waited for on.
    pub fn changes(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    pub fn listen(&self, run: &Arc<Listener>) {
        let mut bridges = self.bridges.lock();
        bridges.listener = Some(run.clone());
        bridges.current = None;
    }

    pub fn listener(&self) -> Option<Arc<Listener>> {
        self.bridges.lock().listener.clone()
    }

    pub fn dial(&self) -> Option<Arc<HomeDial>> {
        self.bridges.lock().dial.clone()
    }

    pub fn set_dial(&self, dial: &Arc<HomeDial>) -> Option<Arc<Listener>> {
        let mut bridges = self.bridges.lock();
        bridges.dial = Some(dial.clone());
        bridges.listener.clone()
    }

    /// Whether it was the dial in use.
    pub fn forget_dial(&self, dial: &Arc<HomeDial>) -> bool {
        let mut bridges = self.bridges.lock();
        let used = same(bridges.dial.as_ref(), dial);
        if used {
            bridges.dial = None;
        }
        used
    }

    /// What this machine shows once the bridge is lost.
    pub fn lost_state(&self) -> &'static str {
        match self.bridges.lock().dial {
            Some(_) => DIALING,
            None => OFF,
        }
    }

    pub fn shown(&self) -> HomeState {
        let mut shown = self.bridges.lock().shown.clone();
        if shown.state.is_empty() {
            shown.state = OFF.into();
        }
        shown
    }

    /// Takes in how the bridge goes, or the dial when there is no session. Nothing changes when the report is about a
    /// bridge that is no longer in use.
    pub fn report(
        &self,
        run: &Arc<Listener>,
        session: Option<&Arc<BridgeSession>>,
        state: &str,
        err: Option<&Error>,
    ) -> Reported {
        let mut bridges = self.bridges.lock();
        let current = bridges.current.clone();
        if !same(bridges.listener.as_ref(), run) {
            return Reported::default();
        }
        let mut state = state;
        let shown = bridges.shown.clone();
        match session {
            Some(session) => {
                let ended = state == BRIDGED && !session.active();
                if !same(current.as_ref(), session) || ended {
                    return Reported::default();
                }
            }
            None if current.is_some_and(|current| current.active()) => state = &shown.state,
            None => {}
        }
        let mut now = HomeState {
            state: state.into(),
            ..shown.clone()
        };
        let mut error = false;
        if state == BRIDGED {
            error = !shown.last_error.is_empty();
            now = HomeState {
                state: state.into(),
                ..HomeState::default()
            };
        } else if let Some(err) = err {
            now.last_error = err.to_string();
            now.refusal = err
                .refusal()
                .map_or_else(String::new, |refusal| refusal.reason.clone());
            now.error_kind = err.error_kind();
            error = now.error_kind != shown.error_kind;
        }
        let reported = Reported {
            state: now.state != shown.state,
            error,
        };
        let reworded = err.is_some() && now.last_error != shown.last_error;
        bridges.shown = now;
        drop(bridges);
        if reported.state || reported.error || reworded {
            self.changed.send_replace(());
        }
        reported
    }

    /// The session of a bridge on which the home asks for something.
    pub fn session(&self, life: &Lifetime, conn: &Conn) -> Option<Arc<BridgeSession>> {
        if conn.ctx().err().is_some() {
            return None;
        }
        let mut bridges = self.bridges.lock();
        let run = bridges.listener.clone()?;
        if run.ctx.err().is_some() {
            return None;
        }
        let session = bridges.session(life, &run, conn);
        session.active().then_some(session)
    }

    /// Makes a bridge the one in use, before its home hears that it is admitted. None when the listener has ended.
    pub fn register(
        &self,
        life: &Lifetime,
        run: &Arc<Listener>,
        conn: &Conn,
    ) -> Option<Arc<BridgeSession>> {
        let (session, previous) = {
            let mut bridges = self.bridges.lock();
            if !same(bridges.listener.as_ref(), run) {
                return None;
            }
            let session = bridges.session(life, run, conn);
            let previous = bridges.current.replace(session.clone());
            let previous = previous.filter(|previous| !Arc::ptr_eq(previous, &session));
            if let Some(previous) = &previous {
                bridges.superseded.push((conn.clone(), previous.clone()));
            }
            (session, previous)
        };
        if let Some(previous) = previous {
            previous.cancel();
        }
        Some(session)
    }

    /// What the bridge took the place of, for the caller to close.
    pub fn take_superseded(&self, by: &Conn) -> Option<Arc<BridgeSession>> {
        self.bridges.lock().take_superseded(by)
    }

    /// The home has heard that it is admitted.
    pub fn accept(&self, run: &Arc<Listener>, conn: &Conn) -> Accepted {
        let mut bridges = self.bridges.lock();
        let previous = bridges.take_superseded(conn);
        let listens = same(bridges.listener.as_ref(), run);
        let current = bridges.current.clone().filter(|_| listens);
        Accepted {
            session: current.filter(|session| session.conn().is(conn)),
            previous,
        }
    }

    pub fn is_current(&self, run: &Arc<Listener>, session: &Arc<BridgeSession>) -> bool {
        let bridges = self.bridges.lock();
        same(bridges.listener.as_ref(), run) && same(bridges.current.as_ref(), session)
    }

    /// The bridge to the home, while it is in use.
    pub fn home(&self) -> Option<Arc<BridgeSession>> {
        let bridges = self.bridges.lock();
        bridges.listener.as_ref()?;
        bridges.current.clone().filter(|session| session.active())
    }
}

impl Daemon {
    /// Who this daemon says it is to another.
    pub fn bridge_identity(&self) -> Identity {
        Identity {
            daemon_id: self.daemon_instance_id.clone(),
            name: hostname(),
            instance: config::instance_label(),
            build: own_build(),
            home: config::user_home_dir().unwrap_or_default(),
            home_id: self.enrollment_status().home_id,
            projects_directory: self.store.setting(&setting::PROJECTS_DIRECTORY.key),
            machine_id: self.store.machine_id().into(),
            moving: None,
        }
    }

    /// What the features serve to the machine at the other end of a bridge. Every other channel is refused.
    pub fn bridge_handlers(self: &Arc<Self>, end: End) -> Handlers {
        let served = self.features.bridge_channels.iter();
        let served = served.filter(|((at, _), _)| *at == end);
        let handlers = served.map(|((_, kind), run)| {
            let (d, run) = (self.clone(), run.clone());
            let handler: Handler = Arc::new(move |conn, incoming| run(d.clone(), conn, incoming));
            (kind.to_string(), handler)
        });
        handlers.collect()
    }
}
