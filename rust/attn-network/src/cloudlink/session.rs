use std::collections::{BTreeSet, HashMap};
use std::fmt::{Display, Formatter};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use attn_rt::golang::{duration_string, round, tolerant_text};
use attn_rt::{CancelCtx, CtxError, Lifetime, clock};
use bytes::Bytes;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use tokio::sync::{Mutex as Turn, mpsc, watch};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

use super::cloud_relay::{
    FRAME_ALLOWLIST, FRAME_CLOSE, FRAME_DATA, FRAME_ERROR, FRAME_OPEN, FRAME_PRESENCE, Frame,
    Socket, decode_frame, encode_frame, read_message, socket_error,
};
use super::link::CONNECT_WITHIN;
use super::noise::{Chosen, HandshakeKind, Transport, read_claim};
use super::{Link, Pairing, Phone, PushKey, key_id};
use crate::json::{self, record};

pub const PING_TIMER: &str = "cloud-ping";

/// Stays under the contract's 20 s. A ping still unanswered at the next tick means the path is gone. The deployed Cloud Relay
/// echoed at p99 44.7 ms (s-9ywtg5).
const PING_EVERY: Duration = Duration::from_secs(15);

/// One connection to the Cloud Relay. A single task reads it and handles each frame before it reads the next.
pub(super) struct Session {
    link: Arc<Link>,
    /// Gone once the connection has ended.
    out: Turn<Option<SplitSink<Socket, Message>>>,
    pub push_silent: bool,
    ctx: CancelCtx,
    ping_unseen: AtomicBool,
    /// By the Cloud Relay's number for the phone's connection.
    phones: Mutex<HashMap<u32, Arc<PhoneConn>>>,
    serving: Lifetime,
    /// How many allowlists were sent. Held from reading a list to sending it, so the last one sent is the newest.
    allowlists: Turn<u64>,
    answers: watch::Sender<Answers>,
}

/// The Cloud Relay answers each allowlist in turn, without its number.
#[derive(Default)]
struct Answers {
    count: u64,
    refusal: Option<String>,
}

record! {
    Reported {
        code: String = "code",
        message: String = "message",
    }
}

struct PhoneConn {
    conn_id: u32,
    sign_pub: Bytes,
    opened_at: Instant,
    /// Only the reading task looks at it, one frame at a time.
    handshake: Mutex<Handshake>,
    stream: Mutex<Option<Open>>,
}

#[derive(Default)]
enum Handshake {
    #[default]
    Awaited,
    Answered(Box<Greeting>),
    Done,
}

struct Greeting {
    kind: HandshakeKind,
    pairing_id: String,
    pairing: Pairing,
    first_message_at: Instant,
    answered_at: Instant,
    transport: Transport,
}

#[derive(Clone)]
struct Open {
    phone: Phone,
    transport: Arc<Mutex<Transport>>,
    inbox: mpsc::Sender<Vec<u8>>,
    done: CancellationToken,
}

impl PhoneConn {
    fn open(&self) -> Option<Open> {
        self.stream.lock().clone()
    }

    fn end_stream(&self) {
        if let Some(open) = &*self.stream.lock() {
            open.done.cancel();
        }
    }
}

impl Session {
    pub fn new(
        link: Arc<Link>,
        socket: Socket,
        push_silent: bool,
        ctx: CancelCtx,
    ) -> (Arc<Session>, SplitStream<Socket>) {
        let (out, incoming) = socket.split();
        let session = Session {
            link,
            out: Turn::new(Some(out)),
            push_silent,
            ctx,
            ping_unseen: AtomicBool::new(false),
            phones: Mutex::default(),
            serving: Lifetime::new(),
            allowlists: Turn::new(0),
            answers: watch::Sender::default(),
        };
        (Arc::new(session), incoming)
    }

    fn logf(&self, line: &str) {
        self.link.cfg.home.logf(line);
    }

