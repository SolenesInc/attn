//! A machine that dials its home: what it says first, and what the home makes of it.

use std::sync::Arc;
use std::time::Duration;

use attn_foundation::config;
use attn_links::bridge::{
    self, AnswerDeadline, Conn, DialConfig, Error, Identity, OnConn, Pin, RECONNECT_INTERVAL,
    REFUSED_RETRY_INTERVAL, RETRY_TIMER, Raw, Recognized, Refusal, public_host_key,
};
use attn_links::outpostssh::{Client, control_path};
use attn_network::enrollment::{self, Status};
use attn_protocol::{HomeDial as ShownDial, HomeDialStatusMessage, JoinHomeMessage, Response};
use attn_rt::bus::Event;
use attn_rt::golang::{duration_string, json, quote, tolerant_text};
use attn_rt::receive::{Recovery, SocketCaller, everyone};
use attn_rt::{CancelCtx, Clock, Lifetime, files, gojson, socket};
use attn_store::Machine;
use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::Notify;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::bridge_socket::{DIALING, HomeDial, Listener, OFF, REFUSED};
use super::outposts::{Arrival, Dial, check_destination, connectable, of_ssh};
use crate::daemon::facts::OUTPOST_CHANGED;
use crate::daemon::{Daemon, End, Features, Step};

// Go's own receipt: shorter than the 128 s for an outpost, because the user's app waits on this link. A wake from sleep,
// retry_home and a join dial again at once.
pub const MAX_HOME_REDIAL_DELAY: Duration = Duration::from_secs(30);

// A tripwire: a header holds a machine name.
const MAX_HEADER: usize = 4 << 10;

const TRANSPORT: &str = "tls";

gojson::from_json! {
    /// The line that a machine writes ahead of the bridge.
    #[derive(Clone, PartialEq, Eq, Serialize)]
    pub struct Header {
        #[serde(skip_serializing_if = "String::is_empty")]
        pub join: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        pub daemon_id: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        pub transport: String,
    }
}
gojson::to_json!(Header);

impl Header {
    /// `join` is the name under which the machine joins, and empty once it has.
    pub fn new(daemon_id: &str, join: &str) -> Header {
        Header {
            join: join.into(),
            daemon_id: daemon_id.into(),
            transport: TRANSPORT.into(),
        }
    }

    pub fn line(&self) -> Result<Vec<u8>, Error> {
        let line = json(self).map_err(|err| Error::new(err.to_string()))?;
        Ok((line + "\n").into_bytes())
    }

    /// Whether the machine speaks the bridge of builds before 2026-12-21, which this daemon does not.
    pub fn over_ssh(&self) -> bool {
        self.transport.is_empty()
    }

    pub async fn read(raw: &mut Raw, life: &Lifetime, clock: &Clock) -> Result<Header, Error> {
        let deadline = AnswerDeadline::start(life, clock, raw.control());
        let reading = |err: Error| err.within("read reverse bridge header");
        let mut line = Vec::new();
        while line.last() != Some(&b'\n') {
            if line.len() > MAX_HEADER {
                return Err(Error::new(format!(
                    "reverse bridge header is longer than {MAX_HEADER} bytes"
                )));
            }
            let mut next = [0];
            raw.read_exact(&mut next).await.map_err(reading)?;
            line.extend(next);
        }
        let header = gojson::parse(&line).map_err(|err| {
            let line = quote(&tolerant_text(&line));
            Error::new(format!("parse reverse bridge header {line}: {err}"))
        })?;
        deadline.met().map_err(reading)?;
        Ok(header)
    }
}

/// Who is at the other end, when it may join: a machine on another build joins too, so that its home can say so.
pub fn joining_peer(dialed: Result<&Identity, &Error>) -> Option<Identity> {
    match dialed {
        Ok(peer) => Some(peer.clone()),
        Err(err) => {
            let refusal = err.refusal().filter(|refusal| refusal.reason == "build")?;
            refusal.peer.clone()
        }
    }
}

