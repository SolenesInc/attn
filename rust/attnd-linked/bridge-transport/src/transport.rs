use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, ErrorKind, Write};
use std::sync::Arc;

use rustls::{ClientConfig, Connection, ServerConfig};

use crate::frame::{self, Frame, Next, put, put_bytes};
use crate::{answer, dial, peer_key};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Dialing,
    Answering,
}

impl Side {
    fn bit(self) -> u64 {
        match self {
            Side::Dialing => 0,
            Side::Answering => 1,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Windows {
    pub window: u32,
    pub packet: u32,
}

/// x/crypto/ssh v0.58.0's channelWindowSize and channelMaxPacket, today's bridge (plan s-gzcmj7 F8).
pub const WINDOWS: Windows = Windows {
    window: 2 << 20,
    packet: 32 << 10,
};

/// Twice the largest frame a bridge sends: an open whose header holds bridge.MaxCallRequest (255 KiB).
pub const MAX_FRAME: usize = 512 << 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Admit,
    Open {
        id: u64,
        kind: String,
        header: Vec<u8>,
    },
    Accept {
        id: u64,
    },
    Reject {
        id: u64,
        reason: u8,
        message: String,
    },
    Write {
        id: u64,
        data: Vec<u8>,
    },
    CloseWrite {
        id: u64,
    },
    Close {
        id: u64,
    },
    Request {
        id: u64,
        name: String,
        want_reply: bool,
        payload: Vec<u8>,
    },
    Reply {
        id: u64,
        ok: bool,
    },
    Consumed {
        id: u64,
        n: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    PeerKey(Vec<u8>),
    Opened {
        id: u64,
        kind: String,
        header: Vec<u8>,
    },
    Accepted {
        id: u64,
    },
    Rejected {
        id: u64,
        reason: u8,
        message: String,
    },
    Data {
        id: u64,
        data: Vec<u8>,
    },
    WriteRoom {
        id: u64,
        n: u32,
    },
    EndOfInput {
        id: u64,
    },
    Closed {
        id: u64,
    },
    Request {
        id: u64,
        name: String,
        want_reply: bool,
        payload: Vec<u8>,
    },
    Reply {
        id: u64,
        ok: bool,
    },
    Failed(String),
}

struct Channel {
    local: bool,
    accepted: bool,
    send_room: u32,
    receive_room: u32,
    closing: bool,
    end_of_input: bool,
    end_of_output: bool,
}

pub struct Transport {
    side: Side,
    windows: Windows,
    tls: Connection,
    key_reported: bool,
    admitted: bool,
    failed: bool,
    inbound: Vec<u8>,
    outbound: Vec<u8>,
    channels: HashMap<u64, Channel>,
    opens: [u64; 2],
    events: VecDeque<Event>,
}

impl Transport {
    pub fn dialing(config: Arc<ClientConfig>, windows: Windows) -> Result<Self, rustls::Error> {
        Ok(Self::new(
            Side::Dialing,
            Connection::Client(dial(config)?),
            windows,
        ))
    }

    pub fn answering(config: Arc<ServerConfig>, windows: Windows) -> Result<Self, rustls::Error> {
        Ok(Self::new(
            Side::Answering,
            Connection::Server(answer(config)?),
            windows,
        ))
    }

    fn new(side: Side, mut tls: Connection, windows: Windows) -> Self {
        tls.set_buffer_limit(None);
        Transport {
            side,
            windows,
            tls,
            key_reported: false,
            admitted: side == Side::Answering,
            failed: false,
            inbound: Vec::new(),
            outbound: Vec::new(),
            channels: HashMap::new(),
            opens: [0, 0],
            events: VecDeque::new(),
        }
    }

    pub fn side(&self) -> Side {
        self.side
    }

    pub fn has_failed(&self) -> bool {
        self.failed
    }

    pub fn peek_event(&self) -> Option<&Event> {
        self.events.front()
    }

    pub fn take_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    pub fn receive(&mut self, mut wire: &[u8]) {
        while !wire.is_empty() && !self.failed {
            if let Err(error) = self.tls.read_tls(&mut wire) {
                return self.fail(format!("bridge TLS: {error}"));
            }
            if let Err(error) = self.tls.process_new_packets() {
                return self.fail(format!("bridge TLS: {error}"));
            }
            self.progress();
        }
    }

    pub fn apply(&mut self, command: Command) {
        if self.failed {
            return;
        }
        if let Err(why) = self.command(command) {
            self.fail(why);
        }
    }

    pub fn wants_wire(&self) -> bool {
        !self.holds_wire()
            && (self.tls.wants_write() || (!self.outbound.is_empty() && self.carries_channels()))
    }

    pub fn wire(&mut self, out: &mut [u8]) -> usize {
        if self.holds_wire() {
            return 0;
        }
        if self.carries_channels() && !self.outbound.is_empty() {
            let frames = std::mem::take(&mut self.outbound);
            if let Err(error) = self.tls.writer().write_all(&frames) {
                self.fail(format!("bridge TLS: {error}"));
            }
        }
        let mut written = 0;
        while written < out.len() && self.tls.wants_write() {
            match self.tls.write_tls(&mut &mut out[written..]) {
                Ok(0) => break,
                Ok(n) => written += n,
                Err(error) => {
                    self.fail(format!("bridge TLS: {error}"));
                    break;
                }
            }
        }
        written
    }

    pub fn fail(&mut self, why: impl Into<String>) {
        if self.failed {
            return;
        }
        self.failed = true;
        self.channels.clear();
        self.outbound.clear();
        self.events.push_back(Event::Failed(why.into()));
    }

    fn holds_wire(&self) -> bool {
        self.side == Side::Dialing && !self.admitted && !self.tls.is_handshaking()
    }

    pub(crate) fn carries_channels(&self) -> bool {
        self.admitted && !self.tls.is_handshaking() && !self.failed
    }

    fn progress(&mut self) {
        if self.tls.is_handshaking() || self.failed {
            return;
        }
        if self.side == Side::Dialing && !self.key_reported {
            self.key_reported = true;
            match peer_key(&self.tls) {
                Some(key) => self.events.push_back(Event::PeerKey(key.to_vec())),
                None => return self.fail("the answering side showed no key"),
            }
        }
        if !self.admitted {
            return;
        }
        let mut reader = self.tls.reader();
        let ended = loop {
            match reader.fill_buf() {
                Ok([]) => break true,
                Ok(chunk) => {
                    let n = chunk.len();
                    self.inbound.extend_from_slice(chunk);
                    reader.consume(n);
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => break false,
                Err(error) => return self.fail(format!("bridge TLS: {error}")),
            }
        };
        let inbound = std::mem::take(&mut self.inbound);
        let mut at = 0;
        while !self.failed {
            match frame::next(&inbound[at..], MAX_FRAME) {
                Ok(Next::Partial) => break,
                Ok(Next::Frame(frame, used)) => {
                    at += used;
                    if let Err(why) = self.frame(frame) {
                        self.fail(why);
                    }
                }
                Err(why) => self.fail(format!("the peer sent {why}")),
            }
        }
        if !self.failed {
            self.inbound = inbound;
            self.inbound.drain(..at);
        }
        if ended {
            self.fail("the peer closed the bridge");
        }
    }

    fn known(&self, id: u64) -> bool {
        (id >> 1) < self.opens[(id & 1) as usize]
    }

    fn frame(&mut self, frame: Frame) -> Result<(), String> {
        let peer = 1 - self.side.bit();
        if let Frame::Open { id, kind, header } = frame {
            if id != self.opens[peer as usize] << 1 | peer {
                return Err(format!("the peer opened channel {id} out of turn"));
            }
            self.opens[peer as usize] += 1;
            self.channels.insert(id, Channel::new(false, self.windows));
            self.events.push_back(Event::Opened {
                id,
                kind: kind.to_string(),
                header: header.to_vec(),
            });
            return Ok(());
        }
        let id = match frame {
            Frame::Open { id, .. }
            | Frame::Accept { id }
            | Frame::Reject { id, .. }
            | Frame::Data { id, .. }
            | Frame::Consumed { id, .. }
            | Frame::EndOfInput { id }
            | Frame::Close { id }
            | Frame::Request { id, .. }
            | Frame::Reply { id, .. } => id,
        };
        let window = self.windows.window;
        let Some(channel) = self.channels.get_mut(&id) else {
            return if self.known(id) {
                Ok(())
            } else {
                Err(format!("the peer named channel {id}, which never opened"))
            };
        };
        let quiet = channel.closing;
        let event = match frame {
            Frame::Open { .. } => unreachable!(),
            Frame::Accept { .. } => {
                if !channel.local || channel.accepted {
                    return Err(format!("the peer accepted channel {id} out of turn"));
                }
                channel.accepted = true;
                Event::Accepted { id }
            }
            Frame::Reject {
                reason, message, ..
            } => {
                if !channel.local || channel.accepted {
                    return Err(format!("the peer rejected channel {id} out of turn"));
                }
                self.channels.remove(&id);
                Event::Rejected {
                    id,
                    reason,
                    message: message.to_string(),
                }
            }
            Frame::Data { data, .. } => {
                if channel.end_of_input {
                    return Err(format!("the peer wrote to channel {id} after ending it"));
                }
                if data.len() > channel.receive_room as usize {
                    return Err(format!("the peer overran channel {id}'s window"));
                }
                channel.receive_room -= data.len() as u32;
                Event::Data {
                    id,
                    data: data.to_vec(),
                }
            }
            Frame::Consumed { n, .. } => {
                match channel.send_room.checked_add(n) {
                    Some(room) if room <= window => channel.send_room = room,
                    _ => {
                        return Err(format!(
                            "the peer opened channel {id}'s window past its size"
                        ));
                    }
                }
                Event::WriteRoom { id, n }
            }
            Frame::EndOfInput { .. } => {
                channel.end_of_input = true;
                Event::EndOfInput { id }
            }
            Frame::Close { .. } => {
                self.channels.remove(&id);
                if !quiet {
                    put(&mut self.outbound, frame::CLOSE, id, |_| {});
                }
                Event::Closed { id }
            }
            Frame::Request {
                name,
                want_reply,
                payload,
                ..
            } => Event::Request {
                id,
                name: name.to_string(),
                want_reply,
                payload: payload.to_vec(),
            },
            Frame::Reply { ok, .. } => Event::Reply { id, ok },
        };
        if !quiet {
            self.events.push_back(event);
        }
        Ok(())
    }

    fn command(&mut self, command: Command) -> Result<(), String> {
        if let Command::Admit = command {
            if self.side != Side::Dialing || !self.key_reported || self.admitted {
                return Err("an admit out of turn".into());
            }
            self.admitted = true;
            self.progress();
            return Ok(());
        }
        if !self.admitted || self.tls.is_handshaking() {
            return Err("a channel command before the peer's key was admitted".into());
        }
        let own = self.side.bit();
        if let Command::Open { id, kind, header } = command {
            if id != self.opens[own as usize] << 1 | own {
                return Err(format!("channel {id} opened out of turn"));
            }
            self.opens[own as usize] += 1;
            self.channels.insert(id, Channel::new(true, self.windows));
            put(&mut self.outbound, frame::OPEN, id, |out| {
                put_bytes(out, kind.as_bytes());
                put_bytes(out, &header);
            });
            return Ok(());
        }
        let id = match &command {
            Command::Admit | Command::Open { .. } => unreachable!(),
            Command::Accept { id }
            | Command::Reject { id, .. }
            | Command::Write { id, .. }
            | Command::CloseWrite { id }
            | Command::Close { id }
            | Command::Request { id, .. }
            | Command::Reply { id, .. }
            | Command::Consumed { id, .. } => *id,
        };
        let windows = self.windows;
        let Some(channel) = self.channels.get_mut(&id) else {
            return if self.known(id) {
                Ok(())
            } else {
                Err(format!("a command for channel {id}, which never opened"))
            };
        };
        let out = &mut self.outbound;
        match command {
            Command::Admit | Command::Open { .. } => unreachable!(),
            Command::Accept { .. } => {
                if channel.local || channel.accepted {
                    return Err(format!("channel {id} accepted out of turn"));
                }
                channel.accepted = true;
                put(out, frame::ACCEPT, id, |_| {});
            }
            Command::Reject {
                reason, message, ..
            } => {
                if channel.local || channel.accepted {
                    return Err(format!("channel {id} rejected out of turn"));
                }
                self.channels.remove(&id);
                put(out, frame::REJECT, id, |out| {
                    out.push(reason);
                    put_bytes(out, message.as_bytes());
                });
            }
            Command::Write { data, .. } => {
                if channel.closing || channel.end_of_output {
                    return Ok(());
                }
                if data.len() > channel.send_room as usize {
                    return Err(format!("a write past channel {id}'s window"));
                }
                channel.send_room -= data.len() as u32;
                for packet in data.chunks(windows.packet as usize) {
                    put(out, frame::DATA, id, |out| put_bytes(out, packet));
                }
            }
            Command::CloseWrite { .. } => {
                if !channel.closing && !channel.end_of_output {
                    channel.end_of_output = true;
                    put(out, frame::END_OF_INPUT, id, |_| {});
                }
            }
            Command::Close { .. } => {
                if !channel.closing {
                    channel.closing = true;
                    put(out, frame::CLOSE, id, |_| {});
                }
            }
            Command::Request {
                name,
                want_reply,
                payload,
                ..
            } => {
                if !channel.closing {
                    put(out, frame::REQUEST, id, |out| {
                        put_bytes(out, name.as_bytes());
                        out.push(want_reply as u8);
                        put_bytes(out, &payload);
                    });
                }
            }
            Command::Reply { ok, .. } => {
                if !channel.closing {
                    put(out, frame::REPLY, id, |out| out.push(ok as u8));
                }
            }
            Command::Consumed { n, .. } => {
                if channel.receive_room as u64 + n as u64 > windows.window as u64 {
                    return Err(format!("more consumed from channel {id} than it received"));
                }
                channel.receive_room += n;
                if !channel.closing {
                    put(out, frame::CONSUMED, id, |out| {
                        out.extend_from_slice(&n.to_le_bytes())
                    });
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
impl Transport {
    pub(crate) fn send_plaintext(&mut self, bytes: &[u8]) {
        self.outbound.extend_from_slice(bytes);
    }

    pub(crate) fn into_tls(self) -> Connection {
        self.tls
    }
}

impl Channel {
    fn new(local: bool, windows: Windows) -> Self {
        Channel {
            local,
            accepted: false,
            send_room: windows.window,
            receive_room: windows.window,
            closing: false,
            end_of_input: false,
            end_of_output: false,
        }
    }
}