    /// Sends what `make` gives once the connection takes a message. Nothing waits between the two, so a message that was
    /// numbered or sealed is always sent, and in that order.
    async fn send_made<E: From<String>>(
        &self,
        make: impl FnOnce() -> Result<Message, E>,
    ) -> Result<(), E> {
        let sending = async {
            let mut out = self.out.lock().await;
            let out = out
                .as_mut()
                .ok_or_else(|| "the connection has ended".to_string())?;
            let ready = std::future::poll_fn(|cx| out.poll_ready_unpin(cx)).await;
            ready.map_err(|err| socket_error(&err))?;
            let message = make()?;
            out.start_send_unpin(message)
                .map_err(|err| socket_error(&err))?;
            out.flush().await.map_err(|err| socket_error(&err))?;
            Ok(())
        };
        match self.ctx.wait(sending).await {
            Err(ended) => Err(ended.to_string().into()),
            Ok(sent) => sent,
        }
    }

    pub async fn write(&self, kind: u8, conn_id: u32, payload: &[u8]) -> Result<(), String> {
        let frame = Message::Binary(encode_frame(kind, conn_id, payload));
        self.send_made(|| Ok(frame)).await
    }

    pub async fn send_allowlist(&self) -> Result<(), String> {
        self.send_numbered_allowlist().await.map(|_| ())
    }

    async fn send_numbered_allowlist(&self) -> Result<u64, String> {
        let mut sent = self.allowlists.lock().await;
        let list = json::write(&self.link.allowlist().await?)?;
        let frame = Message::Binary(encode_frame(FRAME_ALLOWLIST, 0, list.as_bytes()));
        self.send_made(|| {
            *sent += 1;
            Ok::<_, String>(frame)
        })
        .await?;
        Ok(*sent)
    }

