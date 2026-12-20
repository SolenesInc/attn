use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, Ordering};

use attnd_bridge_transport::{
    Command, Event, KeyKind, PrivatePkcs8KeyDer, Transport, WINDOWS, answering, dialing,
};

use crate::border::{self, Buf, Filled, Reader, Writer};

struct Handle {
    busy: AtomicBool,
    broken: AtomicBool,
    transport: UnsafeCell<Transport>,
}

const DIALING: u8 = 0;
const ANSWERING: u8 = 1;

const MADE: u8 = 0;
const REFUSED: u8 = 1;

const RECEIVED: u8 = 0;
const ADMIT: u8 = 1;
const OPEN: u8 = 2;
const ACCEPT: u8 = 3;
const REJECT: u8 = 4;
const WRITE: u8 = 5;
const CLOSE_WRITE: u8 = 6;
const CLOSE: u8 = 7;
const REQUEST: u8 = 8;
const REPLY: u8 = 9;
const CONSUMED: u8 = 10;

const END: u8 = 0;
const PEER_KEY: u8 = 1;
const OPENED: u8 = 2;
const ACCEPTED: u8 = 3;
const REJECTED: u8 = 4;
const DATA: u8 = 5;
const WRITE_ROOM: u8 = 6;
const END_OF_INPUT: u8 = 7;
const CLOSED: u8 = 8;
const REQUESTED: u8 = 9;
const REPLIED: u8 = 10;
const FAILED: u8 = 11;
const WIRE: u8 = 12;
const NEED: u8 = 13;

const WANT_WIRE: u8 = 1;
const MORE_EVENTS: u8 = 1;
const WIRE_PENDING: u8 = 2;

const END_LEN: usize = 2;
const WIRE_HEADER: usize = 5;