pub fn pinned_host_key(rows: &[Machine], daemon_id: &str) -> String {
    let row = rows.iter().find(|row| row.daemon_id == daemon_id);
    match row {
        Some(row) if !daemon_id.is_empty() => row.host_key.clone(),
        _ => String::new(),
    }
}

/// The machine of this home that has the key.
pub fn known_by_key<'a>(
    rows: &'a [Machine],
    host_key: &str,
    home: &str,
) -> Result<Option<&'a Machine>, Box<Refusal>> {
    match rows.iter().find(|row| row.host_key == host_key) {
        Some(row) if !row.reverse() => Err(Box::new(Refusal::new(
            "duplicate",
            format!(
                "home {home} already has this machine as outpost {} ({}), which it dials; remove that outpost before this machine joins",
                row.name, row.destination
            ),
        ))),
        row => Ok(row),
    }
}

/// Why the home cannot do that to a machine which dials it.
pub fn refuse_reverse(row: &Machine, action: &str) -> String {
    let name = &row.name;
    format!("{name} dials this home, so the home cannot {action} it; do that on {name} itself")
}

/// How the wait before the next dial ended. A sleep of the machine stops the monotonic clock and not the wall clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redial {
    /// Somebody asked for it, or the machine slept through the wait.
    Woke,
    Due,
    Ended,
}

pub async fn wait_for_redial(
    ctx: &CancelCtx,
    clock: &Clock,
    retry: &Notify,
    delay: Duration,
) -> Redial {
    let (monotonic, wall) = (Instant::now(), std::time::SystemTime::now());
    let mut timer = clock.new_timer(RETRY_TIMER, delay);
    tokio::select! {
        biased;
        _ = ctx.done() => Redial::Ended,
        () = retry.notified() => Redial::Woke,
        _ = timer.fired() => {
            let passed = wall.elapsed().unwrap_or_default();
            match passed.saturating_sub(monotonic.elapsed()) > delay {
                true => Redial::Woke,
                false => Redial::Due,
            }
        }
    }
}

pub fn register(f: &mut Features) {
    f.step(Step::StartReverseBridgeSocket, |d, _| {
        d.start_reverse_bridge_socket()
    });
    f.step(Step::ConfigureHomeDial, |d, _| async move {
        d.configure_home_dial().await;
        Ok(())
    });
    let why = "a machine has one home";
    f.commands
        .socket(Daemon::handle_join_home, everyone(why), Recovery::Served);
    f.commands.socket(
        Daemon::handle_home_dial_status,
        everyone(why),
        Recovery::Served,
    );
}

fn dial_of(status: &Status) -> &str {
    match status.is_outpost() {
        true => &status.dial,
        false => "",
    }
}

fn shows(dial: ShownDial) -> Response {
    Response {
        ok: true,
        home_dial: Some(dial),
        ..Response::default()
    }
}

/// What a machine with sessions of its own is told. The caller adds which home it would join.
fn own_sessions(names: &[String]) -> String {
    format!(
        "this machine is its own home and has {} open session(s): {}; close them",
        names.len(),
        names.join(", ")
    )
}

/// How one dial of the home ended.
struct Dialed {
    /// The bridge, when the home took this machine.
    bridge: Option<Conn>,
    ended: Result<(), Error>,
}

fn refused(reason: &str, detail: String) -> Box<Refusal> {
    Refusal::new(reason, detail).into()
}

/// What the home made of the key that a machine proved.
enum Recognition {
    Known(Box<Machine>),
    Joining,
}

impl Daemon {
    async fn start_reverse_bridge_socket(self: Arc<Self>) -> Result<(), String> {
        let listener = socket::bind(&self.data_root.join("reverse-bridge.sock")).await?;
        let d = self.clone();
        self.life.go("reverseBridgeSocket", async move {
            while let Ok(Ok((stream, _))) = d.life.ctx().wait(listener.accept()).await {
                let accepting = d.clone();
                d.life.go("reverseBridge", async move {
                    accepting.accept_reverse_bridge(Raw::unix(stream)).await
                });
            }
        });
        Ok(())
    }

