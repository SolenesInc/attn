//! The part of golang.org/x/time/rate that attn uses: a reservation of one token, and its return.

use std::time::{Duration, SystemTime};

pub struct Limiter {
    per_second: f64,
    burst: f64,
    tokens: f64,
    last: SystemTime,
    last_event: SystemTime,
}

#[derive(Debug, Clone, Copy)]
pub struct Reservation {
    time_to_act: SystemTime,
}

impl Reservation {
    pub fn delay_from(&self, now: SystemTime) -> Duration {
        self.time_to_act.duration_since(now).unwrap_or_default()
    }
}

impl Limiter {
    pub fn new(per_second: f64, burst: f64) -> Limiter {
        Limiter {
            per_second,
            burst,
            tokens: burst,
            last: SystemTime::UNIX_EPOCH,
            last_event: SystemTime::UNIX_EPOCH,
        }
    }

    fn time_for(&self, tokens: f64) -> Duration {
        Duration::from_nanos((tokens / self.per_second * 1e9) as u64)
    }

    fn tokens_at(&self, now: SystemTime) -> f64 {
        let passed = now.duration_since(self.last).unwrap_or_default();
        (self.tokens + passed.as_secs_f64() * self.per_second).min(self.burst)
    }

    pub fn reserve(&mut self, now: SystemTime) -> Reservation {
        self.tokens = self.tokens_at(now) - 1.0;
        let time_to_act = now + self.time_for((-self.tokens).max(0.0));
        (self.last, self.last_event) = (now, time_to_act);
        Reservation { time_to_act }
    }

    /// Gives back what no later reservation already counts on.
    pub fn cancel(&mut self, reservation: Reservation, now: SystemTime) {
        if reservation.time_to_act < now {
            return;
        }
        let later = self.last_event.duration_since(reservation.time_to_act);
        let restored = 1.0 - later.unwrap_or_default().as_secs_f64() * self.per_second;
        if restored <= 0.0 {
            return;
        }
        self.tokens = (self.tokens_at(now) + restored).min(self.burst);
        self.last = now;
        if reservation.time_to_act == self.last_event {
            let before = reservation.time_to_act - self.time_for(1.0);
            if before >= now {
                self.last_event = before;
            }
        }
    }
}