fn key_kind(kind: u8) -> KeyKind {
    match kind {
        0 => KeyKind::MlDsa65,
        1 => KeyKind::Ed25519,
        other => panic!("a host key kind {other}"),
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn attn_bridge_new(input: *const u8, len: usize) -> Buf {
    unsafe {
        border::call(input, len, |r: &mut Reader, w: &mut Writer| {
            let made = match r.u8() {
                DIALING => {
                    let order: Vec<KeyKind> = (0..r.u32()).map(|_| key_kind(r.u8())).collect();
                    dialing(&order).and_then(|config| Transport::dialing(config, WINDOWS))
                }
                ANSWERING => {
                    let keys: Vec<PrivatePkcs8KeyDer> = (0..r.u32())
                        .map(|_| PrivatePkcs8KeyDer::from(r.bytes().to_vec()))
                        .collect();
                    answering(&keys).and_then(|config| Transport::answering(config, WINDOWS))
                }
                other => panic!("a bridge side {other}"),
            };
            match made {
                Ok(transport) => {
                    let handle = Box::new(Handle {
                        busy: AtomicBool::new(false),
                        broken: AtomicBool::new(false),
                        transport: UnsafeCell::new(transport),
                    });
                    w.u8(MADE);
                    w.u64(Box::into_raw(handle) as u64);
                    w.u32(WINDOWS.window as usize);
                }
                Err(error) => {
                    w.u8(REFUSED);
                    w.str(&error.to_string());
                }
            }
        })
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn attn_bridge_free(input: *const u8, len: usize) -> Buf {
    unsafe {
        border::call(input, len, |r: &mut Reader, _: &mut Writer| {
            drop(Box::from_raw(r.u64() as usize as *mut Handle));
        })
    }
}

const SECOND_CALLER: &str = "a second caller entered the bridge transport";

#[unsafe(no_mangle)]
unsafe extern "C" fn attn_bridge_step(
    handle: usize,
    input: *const u8,
    len: usize,
    out: *mut u8,
    cap: usize,
) -> Filled {
    let handle = unsafe { &*(handle as *const Handle) };
    if handle.busy.swap(true, Ordering::Acquire) {
        handle.broken.store(true, Ordering::Release);
        return unsafe {
            border::fill(input, len, out, cap, |_, out| {
                let mut w = Writer::new();
                w.u8(FAILED);
                w.str(SECOND_CALLER);
                w.u8(END);
                w.u8(0);
                out[..w.as_bytes().len()].copy_from_slice(w.as_bytes());
                w.as_bytes().len()
            })
        };
    }
    let filled = unsafe {
        border::fill(input, len, out, cap, |r, out| {
            let transport = &mut *handle.transport.get();
            if handle.broken.load(Ordering::Acquire) {
                transport.fail(SECOND_CALLER);
            }
            step(transport, r, out)
        })
    };
    handle.busy.store(false, Ordering::Release);
    filled
}

fn step(transport: &mut Transport, r: &mut Reader, out: &mut [u8]) -> usize {
    let want_wire = r.u8() & WANT_WIRE != 0;
    while !r.is_empty() {
        match r.u8() {
            RECEIVED => transport.receive(r.bytes()),
            tag => transport.apply(command(tag, r)),
        }
    }
    let limit = out.len() - END_LEN;
    let mut at = 0;
    while let Some(event) = transport.peek_event() {
        let mut slot = Slot {
            out: &mut out[at..limit],
            at: 0,
        };
        encode(event, &mut slot);
        if slot.at > slot.out.len() {
            if at == 0 {
                let need = slot.at + END_LEN;
                let mut slot = Slot { out, at: 0 };
                slot.u8(NEED);
                slot.u32(need);
                at = slot.at;
            }
            break;
        }
        at += slot.at;
        transport.take_event();
    }
    if want_wire && at + WIRE_HEADER < limit {
        let n = transport.wire(&mut out[at + WIRE_HEADER..limit]);
        if n > 0 {
            out[at] = WIRE;
            out[at + 1..at + WIRE_HEADER].copy_from_slice(&(n as u32).to_le_bytes());
            at += WIRE_HEADER + n;
        }
    }
    let mut flags = 0;
    if transport.peek_event().is_some() {
        flags |= MORE_EVENTS;
    }
    if transport.wants_wire() {
        flags |= WIRE_PENDING;
    }
    out[at] = END;
    out[at + 1] = flags;
    at + END_LEN
}

fn command(tag: u8, r: &mut Reader) -> Command {
    match tag {
        ADMIT => Command::Admit,
        OPEN => Command::Open {
            id: r.u64(),
            kind: r.str(),
            header: r.bytes().to_vec(),
        },
        ACCEPT => Command::Accept { id: r.u64() },
        REJECT => Command::Reject {
            id: r.u64(),
            reason: r.u8(),
            message: r.str(),
        },
        WRITE => Command::Write {
            id: r.u64(),
            data: r.bytes().to_vec(),
        },
        CLOSE_WRITE => Command::CloseWrite { id: r.u64() },
        CLOSE => Command::Close { id: r.u64() },
        REQUEST => Command::Request {
            id: r.u64(),
            name: r.str(),
            want_reply: r.u8() != 0,
            payload: r.bytes().to_vec(),
        },
        REPLY => Command::Reply {
            id: r.u64(),
            ok: r.u8() != 0,
        },
        CONSUMED => Command::Consumed {
            id: r.u64(),
            n: r.u32() as u32,
        },
        other => panic!("a bridge command {other}"),
    }
}

struct Slot<'a> {
    out: &'a mut [u8],
    at: usize,
}

impl Slot<'_> {
    fn put(&mut self, bytes: &[u8]) {
        if let Some(room) = self.out.get_mut(self.at..self.at + bytes.len()) {
            room.copy_from_slice(bytes);
        }
        self.at += bytes.len();
    }

    fn u8(&mut self, v: u8) {
        self.put(&[v]);
    }

    fn u32(&mut self, v: usize) {
        self.put(&(v as u32).to_le_bytes());
    }

    fn u64(&mut self, v: u64) {
        self.put(&v.to_le_bytes());
    }

    fn bytes(&mut self, v: &[u8]) {
        self.u32(v.len());
        self.put(v);
    }

    fn str(&mut self, v: &str) {
        self.bytes(v.as_bytes());
    }
}

fn encode(event: &Event, w: &mut Slot) {
    match event {
        Event::PeerKey(key) => {
            w.u8(PEER_KEY);
            w.bytes(key);
        }
        Event::Opened { id, kind, header } => {
            w.u8(OPENED);
            w.u64(*id);
            w.str(kind);
            w.bytes(header);
        }
        Event::Accepted { id } => {
            w.u8(ACCEPTED);
            w.u64(*id);
        }
        Event::Rejected {
            id,
            reason,
            message,
        } => {
            w.u8(REJECTED);
            w.u64(*id);
            w.u8(*reason);
            w.str(message);
        }
        Event::Data { id, data } => {
            w.u8(DATA);
            w.u64(*id);
            w.bytes(data);
        }
        Event::WriteRoom { id, n } => {
            w.u8(WRITE_ROOM);
            w.u64(*id);
            w.u32(*n as usize);
        }
        Event::EndOfInput { id } => {
            w.u8(END_OF_INPUT);
            w.u64(*id);
        }
        Event::Closed { id } => {
            w.u8(CLOSED);
            w.u64(*id);
        }
        Event::Request {
            id,
            name,
            want_reply,
            payload,
        } => {
            w.u8(REQUESTED);
            w.u64(*id);
            w.str(name);
            w.u8(*want_reply as u8);
            w.bytes(payload);
        }
        Event::Reply { id, ok } => {
            w.u8(REPLIED);
            w.u64(*id);
            w.u8(*ok as u8);
        }
        Event::Failed(why) => {
            w.u8(FAILED);
            w.str(why);
        }
    }
}

#[cfg(test)]
mod tests;