    /// Sends the allowlist and waits for the Cloud Relay to take it.
    pub async fn allowlist_applied(&self) -> Result<(), String> {
        let number = self.send_numbered_allowlist().await?;
        let mut answers = self.answers.subscribe();
        let answered = answers.wait_for(|answers| answers.count >= number);
        #[expect(
            clippy::disallowed_methods,
            reason = "it limits an answer over a socket"
        )]
        let in_time = tokio::time::timeout(CONNECT_WITHIN, self.ctx.wait(answered));
        match in_time.await {
            Err(_) => Err(format!(
                "no answer within {}",
                duration_string(CONNECT_WITHIN)
            )),
            Ok(Err(ended)) => Err(format!("lost the Cloud Relay before it answered: {ended}")),
            Ok(Ok(Err(gone))) => Err(gone.to_string()),
            Ok(Ok(Ok(answers))) => answers.refusal.clone().map_or(Ok(()), Err),
        }
    }

    fn allowlist_answered(&self, refusal: Option<String>) {
        self.answers.send_modify(|answers| {
            answers.count += 1;
            answers.refusal = refusal;
        });
    }

    /// Reads the connection until it is lost, and answers why.
    pub async fn serve(self: &Arc<Self>, incoming: SplitStream<Socket>) -> String {
        let reading = async {
            let lost = self.read(incoming).await;
            self.ctx.cancel();
            lost
        };
        tokio::join!(reading, self.heartbeat()).0
    }

    async fn heartbeat(&self) {
        let lost = |why: String| self.ctx.cancel_cause(CtxError::Cause(why));
        let unanswered = || {
            let within = duration_string(PING_EVERY);
            lost(format!(
                "the Cloud Relay did not answer a ping within {within}"
            ));
        };
        let mut tick = clock::process().new_timer(PING_TIMER, PING_EVERY);
        loop {
            tokio::select! {
                biased;
                _ = self.ctx.done() => return,
                _ = tick.fired() => {}
            }
            tick.reset(PING_EVERY);
            if self.ping_unseen.swap(true, Ordering::AcqRel) {
                return unanswered();
            }
            let ping = self.send_made(|| Ok::<_, String>(Message::text("ping")));
            tokio::select! {
                sent = ping => if let Err(err) = sent {
                    return lost(err);
                },
                _ = tick.fired() => return unanswered(),
            }
        }
    }

    async fn read(self: &Arc<Self>, mut incoming: SplitStream<Socket>) -> String {
        loop {
            let next = match self.ctx.wait(incoming.next()).await {
                Err(ended) => return ended.to_string(),
                Ok(next) => next,
            };
            let frame = match read_message(next) {
                Ok(Message::Binary(data)) => decode_frame(&data),
                Ok(message) => {
                    if message == Message::text("pong") {
                        self.ping_unseen.store(false, Ordering::Release);
                    }
                    continue;
                }
                Err(lost) => match self.ctx.err() {
                    Some(CtxError::Cause(cause)) => return cause,
                    _ => return lost,
                },
            };
            match frame {
                Ok(frame) => self.handle(frame).await,
                Err(err) => return err,
            }
        }
    }

    fn phone(&self, conn_id: u32) -> Option<Arc<PhoneConn>> {
        self.phones.lock().get(&conn_id).cloned()
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "it times a handshake over a socket, for the log"
    )]
    async fn handle(self: &Arc<Self>, frame: Frame) {
        let Frame {
            kind,
            conn_id,
            payload,
        } = frame;
        match kind {
            FRAME_OPEN => {
                let phone = Arc::new(PhoneConn {
                    conn_id,
                    sign_pub: payload,
                    opened_at: Instant::now(),
                    handshake: Mutex::default(),
                    stream: Mutex::default(),
                });
                let replaced = self.phones.lock().insert(conn_id, phone);
                if let Some(replaced) = replaced {
                    replaced.end_stream();
                }
            }
            FRAME_DATA => {
                let Some(phone) = self.phone(conn_id) else {
                    return;
                };
                if let Err(err) = self.receive(&phone, &payload).await {
                    self.logf(&format!("cloudlink: phone connection {conn_id}: {err}"));
                    self.close(&phone).await;
                }
            }
            FRAME_CLOSE => {
                if let Some(phone) = self.phone(conn_id) {
                    self.forget(&phone);
                    phone.end_stream();
                }
            }
            FRAME_ALLOWLIST => self.allowlist_answered(None),
            FRAME_ERROR => {
                let text = tolerant_text(&payload);
                self.logf(&format!("cloudlink: the Cloud Relay reported {text}"));
                let reported: Reported = json::read_object(&payload).unwrap_or_default();
                if reported.code == "bad_allowlist" {
                    self.allowlist_answered(Some(reported.message));
                }
            }
            FRAME_PRESENCE => {}
            _ => self.logf(&format!(
                "cloudlink: the Cloud Relay sent frame type {kind}, which this home does not know"
            )),
        }
    }

    pub fn connected(&self) -> BTreeSet<Phone> {
        let phones = self.phones.lock();
        let open = phones.values().filter_map(|phone| phone.open());
        open.map(|open| open.phone).collect()
    }

    pub async fn close_phones(&self, matches: impl Fn(&Phone) -> bool) {
        let is_match = |phone: &&Arc<PhoneConn>| {
            let open = phone.open();
            open.is_some_and(|open| matches(&open.phone))
        };
        let matched: Vec<_> = self
            .phones
            .lock()
            .values()
            .filter(is_match)
            .cloned()
            .collect();
        for phone in matched {
            self.close(&phone).await;
        }
    }

    /// Ends the connection and every phone's stream, and waits until the home has finished with each.
    pub async fn end(&self) {
        self.ctx.cancel();
        let phones = std::mem::take(&mut *self.phones.lock());
        for phone in phones.values() {
            phone.end_stream();
        }
        self.out.lock().await.take();
        self.serving.end();
        self.serving.wait(|_| {}).await;
    }

    async fn receive(
        self: &Arc<Self>,
        phone: &Arc<PhoneConn>,
        payload: &[u8],
    ) -> Result<(), String> {
        let handshake = std::mem::take(&mut *phone.handshake.lock());
        let next = match handshake {
            Handshake::Awaited => self.answer(phone, payload).await?,
            Handshake::Answered(greeting) => {
                self.accept_first_message(phone, *greeting, payload).await?;
                Handshake::Done
            }
            Handshake::Done => {
                if let Some(open) = phone.open() {
                    self.deliver(&open, payload).await?;
                }
                Handshake::Done
            }
        };
        *phone.handshake.lock() = next;
        Ok(())
    }

    /// Waits until the home takes the message, so a phone cannot send faster than the home reads.
    async fn deliver(&self, open: &Open, payload: &[u8]) -> Result<(), String> {
        let opened = open.transport.lock().open(payload);
        let message = opened.map_err(|err| format!("decrypting: {err}"))?;
        tokio::select! {
            biased;
            () = open.done.cancelled() => {}
            _ = self.ctx.done() => {}
            _ = open.inbox.send(message) => {}
        }
        Ok(())
    }

    async fn answer(&self, phone: &PhoneConn, payload: &[u8]) -> Result<Handshake, String> {
        let Some((&kind, first)) = payload.split_first() else {
            return Err("an empty first message".into());
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "it times a handshake over a socket, for the log"
        )]
        let first_message_at = Instant::now();
        let kind = HandshakeKind::of(kind).ok_or_else(|| {
            format!("handshake kind {kind} is not one this home knows (3 paired, 4 pair)")
        })?;
        if matches!(
            kind,
            HandshakeKind::ClassicalPaired | HandshakeKind::ClassicalPair
        ) {
            self.leave_old_phone_app_unanswered(phone, kind, first)
                .await;
            return Ok(Handshake::Awaited);
        }
        match self.greet(phone, kind, first, first_message_at).await {
            Err(err) => {
                let _ = self.write(FRAME_DATA, phone.conn_id, &[]).await;
                Err(err)
            }
            Ok((reply, greeting)) => {
                self.write(FRAME_DATA, phone.conn_id, &reply).await?;
                Ok(Handshake::Answered(Box::new(greeting)))
            }
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "it times a handshake over a socket, for the log"
    )]
    async fn greet(
        &self,
        phone: &PhoneConn,
        kind: HandshakeKind,
        first: &[u8],
        first_message_at: Instant,
    ) -> Result<(Vec<u8>, Greeting), String> {
        let link = &self.link;
        let home = &link.cfg.identity.noise_key;
        let asked = read_claim(kind, home, &phone.sign_pub, first, &Chosen::default())?;
        let (claim, phone_id) = (asked.claim.clone(), key_id(&phone.sign_pub));
        let (secret, pairing) = if kind.is_pairing() {
            let pairing = Pairing {
                phone_id,
                phone_sign_pub: phone.sign_pub.to_vec(),
                phone_noise_pub: asked.phone_noise_pub.clone(),
                name: claim.phone_name,
                ..Pairing::default()
            };
            (link.secret_for(&claim.pairing_id)?, pairing)
        } else {
            let paired = link.pairing_of(&phone_id, &claim.profile_id, &asked.phone_noise_pub);
            (Vec::new(), paired.await?)
        };
        let answered = asked.answer(&secret, &Chosen::default())?;
        let greeting = Greeting {
            kind,
            pairing_id: claim.pairing_id,
            pairing,
            first_message_at,
            answered_at: Instant::now(),
            transport: answered.transport,
        };
        Ok((answered.reply, greeting))
    }

    async fn leave_old_phone_app_unanswered(
        &self,
        phone: &PhoneConn,
        kind: HandshakeKind,
        first: &[u8],
    ) {
        let unmarked = match self.mark_old_phone_app(phone, kind, first).await {
            Err(err) => format!("; marked nothing: {err}"),
            Ok(()) => String::new(),
        };
        self.logf(&format!(
            "cloudlink: phone connection {}: left phone {}'s classical handshake (kind {}) unanswered: its attn app predates the post-quantum handshake; update the attn app on that phone{unmarked}",
            phone.conn_id,
            key_id(&phone.sign_pub),
            kind as u8,
        ));
    }

    async fn mark_old_phone_app(
        &self,
        phone: &PhoneConn,
        kind: HandshakeKind,
        first: &[u8],
    ) -> Result<(), String> {
        let link = &self.link;
        let home = &link.cfg.identity.noise_key;
        let asked = read_claim(kind, home, &phone.sign_pub, first, &Chosen::default())?;
        if kind.is_pairing() {
            return link.refused_old_phone_app_on_pairing_code(&asked.claim.pairing_id);
        }
        let phone_id = key_id(&phone.sign_pub);
        let paired = link.pairing_of(&phone_id, &asked.claim.profile_id, &asked.phone_noise_pub);
        link.refused_old_phone_app(paired.await?.phone());
        Ok(())
    }

    async fn accept_first_message(
        self: &Arc<Self>,
        phone: &Arc<PhoneConn>,
        mut greeting: Greeting,
        payload: &[u8],
    ) -> Result<(), String> {
        let first = greeting
            .transport
            .open(payload)
            .map_err(|err| format!("decrypting the first message after the handshake: {err}"))?;
        let millis = |took| duration_string(round(took, Duration::from_millis(1)));
        self.logf(&format!(
            "cloudlink: phone {} connected with handshake kind {}; msg1 came {} after the Cloud Relay's open, the first message {} after the home's reply",
            key_id(&phone.sign_pub),
            greeting.kind as u8,
            millis(greeting.first_message_at - phone.opened_at),
            millis(greeting.answered_at.elapsed()),
        ));
        let (link, mut pairing) = (&self.link, greeting.pairing);
        let home = &link.cfg.home;
        if greeting.kind.is_pairing() {
            pairing = link
                .spend_pairing_code(&greeting.pairing_id, pairing)
                .await?;
            link.send_allowlist().await;
            home.changed();
        }
        let (inbox, messages) = mpsc::channel(1);
        let _ = inbox.try_send(first);
        let open = Open {
            phone: pairing.phone(),
            transport: Arc::new(Mutex::new(greeting.transport)),
            inbox,
            done: CancellationToken::new(),
        };
        self.open_if_still_paired(phone, &open, &pairing).await?;
        link.answered_phone_app(&open.phone);
        let push_key = home.push_key(open.phone.clone(), PushKey::fresh()).await;
        let push_key = push_key.map_err(|err| format!("the pairing's push key: {err}"))?;
        let stream = Stream {
            session: self.clone(),
            conn: phone.clone(),
            transport: open.transport,
            messages: Turn::new(messages),
            done: open.done,
        };
        let serving = home.serve(open.phone, stream, push_key);
        self.serving.go("phone", serving);
        Ok(())
    }

    /// Opens the stream before it asks whether the phone is still paired. A revocation removes the pairing and then closes
    /// open streams, so one of the two sees the other.
    async fn open_if_still_paired(
        &self,
        phone: &Arc<PhoneConn>,
        open: &Open,
        pairing: &Pairing,
    ) -> Result<(), String> {
        *phone.stream.lock() = Some(open.clone());
        let paired = self
            .link
            .find_pairing(&pairing.phone_id, &pairing.profile_id);
        paired.await?;
        let kept = self.phone(phone.conn_id);
        if kept.is_some_and(|kept| Arc::ptr_eq(&kept, phone)) {
            Ok(())
        } else {
            Err("the phone's connection closed during its handshake".into())
        }
    }

    async fn close(&self, phone: &Arc<PhoneConn>) {
        phone.end_stream();
        if self.forget(phone) {
            let _ = self.write(FRAME_CLOSE, phone.conn_id, &[]).await;
        }
    }

    fn forget(&self, phone: &Arc<PhoneConn>) -> bool {
        let mut phones = self.phones.lock();
        let kept = phones.get(&phone.conn_id);
        let is_kept = kept.is_some_and(|kept| Arc::ptr_eq(kept, phone));
        if is_kept {
            phones.remove(&phone.conn_id);
        }
        is_kept
    }
}