    async fn accept_reverse_bridge(self: &Arc<Self>, mut raw: Raw) {
        let header = match Header::read(&mut raw, &self.life, &self.clock).await {
            Ok(header) if header.over_ssh() => {
                return self.logf(&format!(
                    "reverse bridge from {} refused: it speaks the bridge of an older build, which this daemon does not",
                    header.join
                ));
            }
            Ok(header) => header,
            Err(err) => return self.logf(&format!("reverse bridge: {err}")),
        };
        let claimed = match self.store.list_outposts().await {
            Ok(rows) => pinned_host_key(&rows, &header.daemon_id),
            Err(_) => String::new(),
        };
        let recorded = CancellationToken::new();
        let recognition = Arc::new(Mutex::new(None));
        let (d, joins, found) = (self.clone(), header.join.clone(), recognition.clone());
        let config = DialConfig {
            life: self.life.clone(),
            clock: self.clock.clone(),
            conn: raw,
            pin: None,
            own: self.bridge_identity(),
            check_host_key: None,
            handlers: Default::default(),
            handlers_after: Some(recorded.clone()),
            recognize: Some(Box::new(move |key| {
                Box::pin(async move {
                    let known = d
                        .recognize_reverse_machine(&key, &joins)
                        .await
                        .map_err(|refusal| *refusal)?;
                    let pin = known.as_ref().map(|row| Pin {
                        host_key: row.host_key.clone(),
                        daemon_id: row.daemon_id.clone(),
                    });
                    *found.lock() = Some(
                        known.map_or(Recognition::Joining, |row| Recognition::Known(row.into())),
                    );
                    let handlers = d.bridge_handlers(End::Home);
                    Ok(Recognized { pin, handlers })
                })
            })),
            claimed,
        };
        let dialed = bridge::dial(self.life.ctx(), config).await;
        let arrival = Arrival::of(dialed, recorded);
        let recognition = recognition.lock().take();
        let peer = joining_peer(arrival.dialed.as_ref().map(bridge::Conn::peer));
        let row = match (recognition, &arrival.seen, peer) {
            (Some(Recognition::Known(row)), _, _) => Ok(row.id),
            (Some(Recognition::Joining), Some(seen), Some(peer)) => {
                let id = match peer.machine_id.as_str() {
                    "" => Uuid::new_v4().to_string(),
                    id => id.into(),
                };
                self.add_reverse_machine(&id, &header.join, seen).await
            }
            _ => Err(match &arrival.dialed {
                Ok(_) => "it did not say who it is".into(),
                Err(err) => err.to_string(),
            }),
        };
        match row {
            Ok(id) => self.deliver_reverse_arrival(&id, arrival).await,
            Err(err) => {
                arrival.close().await;
                self.logf(&format!(
                    "reverse bridge from {} refused: {err}",
                    header.join
                ));
            }
        }
    }

    /// The machine of this home that has the key. None for one that may join.
    async fn recognize_reverse_machine(
        &self,
        host_key: &str,
        joining: &str,
    ) -> Result<Option<Machine>, Box<Refusal>> {
        let home = self.bridge_identity().name;
        let status = self.enrollment_status();
        if !status.is_home() {
            let moved = match status.home_name.as_str() {
                "" => &status.home_id,
                name => name,
            };
            return Err(refused(
                "disabled",
                format!(
                    "{home} is an outpost of {moved}, so no machine can dial it as its home; on this machine, run attn enrollment join with the ssh destination of {moved}"
                ),
            ));
        }
        let rows = self.store.list_outposts().await.map_err(|err| {
            refused(
                "identity",
                format!("home {home} cannot read its machines: {err}"),
            )
        })?;
        if let Some(row) = known_by_key(&rows, host_key, &home)? {
            return Ok(Some(row.clone()));
        }
        if joining.is_empty() {
            return Err(refused(
                "removed",
                format!(
                    "home {home} has no machine with this host key: it was removed there; run attn enrollment join to join again"
                ),
            ));
        }
        let closed = format!("{home} is not accepting new machines right now");
        if let Some(refusal) = self.role.refusal(&closed) {
            return Err(refused("disabled", refusal));
        }
        let own = public_host_key(&self.data_root.join("bridge_host_key")).await;
        if own.is_ok_and(|own| own == host_key) {
            return Err(refused(
                "self",
                format!("{home} is this machine's own daemon; join a home on another machine"),
            ));
        }
        self.refuse_machine_name_taken(joining).await.map_err(|err| {
            refused(
                "name",
                format!(
                    "home {home} refuses the name: {err}; join under another with attn enrollment join --name <name>"
                ),
            )
        })?;
        Ok(None)
    }

