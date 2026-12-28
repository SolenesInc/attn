use std::time::{Duration, SystemTime};

use attn_rt::golang;

use super::runner::{Handler, HandlerConfig, Inner};
use super::transitions::backoff;
use super::{EnqueueOptions, Error, Job, NewJob, Runner, State, Which};

pub const CRON_KEY: &str = "cron";

pub(super) struct PendingArm {
    interval: Duration,
    attempts: usize,
    retry_at: SystemTime,
    last_error: String,
}

impl Runner {
    /// Runs the kind again and again, that long after each run ended.
    pub fn register_cron(
        &self,
        kind: &str,
        interval: Duration,
        handler: Handler,
        config: HandlerConfig,
    ) -> Result<(), Error> {
        if interval.is_zero() {
            return Err(Error::Failed(format!(
                "jobs: cron interval for {kind} must be positive, got 0s"
            )));
        }
        self.queue()?
            .register(kind, handler, config, Some(interval))
    }

    /// The one entry of a cron kind, or why there is none.
    pub async fn cron_entry(&self, kind: &str) -> Result<Option<Job>, Error> {
        let queue = self.queue()?;
        if queue.cron_interval(kind).is_none() {
            return Err(Error::NotCron(kind.into()));
        }
        if let Some(why) = queue.cron_left_off(kind) {
            return Err(not_armed(kind, why));
        }
        let entry = self.get_by_key(kind, CRON_KEY).await?;
        match queue.cron_arm_error(kind) {
            Some(why) if entry.is_none() => Err(not_armed(kind, why)),
            _ => Ok(entry),
        }
    }
}

pub(super) fn not_armed(kind: &str, why: String) -> Error {
    Error::Failed(format!("jobs: cron entry for {kind} is not armed: {why}"))
}

impl Inner {
    pub(super) fn cron_interval(&self, kind: &str) -> Option<Duration> {
        self.state.lock().handlers.get(kind)?.interval
    }

    pub(super) async fn arm_cron(&self) {
        let crons: Vec<(String, Duration)> = {
            let state = self.state.lock();
            let handlers = state.handlers.iter();
            handlers
                .filter_map(|(kind, entry)| Some((kind.clone(), entry.interval?)))
                .collect()
        };
        for (kind, interval) in crons {
            match self.cron_left_off(&kind) {
                Some(why) => self.leave_cron_off(&kind, why).await,
                None => self.arm_cron_kind(kind, interval).await,
            }
        }
    }

    /// Its entry stays, dead, and arming the kind again revives it.
    async fn leave_cron_off(&self, kind: &str, why: String) {
        (self.log)(format!("jobs: CRON {kind} IS LEFT OFF: {why}"));
        let now = self.now();
        let leave = move |entry: Option<Job>| {
            let entry = entry.filter(|entry| !entry.state.terminal());
            Ok(entry.map(|entry| Job {
                state: State::Dead,
                updated_at: now,
                last_error: why,
                ..entry
            }))
        };
        let entry = Which::key(kind, CRON_KEY);
        if let Err(err) = self.store.change(entry, Box::new(leave)).await {
            (self.log)(format!("jobs: leave cron {kind} off: {err}"));
        }
    }

    async fn arm_cron_kind(&self, kind: String, interval: Duration) {
        if let Err(cause) = self.write_cron_entry(&kind, interval).await {
            self.defer_cron_arm(kind, interval, cause);
            return;
        }
        let pending = self.state.lock().pending_arms.remove(&kind);
        if let Some(pending) = pending {
            let attempts = pending.attempts;
            (self.log)(format!(
                "jobs: cron {kind} is armed after {attempts} failed attempt(s)"
            ));
        }
    }

    async fn write_cron_entry(&self, kind: &str, interval: Duration) -> Result<(), String> {
        let (now, log, name) = (self.now(), self.log.clone(), kind.to_string());
        let arm = move |existing: Option<Job>| {
            match &existing {
                Some(existing) if !existing.state.terminal() => {
                    let wait = existing.scheduled_at.duration_since(now);
                    let wait = wait.unwrap_or_default();
                    if wait <= interval {
                        return Ok(None);
                    }
                    log(format!(
                        "jobs: cron {name} was armed for {} out, past its {} interval; pulling it in",
                        golang::duration_string(golang::round(wait, Duration::from_secs(1))),
                        golang::duration_string(interval)
                    ));
                }
                Some(existing) => log(format!(
                    "jobs: cron entry for {name} was {} ({}); reviving it",
                    existing.state.as_str(),
                    existing.last_error
                )),
                None => {}
            }
            let options = EnqueueOptions {
                unique_key: CRON_KEY.into(),
                delay: interval,
                ..EnqueueOptions::default()
            };
            Ok(Some(NewJob::new(&name, options).over(existing, now)))
        };
        let entry = Which::key(kind, CRON_KEY);
        let armed = self.store.change(entry, Box::new(arm)).await;
        armed
            .map(|_| ())
            .map_err(|err| format!("write cron entry: {err}"))
    }

    fn defer_cron_arm(&self, kind: String, interval: Duration, cause: String) {
        let now = self.now();
        let (attempts, retry_at) = {
            let mut state = self.state.lock();
            let pending = state.pending_arms.entry(kind.clone());
            let pending = pending.or_insert(PendingArm {
                interval,
                attempts: 0,
                retry_at: now,
                last_error: String::new(),
            });
            pending.attempts += 1;
            pending.last_error = cause.clone();
            pending.retry_at = now + backoff(pending.attempts as i64);
            (pending.attempts, pending.retry_at)
        };
        (self.log)(format!(
            "jobs: CRON {kind} IS NOT ARMED (attempt {attempts}): {cause} — it will not fire until it is; retrying at {}",
            golang::rfc3339(retry_at)
        ));
    }

    pub(super) async fn retry_cron_arming(&self) {
        let now = self.now();
        let due: Vec<(String, Duration)> = {
            let state = self.state.lock();
            let due = state.pending_arms.iter();
            due.filter(|(_, pending)| now >= pending.retry_at)
                .map(|(kind, pending)| (kind.clone(), pending.interval))
                .collect()
        };
        for (kind, interval) in due {
            self.arm_cron_kind(kind, interval).await;
        }
    }

    fn cron_arm_error(&self, kind: &str) -> Option<String> {
        let state = self.state.lock();
        if let Some(err) = &state.start_error {
            return Some(format!("the runner did not start: {err}"));
        }
        let pending = state.pending_arms.get(kind)?;
        Some(format!(
            "arming it has failed {} time(s), last: {}",
            pending.attempts, pending.last_error
        ))
    }
}
