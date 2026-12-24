mod driver;

use std::collections::VecDeque;
use std::future::poll_fn;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll, Waker};

use attn_rt::Lifetime;
use attnd_bridge_transport as linked;
use parking_lot::Mutex;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::error::{Error, Kind};
use super::hostkey::{HostKeys, host_key_order, line_of_spki};
use super::raw::Raw;

const WINDOW: usize = linked::WINDOWS.window as usize;

pub(super) enum OpenError {
    Rejected {
        reason: RejectReason,
        message: String,
    },
    Ended(Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RejectReason {
    Prohibited = 1,
    ResourceShortage = 2,
    UnknownChannelType = 3,
    ConnectionFailed = 4,
}

impl RejectReason {
    fn read(code: u8) -> RejectReason {
        match code {
            1 => RejectReason::Prohibited,
            2 => RejectReason::ResourceShortage,
            3 => RejectReason::UnknownChannelType,
            _ => RejectReason::ConnectionFailed,
        }
    }
}

/// What the task that owns the connection is asked for, in the order it was asked. A write holds the one turn until that
/// task has taken it, so no writer runs ahead of the socket.
struct Order {
    what: What,
    _turn: Option<OwnedSemaphorePermit>,
}

enum What {
    Admit,
    Open {
        channel: Arc<Shared>,
        kind: String,
        header: Vec<u8>,
    },
    Accept(Arc<Shared>),
    Reject(Arc<Shared>, RejectReason, String),
    Write(Arc<Shared>, Vec<u8>),
    CloseWrite(Arc<Shared>),
    Close(Arc<Shared>),
    Request {
        channel: Arc<Shared>,
        name: String,
        payload: Vec<u8>,
        reply: Option<oneshot::Sender<bool>>,
    },
    Reply(Arc<Shared>, bool),
    Consumed(Arc<Shared>, usize),
}

/// A connection that carries channels. The first that dials or answers owns it, and closes it when dropped.
pub(super) struct Transport {
    link: Arc<Link>,
    closing: CancellationToken,
    left: CancellationToken,
    incoming: Mutex<Option<mpsc::UnboundedReceiver<NewChannel>>>,
}

struct Link {
    orders: mpsc::UnboundedSender<Order>,
    turn: Arc<Semaphore>,
    done: CancellationToken,
    err: OnceLock<Error>,
}

impl Link {
    fn order(&self, what: What) -> bool {
        self.orders.send(Order { what, _turn: None }).is_ok()
    }

    async fn ended(&self) -> Error {
        self.done.cancelled().await;
        self.err.get().cloned().unwrap_or_else(Error::eof)
    }

    async fn turn(&self) -> Result<OwnedSemaphorePermit, Error> {
        match self.turn.clone().acquire_owned().await {
            Ok(turn) => Ok(turn),
            Err(_) => Err(self.ended().await),
        }
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        self.close();
    }
}

fn setup(err: impl std::fmt::Display) -> Error {
    Error::new(format!("bridge TLS setup: {err}"))
}

impl Transport {
    /// Shows the key that the peer proves to `check`. A peer that fails it is told nothing.
    pub async fn dial(
        life: &Lifetime,
        raw: Raw,
        pinned: &str,
        check: impl AsyncFnOnce(&str) -> Result<(), Error>,
    ) -> Result<Transport, Error> {
        let config = linked::dialing(&host_key_order(pinned)).map_err(setup)?;
        let tls = linked::Transport::dialing(config, linked::WINDOWS).map_err(setup)?;
        let (shown, key) = oneshot::channel();
        let transport = Transport::start(life, raw, tls, Some(shown))?;
        let Ok(spki) = key.await else {
            let err = transport.link.ended().await;
            transport.wait().await;
            return Err(err);
        };
        let key = line_of_spki(&spki)
            .ok_or_else(|| Error::new("bridge host key: it is neither ML-DSA-65 nor Ed25519"));
        let checked = match key {
            Ok(key) => check(&key).await,
            Err(err) => Err(err),
        };
        if let Err(err) = checked {
            transport.close();
            transport.wait().await;
            return Err(err);
        }
        if !transport.link.order(What::Admit) {
            let err = transport.link.ended().await;
            transport.wait().await;
            return Err(err);
        }
        Ok(transport)
    }

    pub fn answer(life: &Lifetime, raw: Raw, keys: &HostKeys) -> Result<Transport, Error> {
        let config = linked::answering(&keys.pkcs8).map_err(setup)?;
        let tls = linked::Transport::answering(config, linked::WINDOWS).map_err(setup)?;
        Transport::start(life, raw, tls, None)
    }

    fn start(
        life: &Lifetime,
        raw: Raw,
        tls: linked::Transport,
        shown: Option<oneshot::Sender<Vec<u8>>>,
    ) -> Result<Transport, Error> {
        let (orders, ordered) = mpsc::unbounded_channel();
        let (arrived, incoming) = mpsc::unbounded_channel();
        let link = Arc::new(Link {
            orders,
            turn: Arc::new(Semaphore::new(1)),
            done: CancellationToken::new(),
            err: OnceLock::new(),
        });
        let transport = Transport {
            link: link.clone(),
            closing: CancellationToken::new(),
            left: CancellationToken::new(),
            incoming: Mutex::new(Some(incoming)),
        };
        let left = transport.left.clone().drop_guard();
        let closing = transport.closing.clone();
        let driver = driver::Driver::new(link, raw, tls, ordered, arrived, shown);
        let started = life.go("bridgeTransport", async move {
            let _left = left;
            driver.run(&closing).await;
        });
        if started {
            Ok(transport)
        } else {
            Err(Error::of(Kind::Canceled, "context canceled"))
        }
    }

    /// The channels that the peer opens. Only the first call gets them.
    pub fn incoming(&self) -> Option<mpsc::UnboundedReceiver<NewChannel>> {
        self.incoming.lock().take()
    }

    /// Opens a channel without waiting for the peer to accept it. What is written before goes with the open.
    pub fn open_early(&self, kind: &str, header: &[u8]) -> (Channel, Requests) {
        let (channel, requests, _) = self.ask_open(kind, header);
        (channel, requests)
    }

    pub async fn open(&self, kind: &str, header: &[u8]) -> Result<(Channel, Requests), OpenError> {
        let (channel, requests, opened) = self.ask_open(kind, header);
        match opened.await {
            Ok(Ok(())) => Ok((channel, requests)),
            Ok(Err((reason, message))) => Err(OpenError::Rejected { reason, message }),
            Err(_) => Err(OpenError::Ended(self.link.ended().await)),
        }
    }

    fn ask_open(&self, kind: &str, header: &[u8]) -> (Channel, Requests, Verdict) {
        let (channel, requests) = Shared::make(&self.link);
        let (tell, opened) = oneshot::channel();
        channel.state.lock().opened = Some(tell);
        let ordered = self.link.order(What::Open {
            channel: channel.clone(),
            kind: kind.into(),
            header: header.into(),
        });
        if !ordered {
            channel.end(self.link.err.get().cloned().unwrap_or_else(Error::eof));
        }
        (Channel(channel), requests, opened)
    }

    pub fn close(&self) {
        self.closing.cancel();
    }

    /// Returns once what was written before the close has left, and the connection under it is closed.
    pub async fn wait(&self) {
        self.left.cancelled().await;
    }
}

type Verdict = oneshot::Receiver<Result<(), (RejectReason, String)>>;

/// What the peer asks beside a channel's bytes. Once dropped, attn answers no to each.
pub type Requests = mpsc::UnboundedReceiver<Request>;

pub struct Request {
    pub name: String,
    pub want_reply: bool,
    pub payload: Vec<u8>,
    channel: Arc<Shared>,
    replied: bool,
}

impl Request {
    pub fn reply(mut self, ok: bool) {
        self.answer(ok);
    }

    fn answer(&mut self, ok: bool) {
        if self.want_reply && !self.replied {
            self.replied = true;
            self.channel
                .link
                .order(What::Reply(self.channel.clone(), ok));
        }
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        self.answer(false);
    }
}

struct Shared {
    link: Arc<Link>,
    id: OnceLock<u64>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    held: VecDeque<u8>,
    unreported: usize,
    room: usize,
    ended: bool,
    closed: bool,
    wrote_end: bool,
    gone: Option<Error>,
    opened: Option<oneshot::Sender<Result<(), (RejectReason, String)>>>,
    replies: VecDeque<oneshot::Sender<bool>>,
    requests: Option<mpsc::UnboundedSender<Request>>,
    waiting: Vec<Waker>,
}

impl State {
    fn writable(&self) -> bool {
        !self.closed && !self.wrote_end && self.gone.is_none()
    }

    fn wait(&mut self, cx: &Context<'_>) {
        if !self.waiting.iter().any(|waker| waker.will_wake(cx.waker())) {
            self.waiting.push(cx.waker().clone());
        }
    }
}

impl Shared {
    fn make(link: &Arc<Link>) -> (Arc<Shared>, Requests) {
        let (requests, asked) = mpsc::unbounded_channel();
        let state = State {
            room: WINDOW,
            requests: Some(requests),
            ..State::default()
        };
        let shared = Shared {
            link: link.clone(),
            id: OnceLock::new(),
            state: Mutex::new(state),
        };
        (Arc::new(shared), asked)
    }

    fn change<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        let (changed, waiting) = {
            let mut state = self.state.lock();
            (change(&mut state), std::mem::take(&mut state.waiting))
        };
        waiting.into_iter().for_each(Waker::wake);
        changed
    }

    fn end(&self, err: Error) {
        let (opened, replies, requests) = self.change(|state| {
            state.gone.get_or_insert(err);
            let replies = std::mem::take(&mut state.replies);
            (state.opened.take(), replies, state.requests.take())
        });
        drop((opened, replies, requests));
    }
}

/// One two-way stream of bytes inside a bridge. A reader and writers may use it at once. Dropping it closes it.
pub struct Channel(Arc<Shared>);

impl Drop for Channel {
    fn drop(&mut self) {
        self.close();
    }
}

impl Channel {
    /// Zero at the end of what the peer sends, and once the channel is closed.
    pub async fn read(&self, to: &mut [u8]) -> Result<usize, Error> {
        poll_fn(|cx| self.poll_read(cx, to)).await
    }