    async fn add_reverse_machine(
        self: &Arc<Self>,
        id: &str,
        name: &str,
        seen: &Pin,
    ) -> Result<String, String> {
        const NOT_HOME: &str = "this machine is an outpost; add a machine at its home";
        let _action = self.machines.outposts.actions.lock().await;
        if let Some(refusal) = self.role.refusal(NOT_HOME) {
            return Err(refusal);
        }
        let (key, daemon) = (&seen.host_key, &seen.daemon_id);
        if let Some(taken) = self.outpost_conflict(id, key, daemon, id).await {
            return Err(taken.detail);
        }
        let name = if name.trim().is_empty() { daemon } else { name };
        let facts = vec![Event::new(OUTPOST_CHANGED, id)];
        let added = self.store.add_reverse_machine(id, name, key, daemon, facts);
        let row = added
            .await
            .map_err(|err| format!("add machine {name}: {err}"))?;
        self.start_outpost_dial(&row).await;
        self.configure_notebook_sync().await;
        self.announce_committed().await;
        Ok(row.id)
    }

    /// Hands the bridge to the dial of its machine, in the place of the one before.
    async fn deliver_reverse_arrival(&self, id: &str, arrival: Arrival) {
        let outposts = &self.machines.outposts;
        let _action = outposts.actions.lock().await;
        let rows = self.store.list_outposts().await.unwrap_or_default();
        if !rows.iter().any(|row| row.id == id) || !self.enrollment_status().is_home() {
            return arrival.close().await;
        }
        let arrivals = outposts.arrivals(id);
        if let Some(current) = outposts.dial(id).and_then(|dial| dial.view().session) {
            current.cancel();
            current.conn().close().await;
        }
        if let Some(replaced) = arrivals.put(arrival) {
            replaced.close().await;
        }
    }

    pub async fn forget_reverse_arrivals(&self, id: &str) {
        if let Some(arrival) = self.machines.outposts.forget_arrivals(id) {
            arrival.close().await;
        }
    }

    pub async fn await_reverse_outpost(self: &Arc<Self>, mut row: Machine, dial: &Arc<Dial>) {
        let arrivals = self.machines.outposts.arrivals(&row.id);
        while let Ok(arrival) = dial.ctx.wait(arrivals.next()).await {
            if !self.arrived_outpost(&mut row, dial, arrival).await {
                return;
            }
        }
    }

    /// Whether this machine is the one that calls its home.
    pub fn dials_home(&self) -> bool {
        !dial_of(&self.enrollment_status()).is_empty()
    }

    /// Dials the home again now.
    pub fn redial_home(&self) {
        if let Some(dial) = self.machines.outpost.dial() {
            dial.kick();
        }
    }

    pub fn home_ssh(&self, destination: &str) -> Client {
        let instance = config::instance_label();
        let control = control_path(&instance, &self.daemon_instance_id);
        Client {
            home: true,
            ..Client::new(destination, &control, &instance)
        }
    }

    /// Starts and stops the dial as the enrollment says, once homes can come in.
    pub async fn configure_home_dial(self: &Arc<Self>) {
        let status = self.enrollment_status();
        let (outpost, want) = (&self.machines.outpost, dial_of(&status));
        let current = outpost.dial();
        let kept = current
            .as_ref()
            .is_some_and(|dial| dial.destination == want);
        if outpost.listener().is_none() || kept {
            return;
        }
        self.stop_home_dial(current).await;
        if !want.is_empty() {
            self.start_home_dial(want, None);
        }
    }

