//! This machine as an outpost: the bridge to its home, how that goes, and the dial when this machine is the one that calls.

use std::sync::Arc;

use attn_foundation::{config, setting};
use attn_links::bridge::{
    self, Conn, Error, Handler, Handlers, Identity, NewChannel, OnConn, Refusal, Rollback,
    ServerConfig, State,
};
use attn_network::enrollment::{self, Home};
use attn_protocol::{TileDocumentVersions, TileDocumentsWatchMessage};
use attn_rt::golang::duration_string;
use attn_rt::{CancelCtx, CancelGuard, CtxError, Lifetime, files, pausepoint, socket};
use attn_schema::sqlite::hostname;
use parking_lot::Mutex;
use tokio::sync::{Notify, watch};
use tokio_util::sync::CancellationToken;

use super::bridge_session::{self, BridgeSession};
use super::outpost_update::own_build;
use crate::daemon::facts::SETTING_CHANGED;
use crate::daemon::{Daemon, End, Features, Step};
use crate::pausepoints::{OUTPOST_BRIDGE_ACCEPT, OUTPOST_BRIDGE_LOST};

pub const OFF: &str = "off";
pub const DIALING: &str = "dialing";
pub const BRIDGED: &str = "bridged";
pub const REFUSED: &str = "refused";

/// One run of the socket on which homes come in.
pub struct Listener {
    pub ctx: CancelCtx,
    cancel: CancelGuard,
}

