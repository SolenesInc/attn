use std::collections::HashMap;
use std::time::{Duration, SystemTime};

use attn_git::Result;
use attn_machine::machinehealth::DISK_FREE;
use attn_rt::BoxFuture;
use attn_store::WORKTREE_SWEEP_SCHEDULED;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

// Work this recent stays on disk even when its volume runs low on space. Receipt (s-gapd6w, 2026-12-16): over 311 returns to
// 147 worktrees in Claude Code transcripts from 2026-11-04 to 2026-12-16, p95 of the idle time before a return was 3.4 days;
// 5.8% of returns came after more than 3 days and none after more than 14.
pub const RECENT_USE_FLOOR: Duration = DAY.saturating_mul(3);

// The free space that bringing a removed worktree back needs above DISK_FREE. Receipt (s-gapd6w, 2026-12-16): an attn
// checkout is 77 MB, its pnpm install 32 MB and a cold cargo build of cli/ 585 MB; DISK_FREE's receipt counts 1.7 GB for a
// cold build of attn on the Mac.
const RETURN_RESERVE: u64 = 2_000_000_000;

pub const LOW_SPACE: u64 = DISK_FREE as u64 + RETURN_RESERVE;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RemovalAction {
    #[default]
    Keep,
    Idle,
    LowSpace,
}

impl RemovalAction {
    pub fn as_str(self) -> &'static str {
        match self {
            RemovalAction::Keep => "keep",
            RemovalAction::Idle => "idle",
            RemovalAction::LowSpace => "low_space",
        }
    }
}

/// A reason why a worktree stays, with the sweep status it records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeHold {
    pub status: &'static str,
    pub why: String,
}

pub struct RemovalCandidate {
    pub path: String,
    pub volume: String,
    /// None when it is unknown.
    pub last_use: Option<SystemTime>,
    pub holds: Vec<WorktreeHold>,
    /// Its size on disk. Asked only when the answer decides something.
    pub measure: Box<dyn Fn() -> BoxFuture<Result<i64>> + Send + Sync>,
}

#[derive(Debug, Clone, Default)]
pub struct RemovalDecision {
    pub path: String,
    pub action: RemovalAction,
    pub status: &'static str,
    pub reasons: Vec<String>,
    pub last_use: Option<SystemTime>,
    pub eligible_at: Option<SystemTime>,
    /// None when it was not measured.
    pub reclaimable: Option<i64>,
}

impl RemovalDecision {
    async fn measure(&mut self, candidate: &RemovalCandidate) -> Option<i64> {
        match (candidate.measure)().await {
            Ok(size) => self.reclaimable = Some(size),
            Err(err) => self
                .reasons
                .push(format!("its size could not be measured: {err}")),
        }
        self.reclaimable
    }
}

/// How long ago, which is less than nothing for a time to come.
fn idle_since(now: SystemTime, last_use: SystemTime) -> (bool, Duration) {
    match now.duration_since(last_use) {
        Ok(idle) => (true, idle),
        Err(ahead) => (false, ahead.duration()),
    }
}

fn at_least((past, idle): (bool, Duration), window: Duration) -> bool {
    past && idle >= window
}

/// `free` has the free bytes of each volume that could be read.
pub async fn plan_worktree_removals(
    candidates: &[RemovalCandidate],
    mut free: HashMap<String, u64>,
    now: SystemTime,
    idle_window: Duration,
) -> Vec<RemovalDecision> {
    let mut early = Vec::new();
    let mut decisions = Vec::with_capacity(candidates.len());
    for (i, candidate) in candidates.iter().enumerate() {
        let mut decision = RemovalDecision {
            path: candidate.path.clone(),
            last_use: candidate.last_use,
            ..RemovalDecision::default()
        };
        if let Some(first) = candidate.holds.first() {
            decision.status = first.status;
            let holds = candidate.holds.iter();
            decision.reasons = holds.map(|hold| hold.why.clone()).collect();
        } else if let Some(last_use) = candidate.last_use {
            let idle = idle_since(now, last_use);
            let (idle_for, window) = (days(idle), days((true, idle_window)));
            if at_least(idle, idle_window) {
                decision.action = RemovalAction::Idle;
                decision.reasons = vec![format!("idle {idle_for}, past the {window} idle window")];
            } else {
                decision.status = WORKTREE_SWEEP_SCHEDULED;
                decision.eligible_at = Some(last_use + idle_window);
                decision.reasons =
                    vec![format!("used {idle_for} ago; the idle window is {window}")];
                if at_least(idle, RECENT_USE_FLOOR) {
                    early.push((last_use, i));
                }
            }
        } else {
            decision.reasons = vec!["when it was last used is unknown".into()];
        }
        decisions.push(decision);
    }
    for (decision, candidate) in decisions.iter_mut().zip(candidates) {
        if decision.action != RemovalAction::Idle {
            continue;
        }
        if let Some(size) = decision.measure(candidate).await
            && let Some(free) = free.get_mut(&candidate.volume)
        {
            *free = free.wrapping_add(size as u64);
        }
    }
    early.sort_by_key(|(last_use, _)| *last_use);
    for (last_use, i) in early {
        let (decision, candidate) = (&mut decisions[i], &candidates[i]);
        let Some(free) = free.get_mut(&candidate.volume) else {
            decision.reasons.push(
                "free space on its volume is unknown, so only the idle window applies".into(),
            );
            continue;
        };
        if *free >= LOW_SPACE {
            continue;
        }
        let Some(size) = decision.measure(candidate).await else {
            continue;
        };
        decision.action = RemovalAction::LowSpace;
        decision.eligible_at = None;
        decision.reasons = vec![format!(
            "idle {} while its volume has {} free, under {}",
            days(idle_since(now, last_use)),
            space_gb(*free),
            space_gb(LOW_SPACE)
        )];
        *free = free.wrapping_add(size as u64);
    }
    for (decision, candidate) in decisions.iter_mut().zip(candidates) {
        let recent = candidate
            .last_use
            .is_some_and(|last_use| !at_least(idle_since(now, last_use), RECENT_USE_FLOOR));
        let low = free
            .get(&candidate.volume)
            .is_some_and(|free| *free < LOW_SPACE);
        if decision.action == RemovalAction::Keep && recent && candidate.holds.is_empty() && low {
            decision.reasons.push(format!(
                "used within {}, so it stays even while space is low",
                days((true, RECENT_USE_FLOOR))
            ));
        }
    }
    decisions
}