    async fn stop_home_dial(self: &Arc<Self>, dial: Option<Arc<HomeDial>>) {
        let Some(dial) = dial else {
            return;
        };
        dial.cancel();
        dial.ended().await;
        let outpost = &self.machines.outpost;
        let run = outpost.listener().filter(|_| outpost.forget_dial(&dial));
        let ssh = self.home_ssh(&dial.destination);
        if let Err(err) = ssh.exit_master(self.life.ctx()).await {
            let destination = &dial.destination;
            self.logf(&format!("home dial {destination}: stop ssh master: {err}"));
        }
        if let Some(run) = run {
            self.report_home_bridge(&run, None, OFF, None).await;
        }
    }

    /// `joining` is the name under which this machine joins the home.
    fn start_home_dial(
        self: &Arc<Self>,
        destination: &str,
        joining: Option<String>,
    ) -> Arc<HomeDial> {
        let dial = HomeDial::new(self.life.ctx(), destination, joining);
        let run = self.machines.outpost.set_dial(&dial);
        let (d, dialing) = (self.clone(), dial.clone());
        let started = self.life.go("homeDial", async move {
            if let Some(run) = run {
                d.run_home_dial(&dialing, &run).await;
            }
            dialing.end();
        });
        if !started {
            dial.cancel();
            dial.end();
        }
        dial
    }

    async fn run_home_dial(self: &Arc<Self>, dial: &Arc<HomeDial>, run: &Arc<Listener>) {
        let mut retry_delay = RECONNECT_INTERVAL;
        self.report_home_bridge(run, None, DIALING, None).await;
        while dial.ctx.err().is_none() {
            let started = self.clock.monotonic();
            let Dialed { bridge, ended } = self.dial_home_once(dial, run).await;
            if let Some(err) = dial.ctx.err() {
                return dial.report(Err(err.into()));
            }
            dial.report(ended.clone());
            let mut state = DIALING;
            let mut failed = None;
            let delay = match ended {
                Ok(()) => {
                    retry_delay = RECONNECT_INTERVAL;
                    let lasted = self.clock.monotonic().saturating_sub(started);
                    match lasted >= RECONNECT_INTERVAL {
                        true => Duration::ZERO,
                        false => RECONNECT_INTERVAL,
                    }
                }
                Err(mut err) => {
                    let refusal = err.refusal().cloned();
                    let reason = refusal.as_ref().map_or("", |refusal| &refusal.reason);
                    if let Some(refusal) = &refusal
                        && reason == "removed"
                        && self.leave_removed_home(refusal).await
                    {
                        return;
                    }
                    let mut delay = retry_delay;
                    if refusal.is_some() || connectable(Some(&err)) {
                        state = REFUSED;
                        delay = delay.max(REFUSED_RETRY_INTERVAL);
                    }
                    if let Some(refusal) = &refusal
                        && reason == "build"
                    {
                        let said = match &refusal.peer {
                            Some(home) => self.home_refused_by_build(&dial.destination, home).await,
                            None => self.refused_by_older_home(dial, refusal).await,
                        };
                        if let Some(said) = said {
                            err = said.into();
                        }
                    }
                    retry_delay = (delay * 2).min(MAX_HOME_REDIAL_DELAY);
                    self.logf(&format!(
                        "home dial {} {state}: {err}; redialing in {}",
                        dial.destination,
                        duration_string(delay)
                    ));
                    failed = Some(err);
                    delay
                }
            };
            let cause = match &bridge {
                Some(conn) => Some(conn.err().await),
                None => failed,
            };
            self.report_home_bridge(run, None, state, cause.as_ref())
                .await;
            if delay.is_zero() {
                continue;
            }
            match wait_for_redial(&dial.ctx, &self.clock, &dial.retry, delay).await {
                Redial::Ended => return,
                Redial::Woke => retry_delay = RECONNECT_INTERVAL,
                Redial::Due => {}
            }
        }
    }

