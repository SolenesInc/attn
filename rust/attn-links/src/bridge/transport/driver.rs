use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use attn_rt::panics;
use attnd_bridge_transport::{Command, Event, Side, Transport};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::{Link, NewChannel, Order, RejectReason, Request, Shared, What};
use crate::bridge::error::{Error, Kind};
use crate::bridge::raw::Raw;

/// Go's receipt: a 1 GiB run over loopback filled 114 of its 215,976 socket reads of this size.
const READ_SIZE: usize = 64 << 10;
const WIRE_SIZE: usize = 64 << 10;
/// Go's receipt: a close in the middle of a bulk run drained in at most 8.5 ms through a socket that writes 2 MB/s.
const CLOSING_DRAIN: Duration = Duration::from_secs(10);

const SSH_BANNER: &[u8] = b"SSH-";

/// The one task that has the connection and the state of its channels.
pub(super) struct Driver {
    link: Arc<Link>,
    raw: Raw,
    tls: Transport,
    orders: mpsc::UnboundedReceiver<Order>,
    arrived: mpsc::UnboundedSender<NewChannel>,
    shown: Option<oneshot::Sender<Vec<u8>>>,
    channels: HashMap<u64, Arc<Shared>>,
    opens: u64,
    wire: Vec<u8>,
    sent: usize,
}

/// Why a connection carries no more.
enum Cause {
    /// Closed on this side, or the socket is gone: what was written still leaves if it can.
    Closed(Error),
    /// The peer broke the protocol, or cannot be spoken to.
    Failed(Error),
}

enum Woken {
    Received(usize),
    Wrote(Option<usize>),
    Ordered(Order),
}

fn failed(kind: Kind, why: &str) -> Cause {
    Cause::Failed(Error::of(kind, format!("bridge transport ended: {why}")))
}

fn speaks_ssh() -> Cause {
    failed(Kind::PeerSpeaksSsh, "peer speaks SSH bridge transport")
}

impl Driver {
    pub fn new(
        link: Arc<Link>,
        raw: Raw,
        tls: Transport,
        orders: mpsc::UnboundedReceiver<Order>,
        arrived: mpsc::UnboundedSender<NewChannel>,
        shown: Option<oneshot::Sender<Vec<u8>>>,
    ) -> Driver {
        Driver {
            link,
            raw,
            tls,
            orders,
            arrived,
            shown,
            channels: HashMap::new(),
            opens: 0,
            wire: Vec::new(),
            sent: 0,
        }
    }

    pub async fn run(mut self, closing: &CancellationToken) {
        let cause = self.carry(closing).await;
        let (failed, err) = match cause {
            Cause::Failed(err) => (true, err),
            Cause::Closed(err) => (false, err),
        };
        let _ = self.link.err.set(err.clone());
        self.orders.close();
        self.link.turn.close();
        let rest = if failed {
            self.wire.split_off(self.sent)
        } else {
            self.last_wire()
        };
        while let Ok(order) = self.orders.try_recv() {
            if let What::Open { channel, .. } = order.what {
                channel.end(err.clone());
            }
        }
        for channel in self.channels.values() {
            channel.end(err.clone());
        }
        self.channels.clear();
        self.shown = None;
        self.link.done.cancel();
        let Driver {
            mut raw, arrived, ..
        } = self;
        drop(arrived);
        let control = raw.control();
        let leaves = control.io(raw.write.write_all(&rest));
        #[expect(clippy::disallowed_methods, reason = "it limits a write to a socket")]
        let _ = tokio::time::timeout(CLOSING_DRAIN, leaves).await;
        control.close();
    }

