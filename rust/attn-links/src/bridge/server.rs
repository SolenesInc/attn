use std::path::PathBuf;
use std::sync::Arc;

use attn_rt::{BoxFuture, CancelCtx, Clock, Lifetime};
use tokio::net::UnixListener;
use tokio::sync::mpsc;

use super::channels::Handlers;
use super::conn::{AnswerDeadline, Conn, Serves};
use super::error::Error;
use super::hello::{Hello, Identity, Refusal, build_refusal, greeting, instance_refusal};
use super::hostkey::{HostKeys, host_keys};
use super::lines::Lines;
use super::raw::Raw;
use super::transport::{Channel, NewChannel, RejectReason, Transport};

pub(super) const CONTROL_CHANNEL: &str = "attn-control";

const TLS_HANDSHAKE_RECORD: u8 = 0x16;
const SSH_BANNER_FIRST_BYTE: u8 = b'S';

/// Undoes what `before_answer` did, when the home did not get the answer.
pub type Rollback = Box<dyn FnOnce(Error) -> BoxFuture<()> + Send>;

#[derive(Clone)]
pub struct ServerConfig {
    pub life: Lifetime,
    pub clock: Clock,
    pub host_key_path: PathBuf,
    pub own: Arc<dyn Fn() -> BoxFuture<Identity> + Send + Sync>,
    /// Decides on the home that dials.
    pub admit: Option<Arc<dyn Fn(Identity) -> BoxFuture<Option<Refusal>> + Send + Sync>>,
    /// Runs before the home hears that it is admitted.
    pub before_answer:
        Option<Arc<dyn Fn(Conn) -> BoxFuture<Result<Option<Rollback>, Error>> + Send + Sync>>,
    pub on_error: Option<Arc<dyn Fn(Error) + Send + Sync>>,
    pub handlers: Handlers,
}

pub type OnConn = Arc<dyn Fn(Conn) -> BoxFuture<()> + Send + Sync>;

/// Answers every home that connects, until `ctx` ends. Returns once each of their bridges has ended.
pub async fn serve(
    ctx: &CancelCtx,
    listener: UnixListener,
    cfg: ServerConfig,
    on_conn: OnConn,
) -> Result<(), Error> {
    let keys = Arc::new(host_keys(&cfg.host_key_path).await.map_err(Error::new)?);
    let (ctx, cancel) = ctx.with_cancel();
    let (serving, mut all_ended) = mpsc::channel::<()>(1);
    let ended = loop {
        let accepted = match ctx.wait(listener.accept()).await {
            Err(_) => break Ok(()),
            Ok(Err(err)) => break Err(err.into()),
            Ok(Ok((stream, _))) => Raw::unix(stream),
        };
        let (ctx, cfg, keys) = (ctx.clone(), cfg.clone(), keys.clone());
        let (on_conn, serving) = (on_conn.clone(), serving.clone());
        let life = cfg.life.clone();
        life.go("bridgeServe", async move {
            let _serving = serving;
            let served = answer_home(&ctx, accepted, &keys, &cfg, on_conn).await;
            if let (Err(err), None, Some(on_error)) = (served, ctx.err(), &cfg.on_error) {
                on_error(err);
            }
        });
    };
    drop(listener);
    cancel.cancel();
    drop(serving);
    all_ended.recv().await;
    ended
}

/// Answers the home at the other end of one connection. Returns once the bridge has ended.
pub async fn serve_conn(
    ctx: &CancelCtx,
    raw: Raw,
    cfg: ServerConfig,
    on_conn: OnConn,
) -> Result<(), Error> {
    let keys = host_keys(&cfg.host_key_path).await.map_err(Error::new)?;
    answer_home(ctx, raw, &keys, &cfg, on_conn).await
}

async fn answer_home(
    ctx: &CancelCtx,
    raw: Raw,
    keys: &HostKeys,
    cfg: &ServerConfig,
    on_conn: OnConn,
) -> Result<(), Error> {
    let control = raw.control();
    let hangs_up = async {
        ctx.done().await;
        control.close();
        std::future::pending::<()>().await;
    };
    let answered = Answering { ctx, cfg, keys };
    let served = tokio::select! {
        served = answered.serve(raw, on_conn) => served,
        () = hangs_up => Ok(()),
    };
    control.close();
    served
}

struct Answering<'a> {
    ctx: &'a CancelCtx,
    cfg: &'a ServerConfig,
    keys: &'a HostKeys,
}

/// The home at the other end, once it has said who it is.
struct Home {
    control: Arc<Channel>,
    lines: Lines,
    identity: Identity,
}