    /// The home does not say who it is, because its build speaks an older bridge. Gives what to say instead of the
    /// refusal, when there is more to say.
    async fn refused_by_older_home(
        self: &Arc<Self>,
        dial: &HomeDial,
        refusal: &Refusal,
    ) -> Option<Refusal> {
        match self.probe_home(dial).await {
            Ok(home) => self.home_refused_by_build(&dial.destination, &home).await,
            Err(why) => Some(Refusal::new(
                "build",
                format!("{}; its build could not be read: {why}", refusal.detail),
            )),
        }
    }

    async fn probe_home(&self, dial: &HomeDial) -> Result<Identity, String> {
        let probe = self.home_ssh(&dial.destination).probe(&dial.ctx).await;
        let probe = probe.map_err(|err| err.to_string())?;
        let build = probe.build.ok_or("attn is not installed there")?;
        let (own, there) = (self.enrollment_status(), probe.enrollment);
        let name = match own.home_id == there.home_id && !own.home_name.is_empty() {
            true => own.home_name,
            false => dial.destination.clone(),
        };
        Ok(Identity {
            daemon_id: there.daemon_id,
            name,
            build,
            home_id: there.home_id,
            machine_id: there.machine_id,
            ..Identity::default()
        })
    }

    /// Returns once the bridge has ended.
    async fn dial_home_once(self: &Arc<Self>, dial: &Arc<HomeDial>, run: &Arc<Listener>) -> Dialed {
        let raw = match self.reach_home(dial).await {
            Ok(raw) => raw,
            Err(err) => {
                return Dialed {
                    bridge: None,
                    ended: Err(err),
                };
            }
        };
        let bridged: Arc<Mutex<Option<Conn>>> = Arc::default();
        let (d, dialing, listening, taken) =
            (self.clone(), dial.clone(), run.clone(), bridged.clone());
        let on_conn: OnConn = Arc::new(move |conn| {
            *taken.lock() = Some(conn.clone());
            let (d, dial, run) = (d.clone(), dialing.clone(), listening.clone());
            Box::pin(async move {
                dial.joined();
                d.accept_home_bridge(&run, &conn).await;
                d.home_bridged().await;
                dial.report(Ok(()));
            })
        });
        let config = self.outpost_server_config(run, &dial.destination);
        let ended = bridge::serve_conn(&dial.ctx, raw, config, on_conn).await;
        let refusal = ended.as_ref().err().and_then(Error::refusal);
        if refusal.is_some_and(|refusal| refusal.reason == "build") {
            dial.joined();
        }
        let bridge = bridged.lock().take();
        Dialed { bridge, ended }
    }

    async fn reach_home(&self, dial: &HomeDial) -> Result<Raw, Error> {
        let ssh = self.home_ssh(&dial.destination);
        ssh.ensure_master(&dial.ctx).await.map_err(of_ssh)?;
        let raw = ssh.reverse_bridge(&dial.ctx, &self.life).await;
        let mut raw = raw.map_err(of_ssh)?;
        let header = Header::new(&self.daemon_instance_id, &dial.joining());
        raw.write_all(&header.line()?).await?;
        Ok(raw)
    }

    /// Makes this machine a home of its own again, because the home it dials has removed it.
    async fn leave_removed_home(self: &Arc<Self>, refusal: &Refusal) -> bool {
        let status = self.enrollment_status();
        let home = status.home_id.clone();
        let removed = refusal
            .peer
            .as_ref()
            .is_some_and(|peer| peer.home_id == home);
        if !removed || !status.is_outpost() {
            return false;
        }
        let (root, leaving) = (self.data_root.to_string_lossy().into_owned(), home.clone());
        let left = files::run(move |fs| enrollment::leave(fs, &root, &leaving)).await;
        if let Err(err) = left {
            self.logf(&format!(
                "home {home} removed this machine, but leaving it failed: {err}"
            ));
            return false;
        }
        self.logf(&format!(
            "home {home} removed this machine; it is its own home again"
        ));
        let d = self.clone();
        self.life.go("leaveRemovedHome", async move {
            if let Err(err) = d.drop_stale_copy().await {
                d.logf(&format!("drop the copy of home {home}: {err}"));
            }
        });
        true
    }