/// Go's idleDays of now.Sub(since).
pub fn idle_days(now: SystemTime, since: SystemTime) -> String {
    days(idle_since(now, since))
}

/// Whether the worktree goes when nothing in it keeps it.
pub fn may_go(
    candidate: &RemovalCandidate,
    free: &HashMap<String, u64>,
    now: SystemTime,
    idle_window: Duration,
) -> bool {
    let Some(last_use) = candidate.last_use.filter(|_| candidate.holds.is_empty()) else {
        return false;
    };
    let idle = idle_since(now, last_use);
    let low = free
        .get(&candidate.volume)
        .is_some_and(|free| *free < LOW_SPACE);
    at_least(idle, idle_window) || (at_least(idle, RECENT_USE_FLOOR) && low)
}

fn days((past, idle): (bool, Duration)) -> String {
    match idle.as_secs() / DAY.as_secs() {
        0 => "0 days".into(),
        1 if past => "1 day".into(),
        n if past => format!("{n} days"),
        n => format!("-{n} days"),
    }
}

pub fn space_gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

#[cfg(test)]
mod tests {
    use attn_git::Error;
    use attn_rt::golang::parse_rfc3339;
    use attn_store::WORKTREE_SWEEP_KEPT_DIRTY;
    use serde::Deserialize;

    use super::*;

    #[derive(Deserialize)]
    struct Plan {
        name: String,
        window: u64,
        free: HashMap<String, u64>,
        cases: Vec<Case>,
        answers: Vec<Answer>,
    }

    #[derive(Deserialize)]
    #[serde(default)]
    #[derive(Default)]
    struct Case {
        idle: i64,
        unknown: bool,
        volume: String,
        holds: Vec<String>,
        size: i64,
        fails: String,
    }

    #[derive(Debug, Default, PartialEq, Deserialize)]
    #[serde(default)]
    struct Answer {
        action: String,
        status: String,
        reasons: Vec<String>,
        eligible_in: u64,
        reclaimable: i64,
        measured: bool,
    }

    fn before(now: SystemTime, idle: i64) -> SystemTime {
        let by = Duration::from_nanos(idle.unsigned_abs());
        if idle < 0 { now + by } else { now - by }
    }

    #[tokio::test]
    async fn removals_are_planned_as_go_plans_them() {
        let plans: Vec<Plan> =
            serde_json::from_str(include_str!("../../testdata/worktree_removals.json")).unwrap();
        let now = parse_rfc3339("2026-12-25T12:00:00Z").unwrap();
        for plan in plans {
            let cases = plan.cases.into_iter().map(|case| RemovalCandidate {
                path: String::new(),
                volume: case.volume,
                last_use: (!case.unknown).then(|| before(now, case.idle)),
                holds: (case.holds.into_iter())
                    .map(|why| WorktreeHold {
                        status: WORKTREE_SWEEP_KEPT_DIRTY,
                        why,
                    })
                    .collect(),
                measure: Box::new(move || {
                    let size = match case.fails.as_str() {
                        "" => Ok(case.size),
                        why => Err(Error::new(why)),
                    };
                    Box::pin(async move { size })
                }),
            });
            let cases: Vec<_> = cases.collect();
            let window = Duration::from_nanos(plan.window);
            let planned = plan_worktree_removals(&cases, plan.free, now, window).await;
            let answers = planned.into_iter().map(|decision| Answer {
                action: decision.action.as_str().into(),
                status: decision.status.into(),
                reasons: decision.reasons,
                eligible_in: decision
                    .eligible_at
                    .map_or(0, |at| at.duration_since(now).unwrap().as_nanos() as u64),
                reclaimable: decision.reclaimable.unwrap_or(0),
                measured: decision.reclaimable.is_some(),
            });
            assert_eq!(answers.collect::<Vec<_>>(), plan.answers, "{}", plan.name);
        }
    }
}