/// A phone's messages, for the home that serves it.
pub struct Stream {
    session: Arc<Session>,
    conn: Arc<PhoneConn>,
    transport: Arc<Mutex<Transport>>,
    messages: Turn<mpsc::Receiver<Vec<u8>>>,
    done: CancellationToken,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendError {
    Closed,
    Failed(String),
}

impl From<String> for SendError {
    fn from(why: String) -> SendError {
        SendError::Failed(why)
    }
}

impl Display for SendError {
    fn fmt(&self, to: &mut Formatter<'_>) -> std::fmt::Result {
        to.write_str(match self {
            SendError::Closed => "io: read/write on closed pipe",
            SendError::Failed(why) => why,
        })
    }
}

impl std::error::Error for SendError {}

impl Stream {
    /// The next message, or nothing once the stream has ended.
    pub async fn recv(&self) -> Option<Vec<u8>> {
        let mut messages = self.messages.lock().await;
        tokio::select! {
            biased;
            message = messages.recv() => message,
            () = self.done.cancelled() => None,
        }
    }

    pub async fn send(&self, message: &[u8]) -> Result<(), SendError> {
        let conn_id = self.conn.conn_id;
        self.session
            .send_made(|| {
                if self.done.is_cancelled() {
                    return Err(SendError::Closed);
                }
                let sealed = self.transport.lock().seal(message)?;
                Ok(Message::Binary(encode_frame(FRAME_DATA, conn_id, &sealed)))
            })
            .await
    }

    pub async fn close(&self) {
        self.session.close(&self.conn).await;
    }
}
