use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_rt::random;

use super::{BACKOFF_BASE, BACKOFF_CAP, EnqueueOptions, Failure, Job, MAX_ATTEMPTS, State, Which};

/// A job that somebody asks for. Its id is used when it becomes an entry of its own.
#[derive(Clone, Debug)]
pub struct NewJob {
    pub id: String,
    pub kind: String,
    pub options: EnqueueOptions,
}

impl NewJob {
    pub fn new(kind: &str, options: EnqueueOptions) -> NewJob {
        NewJob {
            id: random_uuid(),
            kind: kind.into(),
            options,
        }
    }

    /// The entry that it may meet. Without a key it is always one of its own.
    pub fn entry(&self) -> Which {
        match self.options.unique_key.as_str() {
            "" => Which::id(&self.id),
            key => Which::key(&self.kind, key),
        }
    }

    /// What to save, given that entry as it is now. One that runs then runs once more.
    pub fn over(self, existing: Option<Job>, now: SystemTime) -> Job {
        let NewJob { id, kind, options } = self;
        let mut job = match existing {
            None => Job {
                id,
                kind,
                unique_key: options.unique_key,
                priority: 0,
                payload: String::new(),
                result: String::new(),
                state: State::Queued,
                attempts: 0,
                max_attempts: 0,
                scheduled_at: now,
                last_error: String::new(),
                last_diagnostic: String::new(),
                created_at: now,
                updated_at: now,
                requeued: false,
                commit_guard: Arc::default(),
            },
            Some(running) if running.state == State::Running => Job {
                requeued: true,
                ..running
            },
            Some(existing) => Job {
                result: String::new(),
                ..queued_anew(existing)
            },
        };
        let delay = if options.run_now {
            Duration::ZERO
        } else {
            options.delay
        };
        job.scheduled_at = now + delay;
        job.updated_at = now;
        if !options.payload.is_empty() {
            job.payload = options.payload;
        }
        if options.priority != 0 {
            job.priority = options.priority;
        }
        if options.max_attempts != 0 {
            job.max_attempts = options.max_attempts;
        }
        job
    }
}

/// None unless it still waits, is due and has an attempt left.
pub(super) fn started(job: Job, now: SystemTime) -> Option<Job> {
    let due = job.scheduled_at <= now;
    let waits = match job.state {
        State::Queued => true,
        State::Failed => job.attempts < attempt_limit(&job),
        State::Running | State::Done | State::Dead => false,
    };
    (waits && due).then(|| Job {
        state: State::Running,
        attempts: job.attempts + 1,
        requeued: false,
        updated_at: now,
        ..job
    })
}

pub(super) fn retried(job: Job, now: SystemTime) -> Option<Job> {
    matches!(job.state, State::Failed | State::Dead).then(|| Job {
        scheduled_at: now,
        updated_at: now,
        ..queued_anew(job)
    })
}

pub(super) fn ended(job: Job, outcome: Result<String, Failure>, now: SystemTime) -> Job {
    let (result, failure) = match outcome {
        Ok(result) => (Some(result), None),
        Err(failure) => (None, Some(failure)),
    };
    let requeued = job.requeued;
    let mut job = Job {
        updated_at: now,
        last_error: failure.as_ref().map(Failure::to_string).unwrap_or_default(),
        last_diagnostic: failure.as_ref().map_or("", Failure::diagnostic).into(),
        ..job
    };
    if let Some(result) = result {
        job.result = result;
        job.state = State::Done;
    }
    if requeued {
        job.state = State::Queued;
        job.requeued = false;
        job.attempts = 0;
        return job;
    }
    match failure {
        None => job,
        Some(failure) if failure.is_not_now() => Job {
            state: State::Queued,
            scheduled_at: now + NOT_NOW_WAIT,
            ..attempt_given_back(job)
        },
        Some(_) if job.attempts >= attempt_limit(&job) => Job {
            state: State::Dead,
            scheduled_at: now,
            ..job
        },
        Some(_) => Job {
            state: State::Failed,
            scheduled_at: now + backoff(job.attempts),
            ..job
        },
    }
}

/// How a run of a cron kind ends: it waits for the next one.
pub(super) fn cron_ended(
    job: Job,
    outcome: Result<String, Failure>,
    interval: Duration,
    now: SystemTime,
) -> Job {
    let next = now + interval;
    let scheduled_at = match job.requeued {
        true => next.min(job.scheduled_at),
        false => next,
    };
    let (result, last_error, last_diagnostic) = match outcome {
        Ok(result) => (result, String::new(), String::new()),
        Err(failure) => (
            String::new(),
            failure.to_string(),
            failure.diagnostic().into(),
        ),
    };
    Job {
        state: State::Queued,
        attempts: 0,
        requeued: false,
        scheduled_at,
        updated_at: now,
        result,
        last_error,
        last_diagnostic,
        ..job
    }
}

/// A job that cannot run at all.
pub(super) fn refused(job: Job, cause: String, now: SystemTime) -> Job {
    Job {
        state: State::Dead,
        last_error: cause,
        last_diagnostic: String::new(),
        scheduled_at: now,
        updated_at: now,
        ..job
    }
}

/// A job that ran when the daemon went away.
pub(super) fn recovered(job: Job, now: SystemTime) -> Job {
    let job = match job.requeued {
        true => queued_anew(job),
        false => attempt_given_back(job),
    };
    Job {
        state: State::Queued,
        scheduled_at: now,
        updated_at: now,
        ..job
    }
}

fn attempt_given_back(job: Job) -> Job {
    Job {
        attempts: (job.attempts - 1).max(0),
        ..job
    }
}

fn queued_anew(job: Job) -> Job {
    Job {
        state: State::Queued,
        attempts: 0,
        last_error: String::new(),
        last_diagnostic: String::new(),
        requeued: false,
        ..job
    }
}

pub(super) fn attempt_limit(job: &Job) -> i64 {
    if job.max_attempts > 0 {
        job.max_attempts
    } else {
        MAX_ATTEMPTS
    }
}

const NOT_NOW_WAIT: Duration = Duration::from_mins(1);

/// How long a job waits after that many attempts.
pub(super) fn backoff(attempts: i64) -> Duration {
    let doublings = u32::try_from(attempts - 1).unwrap_or_default().min(31);
    BACKOFF_BASE.saturating_mul(1 << doublings).min(BACKOFF_CAP)
}

fn random_uuid() -> String {
    let mut bytes = random::bytes(16);
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let parts = [
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..],
    ];
    parts.join("-")
}
