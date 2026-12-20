use std::collections::{HashMap, VecDeque};

use rustls::pki_types::PrivatePkcs8KeyDer;
use rustls::pki_types::pem::PemObject;

use super::*;

const MLDSA65: &[u8] = include_bytes!("../testdata/mldsa65-hostkeys.pem");
const SMALL: Windows = Windows {
    window: 4096,
    packet: 1024,
};
const SEEDS: u64 = 300;
const STEPS: usize = 4000;

fn check(seed: u64, ok: bool, what: impl FnOnce() -> String) {
    assert!(ok, "seed {seed}: {}", what());
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

fn expected(id: u64, from_opener: bool, at: u64) -> u8 {
    let mut z = id.wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ at.wrapping_mul(0xbf58_476d_1ce4_e5b9)
        ^ from_opener as u64;
    z ^= z >> 29;
    z as u8
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Reader {
    Steady,
    Pauses,
    Stops,
}

struct Plan {
    opener_sends: u64,
    answerer_sends: u64,
    reject: bool,
    opener_reader: Reader,
    answerer_reader: Reader,
}

impl Plan {
    fn header(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&self.opener_sends.to_le_bytes());
        out.extend_from_slice(&self.answerer_sends.to_le_bytes());
        out.push(self.reject as u8);
        out.push(self.opener_reader as u8);
        out.push(self.answerer_reader as u8);
        out
    }

    fn parse(header: &[u8]) -> Plan {
        let reader = |b: u8| [Reader::Steady, Reader::Pauses, Reader::Stops][b as usize];
        Plan {
            opener_sends: u64::from_le_bytes(header[0..8].try_into().unwrap()),
            answerer_sends: u64::from_le_bytes(header[8..16].try_into().unwrap()),
            reject: header[16] == 1,
            opener_reader: reader(header[17]),
            answerer_reader: reader(header[18]),
        }
    }
}

struct End {
    local: bool,
    to_send: u64,
    sent: u64,
    room: u32,
    accepted: bool,
    rejected: bool,
    wrote_end: bool,
    to_receive: u64,
    received: u64,
    unread: VecDeque<u8>,
    reader: Reader,
    paused: bool,
    saw_end: bool,
    closed_here: bool,
    closed_by_peer: bool,
    awaiting_replies: VecDeque<bool>,
    requests_sent: u32,
}

impl End {
    fn done(&self) -> bool {
        self.closed_here || self.closed_by_peer || self.rejected
    }

    fn reading(&self) -> bool {
        match self.reader {
            Reader::Steady => true,
            Reader::Pauses => !self.paused,
            Reader::Stops => false,
        }
    }
}

struct Peer {
    name: &'static str,
    transport: Transport,
    ends: HashMap<u64, End>,
    opens: u64,
    pending_accepts: Vec<u64>,
    in_flight: Vec<u8>,
}

struct World {
    seed: u64,
    rng: Rng,
    peers: [Peer; 2],
    draining: bool,
}

impl World {
    fn new(seed: u64) -> World {
        let key = PrivatePkcs8KeyDer::from_pem_slice(MLDSA65).unwrap();
        let dialing = Transport::dialing(
            dialing(&[KeyKind::MlDsa65, KeyKind::Ed25519]).unwrap(),
            SMALL,
        )
        .unwrap();
        let answering = Transport::answering(answering(&[key]).unwrap(), SMALL).unwrap();
        let peer = |name, transport| Peer {
            name,
            transport,
            ends: HashMap::new(),
            opens: 0,
            pending_accepts: Vec::new(),
            in_flight: Vec::new(),
        };
        World {
            seed,
            rng: Rng(seed),
            peers: [peer("dialing", dialing), peer("answering", answering)],
            draining: false,
        }
    }

    fn apply(&mut self, side: usize, command: Command) {
        self.peers[side].transport.apply(command);
        self.events(side);
    }

    fn events(&mut self, side: usize) {
        while let Some(event) = self.peers[side].transport.take_event() {
            self.event(side, event);
        }
    }

    fn event(&mut self, side: usize, event: Event) {
        let seed = self.seed;
        let name = self.peers[side].name;
        match event {
            Event::Failed(why) => panic!("seed {seed}: {name} failed: {why}"),
            Event::PeerKey(_) => self.apply(side, Command::Admit),
            Event::Opened { id, kind, header } => {
                check(self.seed, kind == "sim", || format!("kind {kind}"));
                let plan = Plan::parse(&header);
                let end = End::new(
                    false,
                    plan.answerer_sends,
                    plan.opener_sends,
                    plan.answerer_reader,
                    SMALL.window,
                );
                self.peers[side].ends.insert(id, end);
                if plan.reject || self.rng.chance(50) {
                    self.peers[side].pending_accepts.push(id);
                } else {
                    self.accept(side, id);
                }
            }
            Event::Accepted { id } => {
                let end = self.peers[side].ends.get_mut(&id).unwrap();
                check(self.seed, end.local && !end.accepted, || {
                    format!("accepted {id} twice")
                });
                end.accepted = true;
            }
            Event::Rejected {
                id,
                reason,
                message,
            } => {
                check(self.seed, reason == 1 && message == "planned", || {
                    format!("reject {reason} {message}")
                });
                self.peers[side].ends.get_mut(&id).unwrap().rejected = true;
            }
            Event::Data { id, data } => {
                let end = self.peers[side].ends.get_mut(&id).unwrap();
                end.unread.extend(&data);
                let unread = end.unread.len();
                check(self.seed, unread <= SMALL.window as usize, || {
                    format!("{name} holds {unread} unread bytes on channel {id}")
                });
            }
            Event::WriteRoom { id, n } => {
                let end = self.peers[side].ends.get_mut(&id).unwrap();
                end.room += n;
                let room = end.room;
                check(self.seed, room <= SMALL.window, || {
                    format!("room {room} past the window")
                });
            }
            Event::EndOfInput { id } => {
                let end = self.peers[side].ends.get_mut(&id).unwrap();
                let (got, want) = (end.received + end.unread.len() as u64, end.to_receive);
                end.saw_end = true;
                check(self.seed, got == want, || {
                    format!("{name} channel {id} ended at {got} of {want} bytes")
                });
            }
            Event::Closed { id } => {
                let end = self.peers[side].ends.get_mut(&id).unwrap();
                end.closed_by_peer = true;
            }
            Event::Request {
                id,
                want_reply,
                payload,
                ..
            } => {
                if want_reply {
                    self.apply(
                        side,
                        Command::Reply {
                            id,
                            ok: payload[0] % 2 == 0,
                        },
                    );
                }
            }
            Event::Reply { id, ok } => {
                let want = self.peers[side]
                    .ends
                    .get_mut(&id)
                    .unwrap()
                    .awaiting_replies
                    .pop_front();
                check(self.seed, want == Some(ok), || {
                    format!("reply {ok} on {id}, wanted {want:?}")
                });
            }
        }
    }

    fn accept(&mut self, side: usize, id: u64) {
        let end = &self.peers[side].ends[&id];
        if end.closed_by_peer {
            return;
        }
        let header_reject = end.to_send == u64::MAX;
        if header_reject {
            self.peers[side].ends.get_mut(&id).unwrap().rejected = true;
            self.apply(
                side,
                Command::Reject {
                    id,
                    reason: 1,
                    message: "planned".into(),
                },
            );
        } else {
            self.peers[side].ends.get_mut(&id).unwrap().accepted = true;
            self.apply(side, Command::Accept { id });
        }
    }

    fn open(&mut self, side: usize) {
        let reader = |rng: &mut Rng| match rng.below(10) {
            0 => Reader::Stops,
            1..=3 => Reader::Pauses,
            _ => Reader::Steady,
        };
        let reject = self.rng.chance(10);
        let plan = Plan {
            opener_sends: self.rng.below(40_000) as u64,
            answerer_sends: if reject {
                u64::MAX
            } else {
                self.rng.below(40_000) as u64
            },
            reject,
            opener_reader: reader(&mut self.rng),
            answerer_reader: reader(&mut self.rng),
        };
        let bit = side as u64;
        let id = self.peers[side].opens << 1 | bit;
        self.peers[side].opens += 1;
        let end = End::new(
            true,
            plan.opener_sends,
            if reject { 0 } else { plan.answerer_sends },
            plan.opener_reader,
            SMALL.window,
        );
        self.peers[side].ends.insert(id, end);
        self.apply(
            side,
            Command::Open {
                id,
                kind: "sim".into(),
                header: plan.header(),
            },
        );
    }

    fn write(&mut self, side: usize, id: u64) {
        let limit = if self.draining {
            usize::MAX
        } else {
            self.rng.below(3000) + 1
        };
        let end = self.peers[side].ends.get_mut(&id).unwrap();
        if end.done() || end.wrote_end || !(end.local || end.accepted) {
            return;
        }
        let left = (end.to_send - end.sent) as usize;
        let n = left.min(end.room as usize).min(limit);
        if n > 0 {
            let data: Vec<u8> = (0..n as u64)
                .map(|i| expected(id, end.local, end.sent + i))
                .collect();
            end.sent += n as u64;
            end.room -= n as u32;
            self.apply(side, Command::Write { id, data });
        } else if left == 0 {
            end.wrote_end = true;
            self.apply(side, Command::CloseWrite { id });
        }
    }

    fn read(&mut self, side: usize, id: u64) {
        let limit = if self.draining {
            usize::MAX
        } else {
            self.rng.below(3000) + 1
        };
        let seed = self.seed;
        let end = self.peers[side].ends.get_mut(&id).unwrap();
        if !end.reading() || end.closed_here {
            return;
        }
        let n = end.unread.len().min(limit);
        for _ in 0..n {
            let byte = end.unread.pop_front().unwrap();
            let want = expected(id, !end.local, end.received);
            assert_eq!(
                byte, want,
                "seed {seed}: channel {id} byte {} out of order",
                end.received
            );
            end.received += 1;
        }
        if n > 0 {
            self.apply(side, Command::Consumed { id, n: n as u32 });
        }
    }

    fn request(&mut self, side: usize, id: u64) {
        let ok = self.rng.chance(50);
        let end = self.peers[side].ends.get_mut(&id).unwrap();
        if end.done() || !(end.local || end.accepted) || end.requests_sent > 20 {
            return;
        }
        end.requests_sent += 1;
        end.awaiting_replies.push_back(ok);
        self.apply(
            side,
            Command::Request {
                id,
                name: "sim".into(),
                want_reply: true,
                payload: vec![if ok { 0 } else { 1 }],
            },
        );
    }

    fn close_if_finished(&mut self, side: usize, id: u64) {
        let end = &self.peers[side].ends[&id];
        let finished = end.wrote_end
            && end.saw_end
            && end.unread.is_empty()
            && end.awaiting_replies.is_empty();
        if finished && !end.done() {
            self.peers[side].ends.get_mut(&id).unwrap().closed_here = true;
            self.apply(side, Command::Close { id });
        }
    }

    fn deliver(&mut self, from: usize, wire_size: usize, delivered: usize) {
        let mut buf = vec![0; wire_size];
        let n = self.peers[from].transport.wire(&mut buf);
        self.peers[from].in_flight.extend_from_slice(&buf[..n]);
        let in_flight = self.peers[from].in_flight.len();
        let bound = self.peers[from].ends.len() * 2 * SMALL.window as usize + (64 << 10);
        check(self.seed, in_flight <= bound, || {
            format!("{in_flight} bytes in flight, past {bound}")
        });
        let k = delivered.min(in_flight);
        let bytes: Vec<u8> = self.peers[from].in_flight.drain(..k).collect();
        self.peers[1 - from].transport.receive(&bytes);
        self.events(1 - from);
    }

    fn ids(&self, side: usize) -> Vec<u64> {
        let mut ids: Vec<u64> = self.peers[side].ends.keys().copied().collect();
        ids.sort();
        ids
    }

    fn random_step(&mut self) {
        let side = self.rng.below(2);
        let ids = self.ids(side);
        let pick = if ids.is_empty() {
            None
        } else {
            Some(ids[self.rng.below(ids.len())])
        };
        match (self.rng.below(100), pick) {
            (0..=2, _)
                if self.peers[side].ends.len() < 12
                    && self.peers[side].transport.carries_channels() =>
            {
                self.open(side)
            }
            (3..=27, Some(id)) => self.write(side, id),
            (28..=47, Some(id)) => self.read(side, id),
            (48..=49, Some(id)) => self.request(side, id),
            (50..=52, Some(id)) => {
                let end = self.peers[side].ends.get_mut(&id).unwrap();
                end.paused = !end.paused;
            }
            (53..=55, _) => {
                let pending = std::mem::take(&mut self.peers[side].pending_accepts);
                for id in pending {
                    self.accept(side, id);
                }
            }
            (56..=60, Some(id)) => self.close_if_finished(side, id),
            _ => {
                let size = self.rng.below(5000) + 1;
                let delivered = self.rng.below(6000);
                self.deliver(side, size, delivered);
            }
        }
    }

    fn progress_mark(&self) -> Vec<u64> {
        let mut mark = Vec::new();
        for peer in &self.peers {
            mark.push(peer.in_flight.len() as u64);
            for id in self.ids_of(peer) {
                let end = &peer.ends[&id];
                mark.extend([
                    end.sent,
                    end.received,
                    end.unread.len() as u64,
                    end.room as u64,
                    end.done() as u64,
                    end.wrote_end as u64,
                    end.accepted as u64,
                ]);
            }
        }
        mark
    }

    fn ids_of(&self, peer: &Peer) -> Vec<u64> {
        let mut ids: Vec<u64> = peer.ends.keys().copied().collect();
        ids.sort();
        ids
    }

    fn drain(&mut self) {
        self.draining = true;
        for peer in &mut self.peers {
            for end in peer.ends.values_mut() {
                end.paused = false;
            }
        }
        let mut idle = 0;
        while idle < 3 {
            let before = self.progress_mark();
            for side in 0..2 {
                let pending = std::mem::take(&mut self.peers[side].pending_accepts);
                for id in pending {
                    self.accept(side, id);
                }
                for id in self.ids(side) {
                    self.read(side, id);
                    self.write(side, id);
                    self.close_if_finished(side, id);
                }
                self.deliver(side, 1 << 20, usize::MAX);
            }
            idle = if self.progress_mark() == before {
                idle + 1
            } else {
                0
            };
        }
    }

    fn verify_finished(&self) {
        for side in 0..2 {
            let peer = &self.peers[side];
            for id in self.ids_of(peer) {
                let end = &peer.ends[&id];
                let other = &self.peers[1 - side].ends[&id];
                if end.rejected || other.rejected {
                    continue;
                }
                let stopped_here = end.reader == Reader::Stops;
                let stopped_there = other.reader == Reader::Stops;
                if !stopped_here {
                    check(
                        self.seed,
                        end.received == end.to_receive && end.saw_end,
                        || {
                            format!(
                                "{} channel {id} stalled at {} of {} bytes",
                                peer.name, end.received, end.to_receive
                            )
                        },
                    );
                }
                if !stopped_here && !stopped_there {
                    check(self.seed, end.done(), || {
                        format!("{} channel {id} never closed", peer.name)
                    });
                }
                if stopped_here {
                    check(self.seed, end.unread.len() <= SMALL.window as usize, || {
                        format!("channel {id} holds past its window")
                    });
                }
            }
        }
    }
}

impl End {
    fn new(local: bool, to_send: u64, to_receive: u64, reader: Reader, window: u32) -> End {
        End {
            local,
            to_send,
            sent: 0,
            room: window,
            accepted: false,
            rejected: false,
            wrote_end: false,
            to_receive,
            received: 0,
            unread: VecDeque::new(),
            reader,
            paused: false,
            saw_end: false,
            closed_here: false,
            closed_by_peer: false,
            awaiting_replies: VecDeque::new(),
            requests_sent: 0,
        }
    }
}

#[test]
fn every_byte_arrives_once_and_in_order_under_random_schedules() {
    for seed in 0..SEEDS {
        let mut world = World::new(seed);
        for _ in 0..STEPS {
            world.random_step();
        }
        world.drain();
        world.verify_finished();
    }
}
