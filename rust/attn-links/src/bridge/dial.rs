use std::pin::pin;
use std::sync::Arc;

use attn_rt::{BoxFuture, CancelCtx, Clock, Lifetime};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::channels::Handlers;
use super::conn::{ANSWER_TIMER, ANSWER_WITHIN, Conn, Serves};
use super::error::{Error, Kind};
use super::hello::{Hello, Identity, Refusal, build_refusal, greeting, instance_refusal};
use super::hostkey::{fingerprint, handed_over_key};
use super::lines::Lines;
use super::raw::Raw;
use super::server::CONTROL_CHANNEL;
use super::transport::{Channel, NewChannel, Transport};

/// What a home writes down about an outpost to know it again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pin {
    pub host_key: String,
    pub daemon_id: String,
}

impl Pin {
    pub fn fingerprint(&self) -> String {
        fingerprint(&self.host_key)
    }
}

pub type CheckHostKey = Box<dyn FnOnce(String) -> BoxFuture<Option<Refusal>> + Send>;
pub type Recognize = Box<dyn FnOnce(String) -> BoxFuture<Result<Recognized, Refusal>> + Send>;

pub struct DialConfig {
    pub life: Lifetime,
    pub clock: Clock,
    pub conn: Raw,
    pub pin: Option<Pin>,
    pub own: Identity,
    /// Asked about the key of a peer that has no pin.
    pub check_host_key: Option<CheckHostKey>,
    pub handlers: Handlers,
    /// Channels of the peer wait until it is cancelled.
    pub handlers_after: Option<CancellationToken>,
    /// Finds the pin and the handlers by the key that the peer proves.
    pub recognize: Option<Recognize>,
    /// The key that the peer is expected to have, when it has no pin yet.
    pub claimed: String,
}

#[derive(Default)]
pub struct Recognized {
    pub pin: Option<Pin>,
    pub handlers: Handlers,
}

#[derive(Debug)]
pub struct NotDialed {
    pub err: Error,
    /// What the peer had shown of itself by then. None for a peer too old to show anything.
    pub seen: Option<Pin>,
}

struct Authenticated {
    transport: Transport,
    incoming: mpsc::UnboundedReceiver<NewChannel>,
    control: Arc<Channel>,
    lines: Lines,
    peer: Identity,
}

/// Speaks to the daemon at the other end of the connection as its home. The bridge ends with `ctx`.
pub async fn dial(ctx: &CancelCtx, mut cfg: DialConfig) -> Result<(Conn, Pin), Box<NotDialed>> {
    let (life, clock) = (cfg.life.clone(), cfg.clock.clone());
    let remote = cfg.conn.remote().to_string();
    let control = cfg.conn.control();
    let after = cfg.handlers_after.take();
    let mut seen = Some(Pin::default());
    let mut deadline = clock.new_timer(ANSWER_TIMER, ANSWER_WITHIN);
    let outcome = {
        let mut shakes = pin!(handshake(cfg, &mut seen));
        let cut = tokio::select! {
            done = &mut shakes => Ok(done),
            err = ctx.done() => Err(err.into()),
            _ = deadline.fired() => Err(Error::of(
                Kind::Timeout,
                format!("bridge to {remote}: no answer within 10s: context deadline exceeded"),
            )),
        };
        match cut {
            Ok(done) => done,
            Err(cut) => {
                control.close();
                match shakes.await {
                    Err(err) if err.refusal().is_some() => Err(err),
                    _ => Err(cut),
                }
            }
        }
    };
    let (peer, handlers) = match outcome {
        Ok(done) => done,
        Err(err) => {
            control.close();
            return Err(Box::new(NotDialed { err, seen }));
        }
    };
    let conn = Conn::pending(&life, &clock, ctx, peer.transport, remote, peer.peer);
    let serves = Serves {
        handlers,
        after,
        incoming: peer.incoming,
    };
    conn.start(serves, peer.control, peer.lines);
    Ok((conn, seen.unwrap_or_default()))
}