impl Listener {
    pub fn new(parent: &CancelCtx) -> Arc<Listener> {
        let (ctx, cancel) = parent.with_cancel();
        Arc::new(Listener { ctx, cancel })
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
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
    /// Held from reading or writing the record of the enrollment until the daemon has taken it.
    pub recording: tokio::sync::Mutex<()>,
}

impl Default for Outpost {
    fn default() -> Outpost {
        Outpost {
            bridges: Default::default(),
            changed: watch::Sender::new(()),
            recording: Default::default(),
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

pub fn register(f: &mut Features) {
    f.step(Step::StartBridgeSocket, |d, _| d.start_bridge_socket());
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

    async fn start_bridge_socket(self: Arc<Self>) -> Result<(), String> {
        let listening = self.listen_for_home().await;
        self.configure_notebook_sync().await;
        listening
    }

    async fn listen_for_home(self: &Arc<Self>) -> Result<(), String> {
        let run = Listener::new(self.life.ctx());
        self.machines.outpost.listen(&run);
        let listener = match socket::bind(&self.data_root.join("bridge.sock")).await {
            Ok(listener) => listener,
            Err(err) => {
                run.cancel();
                return Err(err);
            }
        };
        self.report_home_bridge(&run, None, OFF, None).await;
        let config = self.outpost_server_config(&run, "");
        let (d, listening) = (self.clone(), run.clone());
        let on_conn: OnConn = Arc::new(move |conn| {
            let (d, run) = (d.clone(), listening.clone());
            Box::pin(async move { d.accept_home_bridge(&run, &conn).await })
        });
        let d = self.clone();
        self.life.go("outpostListener", async move {
            let served = bridge::serve(&run.ctx, listener, config, on_conn).await;
            if let (Err(err), None) = (served, run.ctx.err()) {
                d.logf(&format!("bridge socket: {err}"));
            }
            run.cancel();
        });
        Ok(())
    }

    /// How this machine answers a home. `dial` is the destination when this machine is the one that called.
    pub fn outpost_server_config(
        self: &Arc<Self>,
        run: &Arc<Listener>,
        dial: &str,
    ) -> ServerConfig {
        let (own, admits, logs) = (self.clone(), self.clone(), self.clone());
        let (registers, run, dial) = (self.clone(), run.clone(), dial.to_string());
        ServerConfig {
            life: self.life.clone(),
            clock: self.clock.clone(),
            host_key_path: self.data_root.join("bridge_host_key"),
            own: Arc::new(move || {
                let own = own.bridge_identity();
                Box::pin(async move { own })
            }),
            admit: Some(Arc::new(move |home| {
                let (d, dial) = (admits.clone(), dial.clone());
                Box::pin(async move {
                    d.admit_home(&home, &dial)
                        .await
                        .err()
                        .map(|refusal| *refusal)
                })
            })),
            before_answer: Some(Arc::new(move |conn| {
                let (d, run) = (registers.clone(), run.clone());
                Box::pin(async move { d.register_home_bridge(run, conn).await.map(Some) })
            })),
            on_error: Some(Arc::new(move |err| logs.logf(&format!("bridge: {err}")))),
            handlers: self.bridge_handlers(End::Outpost),
        }
    }

    /// Makes this machine an outpost of the home, or says why it does not.
    async fn admit_home(self: &Arc<Self>, home: &Identity, dial: &str) -> Result<(), Box<Refusal>> {
        if !dial.is_empty() && home.daemon_id == self.daemon_instance_id {
            let detail =
                format!("{dial} is this machine's own daemon; join a home on another machine");
            return Err(Refusal::new("self", detail).into());
        }
        if let Some(refusal) = self.home_move_admit(home).await {
            return Err(refusal.into());
        }
        if !dial.is_empty()
            && let Some(refusal) = self.own_sessions_refusal(home).await
        {
            return Err(refusal.into());
        }
        let before = self.setting_values();
        let was_relaying = self.dials_home();
        let recorded = self.record_home(home, dial).await;
        recorded.map_err(|err| Refusal::new("home", err))?;
        self.refresh_changed_settings(&before, &[]).await;
        let unchanged = [Step::ConfigureOutposts, Step::ConfigureNotebookSync];
        if let Err(err) = self.apply_enrollment(&unchanged).await {
            self.logf(&format!(
                "take the enrollment to home {}: {err}",
                home.home_id
            ));
        }
        if !was_relaying && self.dials_home() {
            self.send_local_apps_to_home();
        }
        Ok(())
    }

    async fn record_home(&self, home: &Identity, dial: &str) -> Result<(), String> {
        let outpost = &self.machines.outpost;
        let recording = outpost.recording.lock().await;
        let takes_home_id = self.enrollment_status().awaits_home_id();
        let home = Home {
            id: home.home_id.clone(),
            daemon_id: home.daemon_id.clone(),
            name: home.name.clone(),
            machine_id: home.machine_id.clone(),
        };
        let (root, own) = (
            self.data_root.to_string_lossy().into_owned(),
            self.store.machine_id().to_string(),
        );
        let dial = dial.to_string();
        let record = files::run(move |fs| enrollment::record_home(fs, &root, &home, &own, &dial));
        let status = record.await.map_err(|err| err.to_string())?;
        if takes_home_id {
            drop(recording);
            self.adopt_home_id(&status).await?;
            let _recording = outpost.recording.lock().await;
            self.install_enrollment(status);
        } else {
            self.install_enrollment(status);
        }
        Ok(())
    }

    /// Shows how the bridge to the home goes, or the dial when there is no session.
    pub async fn report_home_bridge(
        self: &Arc<Self>,
        run: &Arc<Listener>,
        session: Option<&Arc<BridgeSession>>,
        state: &str,
        err: Option<&Error>,
    ) {
        let reported = self.machines.outpost.report(run, session, state, err);
        let tells = async {
            if reported.state {
                let key = &setting::OUTPOST_STATE.key;
                #[expect(
                    clippy::disallowed_methods,
                    reason = "the state of the bridge is kept in memory"
                )]
                self.publish_fact(SETTING_CHANGED, key).await;
            }
            if reported.error {
                let key = &setting::OUTPOST_LAST_ERROR.key;
                #[expect(
                    clippy::disallowed_methods,
                    reason = "the state of the bridge is kept in memory"
                )]
                self.publish_fact(SETTING_CHANGED, key).await;
            }
        };
        self.snapshots.coalesce(tells).await;
    }

    async fn lost_home(
        self: &Arc<Self>,
        run: &Arc<Listener>,
        session: &Arc<BridgeSession>,
        err: &Error,
    ) {
        let state = self.machines.outpost.lost_state();
        self.report_home_bridge(run, Some(session), state, Some(err))
            .await;
    }

    async fn register_home_bridge(
        self: Arc<Self>,
        run: Arc<Listener>,
        conn: Conn,
    ) -> Result<Rollback, Error> {
        let registered = self.machines.outpost.register(&self.life, &run, &conn);
        let session = registered.ok_or_else(|| Error::new("use of closed network connection"))?;
        self.report_home_bridge(&run, Some(&session), BRIDGED, None)
            .await;
        Ok(Box::new(move |err| {
            Box::pin(async move {
                if let Some(previous) = self.machines.outpost.take_superseded(&conn) {
                    previous.close().await;
                }
                self.lost_home(&run, &session, &err).await;
            })
        }))
    }