    async fn carry(&mut self, closing: &CancellationToken) -> Cause {
        let mut buffer = vec![0; READ_SIZE];
        let mut banner = (self.tls.side() == Side::Dialing).then(Vec::new);
        loop {
            if let Err(cause) = self.settle() {
                return cause;
            }
            let Raw {
                read,
                write,
                control,
                ..
            } = &mut self.raw;
            let unsent = &self.wire[self.sent..];
            let writing = !unsent.is_empty();
            let woken = tokio::select! {
                () = closing.cancelled() => return Cause::Closed(Error::eof()),
                read = control.io(read.read(&mut buffer)) => match read {
                    Err(err) if banner.is_some() && matches!(err.kind(), Kind::Connection(_)) => {
                        return Cause::Closed(err);
                    }
                    Ok(0) | Err(_) => return Cause::Closed(Error::eof()),
                    Ok(count) => Woken::Received(count),
                },
                wrote = control.io(write.write(unsent)), if writing => {
                    Woken::Wrote(wrote.ok().filter(|count| *count > 0))
                }
                order = self.orders.recv(), if !writing => match order {
                    Some(order) => Woken::Ordered(order),
                    None => return Cause::Closed(Error::eof()),
                },
            };
            let done = match woken {
                Woken::Received(count) => self.received(&buffer[..count], &mut banner),
                Woken::Wrote(count) => {
                    self.sent = count.map_or(self.wire.len(), |count| self.sent + count);
                    Ok(())
                }
                Woken::Ordered(order) => self.obey(order.what),
            };
            if let Err(cause) = done {
                return cause;
            }
        }
    }

    /// The first bytes of an answer tell a peer from before the Rust transport, which speaks SSH.
    fn received(&mut self, bytes: &[u8], banner: &mut Option<Vec<u8>>) -> Result<(), Cause> {
        let Some(mut start) = banner.take() else {
            return self.receive(bytes);
        };
        start.extend_from_slice(bytes);
        if start.starts_with(SSH_BANNER) {
            return Err(speaks_ssh());
        }
        if SSH_BANNER.starts_with(&start) {
            *banner = Some(start);
            return Ok(());
        }
        self.receive(&start)
    }

    fn receive(&mut self, bytes: &[u8]) -> Result<(), Cause> {
        self.library(|tls| tls.receive(bytes))
    }

    /// A panic of the TLS library ends this bridge and not the daemon.
    fn library<T>(&mut self, call: impl FnOnce(&mut Transport) -> T) -> Result<T, Cause> {
        let tls = &mut self.tls;
        panics::catch(|| call(tls)).map_err(|why| {
            let why = format!("Rust panicked in a linked call: {why}");
            failed(Kind::Closed, &why)
        })
    }

    /// Handles all that has come of the last step, and has the next bytes ready to send.
    fn settle(&mut self) -> Result<(), Cause> {
        loop {
            while let Some(event) = self.tls.take_event() {
                self.event(event)?;
            }
            if self.sent < self.wire.len() || !self.tls.wants_wire() {
                return Ok(());
            }
            self.wire = self.next_wire()?;
        }
    }

    fn next_wire(&mut self) -> Result<Vec<u8>, Cause> {
        let mut wire = std::mem::take(&mut self.wire);
        self.sent = 0;
        wire.resize(WIRE_SIZE, 0);
        let count = self.library(|tls| tls.wire(&mut wire))?;
        wire.truncate(count);
        Ok(wire)
    }

    /// What was asked for before the close, and all that is still to send.
    fn last_wire(&mut self) -> Vec<u8> {
        while let Ok(order) = self.orders.try_recv() {
            if self.obey(order.what).is_err() {
                break;
            }
        }
        let mut rest = self.wire.split_off(self.sent);
        while self.tls.wants_wire() {
            match self.next_wire() {
                Ok(wire) if !wire.is_empty() => rest.extend_from_slice(&wire),
                _ => break,
            }
        }
        rest
    }

    fn owned(&self, channel: &Arc<Shared>) -> Option<u64> {
        let id = *channel.id.get()?;
        self.channels.contains_key(&id).then_some(id)
    }