async fn handshake(
    cfg: DialConfig,
    seen: &mut Option<Pin>,
) -> Result<(Authenticated, Handlers), Error> {
    let DialConfig {
        life,
        conn,
        mut pin,
        own,
        check_host_key,
        mut handlers,
        recognize,
        claimed,
        ..
    } = cfg;
    let remote = conn.remote().to_string();
    let pinned = pin.as_ref().map_or(claimed, |pin| pin.host_key.clone());
    let mut unrecognized = None;
    let mut shown = String::new();
    let check = async |host_key: &str| -> Result<(), Error> {
        shown = host_key.to_string();
        if let Some(recognize) = recognize {
            match recognize(host_key.into()).await {
                Ok(recognized) => (pin, handlers) = (recognized.pin, recognized.handlers),
                Err(refusal) => unrecognized = Some(refusal),
            }
            return Ok(());
        }
        let refusal = match (&pin, check_host_key) {
            (None, Some(check)) => check(host_key.into()).await,
            (Some(pin), _) if pin.host_key != host_key => Some(Refusal::new(
                "identity",
                format!(
                    "outpost {} ({remote}) changed host key: pinned {}, received {}; if you expect that, re-pair it in Settings → Machines",
                    pin.daemon_id,
                    pin.fingerprint(),
                    fingerprint(host_key)
                ),
            )),
            _ => None,
        };
        refusal.map_or(Ok(()), |refusal| Err(refusal.into()))
    };
    let dialed = Transport::dial(&life, conn, &pinned, check).await;
    if let Some(seen) = seen {
        seen.host_key = shown;
    }
    let transport = match dialed {
        Err(err) if matches!(err.kind(), Kind::PeerSpeaksSsh) => {
            *seen = None;
            return Err(Refusal::new(
                "build",
                format!("outpost at {remote} runs an older build; choose Update in Settings → Machines at the home"),
            )
            .into());
        }
        dialed => dialed?,
    };
    let peer = Peer {
        own,
        pin,
        unrecognized,
        remote,
    };
    match peer.greet(&transport, seen).await {
        Ok((control, lines, peer)) => {
            let incoming = transport.incoming().expect("the first to ask");
            let done = Authenticated {
                transport,
                incoming,
                control,
                lines,
                peer,
            };
            Ok((done, handlers))
        }
        Err(err) => {
            transport.close();
            transport.wait().await;
            Err(err)
        }
    }
}

struct Peer {
    own: Identity,
    pin: Option<Pin>,
    unrecognized: Option<Refusal>,
    remote: String,
}

impl Peer {
    async fn greet(
        self,
        transport: &Transport,
        seen: &mut Option<Pin>,
    ) -> Result<(Arc<Channel>, Lines, Identity), Error> {
        let (control, _) = transport.open_early(CONTROL_CHANNEL, &[]);
        let control = Arc::new(control);
        let greeting = greeting(&self.own, "", self.unrecognized.as_ref())?;
        control.write(&greeting).await?;
        if let Some(refusal) = self.unrecognized {
            return Err(refusal.into());
        }
        let mut lines = Lines::new(control.clone());
        let remote = &self.remote;
        let line = lines.next().await.map_err(|err| match err.kind() {
            Kind::Closed if err.to_string() != "unexpected EOF" => err.within(&format!(
                "outpost at {remote} closed before its bridge hello; if it runs an older build, choose Update in Settings → Machines at the home"
            )),
            _ => err,
        })?;
        let answer = Hello::read(&line)?;
        answer.check()?;
        let identity = answer.identity;
        let seen = seen.get_or_insert_default();
        seen.daemon_id.clone_from(&identity.daemon_id);
        if let Some(key) = handed_over_key(&seen.host_key, &answer.host_key) {
            seen.host_key = key;
        }
        if let Some(pin) = self.pin.filter(|pin| pin.daemon_id != seen.daemon_id) {
            let detail = format!(
                "outpost at {remote} changed daemon id: pinned {}, received {}; if you expect that, re-pair it in Settings → Machines",
                pin.daemon_id, seen.daemon_id
            );
            return Err(Refusal::new("identity", detail).into());
        }
        let refusal = answer
            .refused
            .or_else(|| instance_refusal(&self.own, &identity))
            .or_else(|| build_refusal(&self.own, &identity));
        match refusal {
            Some(refusal) => Err(refusal.into()),
            None => Ok((control, lines, identity)),
        }
    }
}