    /// Works with a home that has heard that it is admitted.
    pub async fn accept_home_bridge(self: &Arc<Self>, run: &Arc<Listener>, conn: &Conn) {
        pausepoint::at(OUTPOST_BRIDGE_ACCEPT).await;
        let accepted = self.machines.outpost.accept(run, conn);
        if let Some(previous) = accepted.previous {
            previous.close().await;
        }
        let Some(session) = accepted.session else {
            return conn.close().await;
        };
        self.finish_move_on_bridge(&conn.peer().daemon_id).await;
        if let Err(err) = self.store.mirror().start_copy_order().await {
            self.logf(&format!(
                "count the copies of the home from the start: {err}"
            ));
        }
        self.configure_notebook_sync().await;
        let (d, home) = (self.clone(), conn.clone());
        let mut started = session.start("outpostViews", |ctx| async move {
            d.send_outpost_views(&ctx, &home).await
        });
        if started {
            let (d, run, following) = (self.clone(), run.clone(), session.clone());
            started = session.start("outpostBridge", |_| async move {
                d.follow_home_bridge(&run, &following).await
            });
        }
        if !started {
            session.close().await;
            self.lost_home(run, &session, &conn.err().await).await;
        }
    }

    async fn follow_home_bridge(
        self: &Arc<Self>,
        run: &Arc<Listener>,
        session: &Arc<BridgeSession>,
    ) {
        let conn = session.conn();
        if let Some(mut states) = conn.states() {
            while let Some(state) = states.next().await {
                if !self.machines.outpost.is_current(run, session) {
                    break;
                }
                match state {
                    State::Lost => {
                        pausepoint::at(OUTPOST_BRIDGE_LOST).await;
                        self.lost_home(run, session, &conn.err().await).await;
                        self.forget_home_tile_documents(run, session).await;
                    }
                    _ if !session.active() => {}
                    State::Connected => {
                        self.report_home_bridge(run, Some(session), BRIDGED, None)
                            .await;
                        self.home_connected().await;
                    }
                    State::Stalled => {
                        self.report_home_bridge(run, Some(session), BRIDGED, None)
                            .await;
                    }
                    State::Connecting | State::Refused => {}
                }
            }
        }
        self.logf(&format!(
            "home bridge closed: largest heartbeat gap {}",
            duration_string(conn.max_heartbeat_gap())
        ));
    }

    async fn home_connected(self: &Arc<Self>) {
        if self.dials_home() {
            self.send_local_apps_to_home();
        }
        self.clear_home_update_notice();
        self.queue_analytics_forward().await;
        self.retry_pending_adoptions();
    }

    /// Whether the session is another machine's that is out of touch now.
    pub fn away_from_home(&self, session: &str) -> bool {
        self.monitors.index.copied(session) && self.machines.outpost.shown().state != BRIDGED
    }

    /// Watches no document for a home that is gone. A home that has come back meanwhile keeps its own.
    async fn forget_home_tile_documents(
        self: &Arc<Self>,
        run: &Arc<Listener>,
        session: &Arc<BridgeSession>,
    ) {
        if !self.machines.outpost.is_current(run, session) {
            return;
        }
        let none = TileDocumentsWatchMessage::default();
        let watching = self.features.commands.run_part::<_, TileDocumentVersions>(
            self,
            self.life.ctx().clone(),
            none,
        );
        if let Err(err) = watching.await {
            self.logf(&format!("forget the documents that the home showed: {err}"));
        }
    }

    /// Answers what the home opens, for as long as its bridge is there.
    pub fn serve_outpost_channel<F: Future<Output = ()> + Send + 'static>(
        &self,
        conn: &Conn,
        incoming: NewChannel,
        name: &str,
        answer: impl FnOnce(CancelCtx, NewChannel) -> F + Send + 'static,
    ) {
        match self.machines.outpost.session(&self.life, conn) {
            Some(session) => session.serve(name, incoming, answer),
            None => bridge_session::reject(incoming, self.life.ended()),
        }
    }
}