    pub fn poll_read(&self, cx: &Context<'_>, to: &mut [u8]) -> Poll<Result<usize, Error>> {
        self.poll_take(cx, to.len(), |held, count| {
            let mut at = 0;
            while at < count {
                let (first, _) = held.as_slices();
                let taken = first.len().min(count - at);
                to[at..at + taken].copy_from_slice(&first[..taken]);
                held.drain(..taken);
                at += taken;
            }
        })
    }

    /// Appends what has arrived, at most that much.
    pub(super) async fn read_onto(&self, to: &mut Vec<u8>, most: usize) -> Result<usize, Error> {
        poll_fn(|cx| self.poll_take(cx, most, |held, count| to.extend(held.drain(..count)))).await
    }

    fn poll_take(
        &self,
        cx: &Context<'_>,
        most: usize,
        take: impl FnOnce(&mut VecDeque<u8>, usize),
    ) -> Poll<Result<usize, Error>> {
        let shared = &self.0;
        let mut state = shared.state.lock();
        let count = state.held.len().min(most);
        if count == 0 && most > 0 {
            if state.gone.is_none() && !state.ended && !state.closed {
                state.wait(cx);
                return Poll::Pending;
            }
            return Poll::Ready(match &state.gone {
                Some(gone) if !gone.is_eof() => Err(gone.clone()),
                _ => Ok(0),
            });
        }
        take(&mut state.held, count);
        state.unreported += count;
        if state.unreported >= WINDOW / 2 {
            let consumed = std::mem::take(&mut state.unreported);
            shared.link.order(What::Consumed(shared.clone(), consumed));
        }
        Poll::Ready(Ok(count))
    }