    fn obey(&mut self, what: What) -> Result<(), Cause> {
        if let What::Open {
            channel,
            kind,
            header,
        } = what
        {
            let side = u64::from(self.tls.side() == Side::Answering);
            let id = self.opens << 1 | side;
            self.opens += 1;
            let _ = channel.id.set(id);
            self.channels.insert(id, channel);
            return self.library(|tls| tls.apply(Command::Open { id, kind, header }));
        }
        let command = match what {
            What::Admit => Some(Command::Admit),
            What::Open { .. } => None,
            What::Accept(channel) => self.owned(&channel).map(|id| Command::Accept { id }),
            What::Reject(channel, reason, message) => self.disown(&channel).map(|id| {
                let reason = reason as u8;
                Command::Reject {
                    id,
                    reason,
                    message,
                }
            }),
            What::Write(channel, data) => {
                self.owned(&channel).map(|id| Command::Write { id, data })
            }
            What::CloseWrite(channel) => self.owned(&channel).map(|id| Command::CloseWrite { id }),
            What::Close(channel) => self.disown(&channel).map(|id| Command::Close { id }),
            What::Request {
                channel,
                name,
                payload,
                reply,
            } => self.owned(&channel).map(|id| {
                let want_reply = reply.is_some();
                channel.state.lock().replies.extend(reply);
                Command::Request {
                    id,
                    name,
                    want_reply,
                    payload,
                }
            }),
            What::Reply(channel, ok) => self.owned(&channel).map(|id| Command::Reply { id, ok }),
            What::Consumed(channel, count) => self.owned(&channel).map(|id| {
                let n = u32::try_from(count).unwrap_or(u32::MAX);
                Command::Consumed { id, n }
            }),
        };
        match command {
            Some(command) => self.library(|tls| tls.apply(command)),
            None => Ok(()),
        }
    }

    fn disown(&mut self, channel: &Arc<Shared>) -> Option<u64> {
        let id = self.owned(channel)?;
        self.channels.remove(&id);
        channel.end(Error::eof());
        Some(id)
    }

    fn event(&mut self, event: Event) -> Result<(), Cause> {
        match event {
            Event::Failed(why) => return Err(failed(Kind::Closed, &why)),
            Event::PeerKey(key) => {
                if let Some(shown) = self.shown.take() {
                    let _ = shown.send(key);
                }
            }
            Event::Opened { id, kind, header } => {
                let (channel, requests) = Shared::make(&self.link);
                let _ = channel.id.set(id);
                self.channels.insert(id, channel.clone());
                let asked = Some((channel, requests));
                let _ = self.arrived.send(NewChannel {
                    kind,
                    header,
                    asked,
                });
            }
            Event::Accepted { id } => {
                if let Some(channel) = self.channels.get(&id) {
                    let opened = channel.state.lock().opened.take();
                    if let Some(opened) = opened {
                        let _ = opened.send(Ok(()));
                    }
                }
            }
            Event::Rejected {
                id,
                reason,
                message,
            } => {
                if let Some(channel) = self.channels.remove(&id) {
                    let opened = channel.state.lock().opened.take();
                    channel.end(Error::new(format!(
                        "bridge channel open rejected: {message}"
                    )));
                    if let Some(opened) = opened {
                        let _ = opened.send(Err((RejectReason::read(reason), message)));
                    }
                }
            }
            Event::Data { id, data } => self.on(id, |state| state.held.extend(data)),
            Event::WriteRoom { id, n } => self.on(id, |state| state.room += n as usize),
            Event::EndOfInput { id } => self.on(id, |state| state.ended = true),
            Event::Closed { id } => {
                if let Some(channel) = self.channels.remove(&id) {
                    channel.end(Error::eof());
                }
            }
            Event::Request {
                id,
                name,
                want_reply,
                payload,
            } => {
                if let Some(channel) = self.channels.get(&id) {
                    let request = Request {
                        name,
                        want_reply,
                        payload,
                        channel: channel.clone(),
                        replied: false,
                    };
                    let requests = channel.state.lock().requests.clone();
                    if let Some(requests) = requests {
                        let _ = requests.send(request);
                    }
                }
            }
            Event::Reply { id, ok } => {
                if let Some(channel) = self.channels.get(&id) {
                    let reply = channel.state.lock().replies.pop_front();
                    if let Some(reply) = reply {
                        let _ = reply.send(ok);
                    }
                }
            }
        }
        Ok(())
    }

    fn on(&self, id: u64, change: impl FnOnce(&mut super::State)) {
        if let Some(channel) = self.channels.get(&id) {
            channel.change(change);
        }
    }
}
