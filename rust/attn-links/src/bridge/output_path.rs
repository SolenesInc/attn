use std::collections::VecDeque;

use super::bulk::BULK_CHUNK_BYTES;
use super::output_credit::OUTPUT_CHUNK_BYTES;

pub(super) type FlowId = u64;

const SECOND: f64 = 1e9;
const OUTPUT_PATH_HISTORY: i64 = 5_000_000_000;
const OUTPUT_PROBE_ROUNDS: u32 = 8;
const OUTPUT_PROBE_GAIN: f64 = 1.25;
const OUTPUT_DRAIN_GAIN: f64 = 0.75;

/// Go's zero time: before every instant that a path sees.
const NEVER: i64 = i64::MIN / 4;

/// What a flow has written and the peer has not reported read, with the instant of each write in nanoseconds.
pub(super) type Sent = VecDeque<(i64, i64)>;

/// How fast the way to the peer carries output, and how long a report takes to come back.
#[derive(Debug)]
pub(super) struct OutputPath {
    delays: VecDeque<(i64, i64)>,
    rates: VecDeque<(i64, f64)>,
    pub rate: f64,
    pub next: i64,
    ack_at: i64,
    last_ack_at: i64,
    pub learning: Option<FlowId>,
    send_at: i64,
    ack_bytes: i64,
    phase_at: i64,
    phase_started: i64,
    drained: bool,
    drain_delay: i64,
    latest: i64,
    phase: u32,
    frame: i64,
}

impl Default for OutputPath {
    fn default() -> OutputPath {
        OutputPath {
            delays: VecDeque::new(),
            rates: VecDeque::new(),
            rate: 0.0,
            next: NEVER,
            ack_at: NEVER,
            last_ack_at: NEVER,
            learning: None,
            send_at: NEVER,
            ack_bytes: 0,
            phase_at: NEVER,
            phase_started: NEVER,
            drained: false,
            drain_delay: 0,
            latest: NEVER,
            phase: 0,
            frame: 0,
        }
    }
}

/// The nanoseconds that bytes take at a rate.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "pacing math matches Go float64 arithmetic on bounded byte counts and positive rates"
)]
fn takes(bytes: i64, rate: f64) -> i64 {
    (bytes as f64 / rate * SECOND) as i64
}

#[expect(
    clippy::cast_precision_loss,
    reason = "splits whole and fractional seconds to match Go Duration::Seconds float64 precision"
)]
fn seconds(nanos: i64) -> f64 {
    let (whole, rest) = (nanos / 1_000_000_000, nanos % 1_000_000_000);
    whole as f64 + rest as f64 / SECOND
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "rate and delay math matches Go float64 arithmetic on bounded ack counts and nanosecond deltas"
)]
impl OutputPath {
    pub fn sent(&mut self, sent: &mut Sent, n: i64, now: i64) {
        sent.push_back((n, now));
        if self.rate <= 0.0 {
            return;
        }
        let mut gain = 1.0;
        if let Some((_, best)) = self.rates.front() {
            if now >= self.phase_at && (self.phase != 1 || self.drained) {
                self.phase = (self.phase + 1) % OUTPUT_PROBE_ROUNDS;
                self.phase_started = now;
                self.drained = false;
                self.drain_delay = 0;
                self.phase_at = now + self.delays[0].1 + takes(self.frame, *best);
            }
            gain = match self.phase {
                0 => OUTPUT_PROBE_GAIN,
                1 => OUTPUT_DRAIN_GAIN,
                _ => 1.0,
            };
        }
        let quantum = takes(OUTPUT_CHUNK_BYTES as i64, self.rate * gain);
        self.next = self.next.max(now - quantum) + takes(n, self.rate * gain);
    }

    #[cfg(test)]
    pub fn told(&self) -> String {
        let next = match self.next {
            NEVER => "never".into(),
            next => next.to_string(),
        };
        let learning = self.learning.map_or("none".into(), |flow| flow.to_string());
        let (rate, phase, drained) = (self.rate.to_bits(), self.phase, self.drained);
        format!("{rate:016x} {next} {phase} {drained} {learning}")
    }

    /// The peer reports n bytes of a flow read, which had that many outstanding.
    pub fn returned(&mut self, flow: FlowId, sent: &mut Sent, outstanding: i64, n: i64, now: i64) {
        let feedback = outstanding >= BULK_CHUNK_BYTES as i64;
        let (mut left, mut acknowledged) = (n, 0);
        let (mut first, mut last) = (None, NEVER);
        while left > 0
            && let Some(chunk) = sent.front_mut()
        {
            first.get_or_insert(chunk.1);
            let taken = left.min(chunk.0);
            left -= taken;
            chunk.0 -= taken;
            last = chunk.1;
            acknowledged += taken;
            if chunk.0 == 0 {
                sent.pop_front();
            }
        }
        let Some(first) = first.filter(|_| feedback) else {
            return;
        };
        if last < self.latest {
            return;
        }
        self.latest = last;
        if first > self.last_ack_at {
            self.ack_at = NEVER;
        }
        self.last_ack_at = now;
        self.frame = self.frame.max(n);
        self.ack_bytes += acknowledged;
        let old_rate = self.rate;
        self.learn(flow, first, last, now);
        if old_rate > 0.0 && self.rate > 0.0 && self.next > now {
            self.next = now + ((self.next - now) as f64 * old_rate / self.rate) as i64;
        }
    }

    fn learn(&mut self, flow: FlowId, first: i64, last: i64, now: i64) {
        let delay = now - last;
        if delay <= 0 {
            return;
        }
        if self.phase == 1 && first >= self.phase_started {
            self.drained = self.drained || (self.drain_delay > 0 && delay >= self.drain_delay);
            self.drain_delay = delay;
        }
        while self
            .delays
            .front()
            .is_some_and(|(at, _)| now - at > OUTPUT_PATH_HISTORY)
        {
            self.delays.pop_front();
        }
        while self
            .delays
            .back()
            .is_some_and(|(_, before)| *before >= delay)
        {
            self.delays.pop_back();
        }
        self.delays.push_back((now, delay));
        let base = self.delays[0].1;
        if self.ack_at == NEVER {
            if self.rates.is_empty() {
                self.rate = self.ack_bytes as f64 / seconds(delay);
                self.learning = Some(flow);
            }
            (self.ack_at, self.send_at, self.ack_bytes) = (now, last, 0);
            if self.phase_at == NEVER {
                self.phase_at = now;
            }
            return;
        }
        let elapsed = (now - self.ack_at).max(last - self.send_at);
        if elapsed >= base {
            let rate = self.ack_bytes as f64 / seconds(elapsed);
            while self
                .rates
                .front()
                .is_some_and(|(at, _)| now - at > OUTPUT_PATH_HISTORY)
            {
                self.rates.pop_front();
            }
            while self.rates.back().is_some_and(|(_, before)| *before <= rate) {
                self.rates.pop_back();
            }
            self.rates.push_back((now, rate));
            self.learning = None;
            (self.ack_at, self.send_at, self.ack_bytes) = (now, last, 0);
        }
        if let Some((_, bandwidth)) = self.rates.front() {
            let headroom = takes(OUTPUT_CHUNK_BYTES as i64 / 2, *bandwidth);
            self.rate = bandwidth * seconds(base + headroom) / seconds(delay);
        }
    }
}