    /// Returns once everything is on its way, behind what was written before. Dropped midway, a part of it has gone.
    pub async fn write(&self, mut data: &[u8]) -> Result<(), Error> {
        let shared = &self.0;
        while !data.is_empty() {
            poll_fn(|cx| self.poll_room(cx)).await?;
            let turn = shared.link.turn().await?;
            let count = self.take_room(data.len())?;
            let order = Order {
                what: What::Write(shared.clone(), data[..count].into()),
                _turn: Some(turn),
            };
            if shared.link.orders.send(order).is_err() {
                return Err(shared.link.ended().await);
            }
            data = &data[count..];
        }
        Ok(())
    }

    /// Zero when another writer was faster.
    fn take_room(&self, most: usize) -> Result<usize, Error> {
        let mut state = self.0.state.lock();
        if !state.writable() {
            return Err(Error::eof());
        }
        let count = state.room.min(most);
        state.room -= count;
        Ok(count)
    }

    fn poll_room(&self, cx: &Context<'_>) -> Poll<Result<(), Error>> {
        let mut state = self.0.state.lock();
        if !state.writable() {
            return Poll::Ready(Err(Error::eof()));
        }
        if state.room > 0 {
            return Poll::Ready(Ok(()));
        }
        state.wait(cx);
        Poll::Pending
    }