impl Answering<'_> {
    async fn serve(&self, mut raw: Raw, on_conn: OnConn) -> Result<(), Error> {
        let cfg = self.cfg;
        let raw_control = raw.control();
        let deadline = AnswerDeadline::start(&cfg.life, &cfg.clock, raw_control.clone());
        let mut first = [0];
        let handshake = |err: Error| err.within("bridge transport handshake");
        raw.read_exact(&mut first).await.map_err(handshake)?;
        match first[0] {
            TLS_HANDSHAKE_RECORD => {}
            SSH_BANNER_FIRST_BYTE => {
                return Err(handshake(Error::new(
                    "the home speaks SSH, as builds before 2026-12-21 do; update attn there",
                )));
            }
            other => {
                return Err(handshake(Error::new(format!(
                    "unexpected first byte 0x{other:02x}"
                ))));
            }
        }
        let remote = raw.remote().to_string();
        let transport = Transport::answer(&cfg.life, raw.unread(first.into()), self.keys)
            .map_err(|err| err.within("bridge transport authentication"))?;
        let mut incoming = transport.incoming().expect("the first to ask");
        let met = match self.meet(&mut incoming).await {
            Ok(home) => self.decide(home, &deadline).await,
            Err(err) => Err(err),
        };
        let (home, answer) = match met {
            Ok(met) => met,
            Err(err) => {
                transport.close();
                transport.wait().await;
                return Err(err);
            }
        };
        let peer = home.identity;
        let conn = Conn::pending(&cfg.life, &cfg.clock, self.ctx, transport, remote, peer);
        let hangs_up = async {
            conn.ctx().done().await;
            raw_control.close();
            std::future::pending::<()>().await;
        };
        let told = tokio::select! {
            told = self.tell(&conn, &home.control, &answer, deadline) => told,
            () = hangs_up => Ok(()),
        };
        if let Err(err) = told {
            conn.transport().close();
            conn.transport().wait().await;
            return Err(err);
        }
        let serves = Serves {
            handlers: cfg.handlers.clone(),
            after: None,
            incoming,
        };
        conn.start(serves, home.control, home.lines);
        on_conn(conn.clone()).await;
        conn.done().await;
        Ok(())
    }

    async fn meet(
        &self,
        incoming: &mut mpsc::UnboundedReceiver<NewChannel>,
    ) -> Result<Home, Error> {
        let control = loop {
            match incoming.recv().await {
                Some(asked) if asked.kind() == CONTROL_CHANNEL => break asked.accept().0,
                Some(other) => other.reject(
                    RejectReason::UnknownChannelType,
                    "only attn-control is supported",
                ),
                None => return Err(Error::new("bridge closed before control channel")),
            }
        };
        let control = Arc::new(control);
        let mut lines = Lines::new(control.clone());
        let line = lines.next().await;
        let hello = line.and_then(|line| Hello::read(&line));
        let hello = hello.map_err(|err| err.within("read home hello"))?;
        hello.check()?;
        match hello.refused {
            Some(refusal) => Err(refusal.into()),
            None => Ok(Home {
                control,
                lines,
                identity: hello.identity,
            }),
        }
    }

    /// The answer to a home that is taken. One that is not gets its refusal here.
    async fn decide(
        &self,
        home: Home,
        deadline: &AnswerDeadline,
    ) -> Result<(Home, Vec<u8>), Error> {
        let cfg = self.cfg;
        let mut refused = instance_refusal(&home.identity, &(cfg.own)().await);
        if let (None, Some(admit)) = (&refused, &cfg.admit) {
            refused = admit(home.identity.clone()).await;
        }
        let own = (cfg.own)().await;
        let refused = refused.or_else(|| build_refusal(&own, &home.identity));
        let answer = greeting(&own, &self.keys.ml_dsa, refused.as_ref())?;
        let Some(mut refusal) = refused else {
            return Ok((home, answer));
        };
        refusal.peer.get_or_insert(home.identity);
        let written = home.control.write(&answer).await;
        if written.is_ok() {
            deadline.restart();
            let mut rest = [0; 512];
            while matches!(home.control.read(&mut rest).await, Ok(read) if read > 0) {}
        }
        refusal.sent().await;
        written?;
        Err(refusal.into())
    }

    async fn tell(
        &self,
        conn: &Conn,
        control: &Channel,
        answer: &[u8],
        deadline: AnswerDeadline,
    ) -> Result<(), Error> {
        let mut rollback = None;
        if let Some(before_answer) = &self.cfg.before_answer {
            match before_answer(conn.clone()).await {
                Ok(undo) => rollback = undo,
                Err(err) => {
                    conn.abort(err.clone());
                    return Err(err);
                }
            }
        }
        let told = control.write(answer).await.and_then(|()| deadline.met());
        if let Err(err) = &told {
            conn.abort(err.clone());
            if let Some(rollback) = rollback {
                rollback(err.clone()).await;
            }
        }
        told
    }
}