    async fn open_session_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        for session in self.store.sessions("").await {
            if self.copied_session(&session.id).await {
                continue;
            }
            names.push(match session.label.as_str() {
                "" => session.id,
                label => format!("{label} ({})", session.id),
            });
        }
        names
    }

    /// Why this machine does not join the home: it still runs sessions of its own.
    pub async fn own_sessions_refusal(&self, home: &Identity) -> Option<Refusal> {
        if !self.enrollment_status().is_home() {
            return None;
        }
        let names = self.open_session_names().await;
        if names.is_empty() {
            return None;
        }
        let detail = format!(
            "{} before it joins home {}",
            own_sessions(&names),
            home.name
        );
        Some(Refusal::new("sessions", detail))
    }

    /// Joins the home at the destination, and gives how the dial stands with what went wrong.
    async fn join_home(
        self: &Arc<Self>,
        destination: &str,
        name: &str,
    ) -> Result<ShownDial, String> {
        check_destination(destination)?;
        let mut name = name.trim().to_string();
        if name.is_empty() {
            let own = self.store.self_machine().await;
            name = own.map_err(|err| err.to_string())?.name;
        }
        if name.is_empty() {
            name = self.bridge_identity().name;
        }
        let status = self.enrollment_status();
        let current = self.machines.outpost.dial();
        if status.is_outpost() {
            match current {
                Some(dial) if status.dial == destination => {
                    dial.kick();
                    return Ok(self.home_dial_state());
                }
                current => return self.point_home_dial_at(&status, current, destination).await,
            }
        }
        let names = self.open_session_names().await;
        if !names.is_empty() {
            return Err(format!("{} before it joins a home", own_sessions(&names)));
        }
        self.stop_home_dial(current).await;
        let dial = self.start_home_dial(destination, Some(name));
        if let Err(err) = dial.outcome(self.life.ctx()).await {
            if self.enrollment_status().dial != destination {
                self.stop_home_dial(Some(dial)).await;
            }
            return Err(err.to_string());
        }
        Ok(self.home_dial_state())
    }

    /// Dials the home that this machine has at another address, and goes back to the one before when that is not it.
    async fn point_home_dial_at(
        self: &Arc<Self>,
        status: &Status,
        current: Option<Arc<HomeDial>>,
        destination: &str,
    ) -> Result<ShownDial, String> {
        self.stop_home_dial(current).await;
        let dial = self.start_home_dial(destination, None);
        let Err(err) = dial.outcome(self.life.ctx()).await else {
            return Ok(self.home_dial_state());
        };
        if self.enrollment_status().dial == destination {
            return Err(err.to_string());
        }
        self.stop_home_dial(Some(dial)).await;
        if !status.dial.is_empty() {
            self.start_home_dial(&status.dial, None);
        }
        Err(format!(
            "this machine is enrolled to home {} and {destination} did not take it: {err}; to join another home, run {{attn enrollment leave}} first",
            status.home_id
        ))
    }

    fn home_dial_state(&self) -> ShownDial {
        let (state, _, last_error) = self.outpost_settings();
        ShownDial {
            destination: self.enrollment_status().dial,
            state,
            last_error: Some(last_error).filter(|err| !err.is_empty()),
        }
    }

    async fn handle_join_home(self: Arc<Self>, _: SocketCaller, msg: JoinHomeMessage) -> Response {
        let name = msg.name.unwrap_or_default();
        match self.join_home(&msg.destination, &name).await {
            Ok(dial) => shows(dial),
            Err(err) => Response {
                ok: false,
                error: Some(err),
                ..Response::default()
            },
        }
    }

    async fn handle_home_dial_status(
        self: Arc<Self>,
        _: SocketCaller,
        _: HomeDialStatusMessage,
    ) -> Response {
        shows(self.home_dial_state())
    }
}
