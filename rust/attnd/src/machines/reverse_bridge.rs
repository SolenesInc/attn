//! A machine that dials its home: what it says first, and what the home makes of it.

use std::sync::Arc;
use std::time::Duration;

use attn_links::bridge::{
    self, AnswerDeadline, DialConfig, Error, Identity, Pin, RETRY_TIMER, Raw, Recognized, Refusal,
    public_host_key,
};
use attn_rt::bus::Event;
use attn_rt::golang::{json, quote, tolerant_text};
use attn_rt::{CancelCtx, Clock, Lifetime, gojson, socket};
use attn_store::Machine;
use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::Notify;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::outposts::{Arrival, Dial};
use crate::daemon::facts::OUTPOST_CHANGED;
use crate::daemon::{Daemon, End, Features, Step};

// Go's own receipt: shorter than the 128 s for an outpost, because the user's app waits on this link. A wake from sleep,
// retry_home and a join dial again at once.
#[expect(dead_code, reason = "the outpost's side of a bridge is not converted")]
pub const MAX_HOME_REDIAL_DELAY: Duration = Duration::from_secs(30);

// A tripwire: a header holds a machine name.
const MAX_HEADER: usize = 4 << 10;

#[expect(dead_code, reason = "the outpost's side of a bridge is not converted")]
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
    #[expect(dead_code, reason = "the outpost's side of a bridge is not converted")]
    pub fn new(daemon_id: &str, join: &str) -> Header {
        Header {
            join: join.into(),
            daemon_id: daemon_id.into(),
            transport: TRANSPORT.into(),
        }
    }

    #[expect(dead_code, reason = "the outpost's side of a bridge is not converted")]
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
#[expect(dead_code, reason = "the outpost's side of a bridge is not converted")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redial {
    /// Somebody asked for it, or the machine slept through the wait.
    Woke,
    Due,
    Ended,
}

#[expect(dead_code, reason = "the outpost's side of a bridge is not converted")]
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
}