    /// The peer reads the end after what was written.
    pub fn close_write(&self) {
        let ends = self.0.change(|state| {
            let ends = state.writable();
            state.wrote_end |= ends;
            ends
        });
        if ends {
            self.0.link.order(What::CloseWrite(self.0.clone()));
        }
    }

    /// What was written before still leaves.
    pub fn close(&self) {
        let closes = self
            .0
            .change(|state| !std::mem::replace(&mut state.closed, true));
        if closes {
            self.0.link.order(What::Close(self.0.clone()));
        }
    }

    pub async fn notify(&self, name: &str, payload: &[u8]) -> Result<(), Error> {
        self.request(name, payload, None).await
    }

    /// `notify` for what the peer's own sending bounds: it takes its place behind what was written, and does not wait.
    pub(super) fn tell(&self, name: &str, payload: &[u8]) {
        self.0.link.order(What::Request {
            channel: self.0.clone(),
            name: name.into(),
            payload: payload.into(),
            reply: None,
        });
    }

    /// Waits for the peer's yes or no.
    pub async fn ask(&self, name: &str, payload: &[u8]) -> Result<bool, Error> {
        let (reply, replied) = oneshot::channel();
        self.request(name, payload, Some(reply)).await?;
        match replied.await {
            Ok(ok) => Ok(ok),
            Err(_) => Err(self.0.link.err.get().cloned().unwrap_or_else(Error::eof)),
        }
    }

    async fn request(
        &self,
        name: &str,
        payload: &[u8],
        reply: Option<oneshot::Sender<bool>>,
    ) -> Result<(), Error> {
        let link = &self.0.link;
        let order = Order {
            _turn: Some(link.turn().await?),
            what: What::Request {
                channel: self.0.clone(),
                name: name.into(),
                payload: payload.into(),
                reply,
            },
        };
        match link.orders.send(order) {
            Ok(()) => Ok(()),
            Err(_) => Err(link.ended().await),
        }
    }
}

/// A channel that the peer asks for. Dropped without an answer, it is rejected.
pub struct NewChannel {
    kind: String,
    header: Vec<u8>,
    asked: Option<(Arc<Shared>, Requests)>,
}

impl NewChannel {
    pub fn kind(&self) -> &str {
        &self.kind
    }

    pub fn header(&self) -> &[u8] {
        &self.header
    }

    pub fn accept(mut self) -> (Channel, Requests) {
        let (channel, requests) = self.asked.take().expect("a new channel is answered once");
        channel.link.order(What::Accept(channel.clone()));
        (Channel(channel), requests)
    }

    pub fn reject(mut self, reason: RejectReason, message: impl Into<String>) {
        self.refuse(reason, message.into());
    }

    fn refuse(&mut self, reason: RejectReason, message: String) {
        if let Some((channel, _)) = self.asked.take() {
            channel.state.lock().closed = true;
            let link = channel.link.clone();
            link.order(What::Reject(channel, reason, message));
        }
    }
}

impl Drop for NewChannel {
    fn drop(&mut self) {
        self.refuse(
            RejectReason::ConnectionFailed,
            "nothing took the channel".into(),
        );
    }
}
