//! What the sweep does with a worktree, from its record.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, SystemTime};

use attn_git::git::WorktreeState;
use attn_rt::golang::parse_rfc3339;

use crate::worktree_removal_policy::WorktreeHold;
use crate::*;

const DAY_SECONDS: i64 = 24 * 60 * 60;

pub const OPEN_SEED_REASON: &str = "an open seed points at it";

const STALE_REASON: &str =
    "git still lists it but the directory is gone; delete the row to drop the record";

const PINNED_REASON: &str = "kept forever by you";

/// What holds worktrees of one repository, by their paths.
#[derive(Default)]
pub struct SweepContext {
    pub live_sessions: HashMap<String, Vec<String>>,
    pub seed_owned: HashSet<String>,
    /// Empty when it is not known.
    pub integration: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepVerdict {
    pub status: &'static str,
    pub reason: String,
    /// When it may go, or when to look again.
    pub at: Option<SystemTime>,
}

impl SweepVerdict {
    pub fn of(status: &'static str, reason: impl Into<String>) -> SweepVerdict {
        SweepVerdict {
            status,
            reason: reason.into(),
            at: None,
        }
    }

    /// Nothing is decided.
    pub fn unknown(reason: impl Into<String>) -> SweepVerdict {
        SweepVerdict::of("", reason)
    }
}

/// Go's int(now.Sub(since).Hours()/24), which rounds towards nothing.
fn whole_days(now: SystemTime, since: SystemTime) -> i64 {
    match now.duration_since(since) {
        Ok(past) => past.as_secs() as i64 / DAY_SECONDS,
        Err(ahead) => -(ahead.duration().as_secs() as i64 / DAY_SECONDS),
    }
}

fn days(idle: Duration) -> i64 {
    idle.as_secs() as i64 / DAY_SECONDS
}

fn held(wt: &Worktree, facts: &SweepContext) -> Option<SweepVerdict> {
    if wt.pinned() {
        return Some(SweepVerdict::of(WORKTREE_SWEEP_PINNED, PINNED_REASON));
    }
    let sessions = facts.live_sessions.get(&wt.path);
    if let Some(sessions) = sessions.filter(|sessions| !sessions.is_empty()) {
        let reason = format!("{} is running in it", sessions.join(", "));
        return Some(SweepVerdict::of(WORKTREE_SWEEP_KEPT_LIVE_SESSION, reason));
    }
    (facts.seed_owned.contains(&wt.path))
        .then(|| SweepVerdict::of(WORKTREE_SWEEP_KEPT_OPEN_SEED, OPEN_SEED_REASON))
}

/// A verdict that needs no look into the worktree, or None when it takes one.
pub fn cheap_verdict(
    wt: &Worktree,
    state: &WorktreeState,
    facts: &SweepContext,
    now: SystemTime,
    idle_for: Duration,
) -> Option<SweepVerdict> {
    if state.prunable {
        return Some(SweepVerdict::of(WORKTREE_SWEEP_KEPT_STALE, STALE_REASON));
    }
    if state.locked {
        let reason = "git reports the worktree locked, so this pass leaves it alone";
        return Some(SweepVerdict::unknown(reason));
    }
    if let Some(held) = held(wt, facts) {
        return Some(held);
    }
    let floor = wt.created_at.max(parse_rfc3339(&wt.last_activity_at))?;
    (now < floor + idle_for).then(|| SweepVerdict {
        status: WORKTREE_SWEEP_SCHEDULED,
        reason: format!(
            "too young for deep inspection; age floor is {} of {} days",
            whole_days(now, floor),
            days(idle_for)
        ),
        at: Some(floor + idle_for),
    })
}

/// What the sweep does with a worktree that it has looked into. The status "removed" says that it may go.
pub fn verdict(
    wt: &Worktree,
    facts: &SweepContext,
    now: SystemTime,
    idle_for: Duration,
) -> SweepVerdict {
    if wt.prunable {
        return SweepVerdict::of(WORKTREE_SWEEP_KEPT_STALE, STALE_REASON);
    }
    if let Some(held) = held(wt, facts) {
        return held;
    }
    if wt.observed_at.is_empty() {
        return SweepVerdict::unknown("not refreshed yet");
    }
    if !wt.refresh_error.is_empty() {
        return SweepVerdict::unknown(format!("last refresh failed: {}", wt.refresh_error));
    }
    if wt.dirty {
        let reason = format!("{} uncommitted or untracked file(s)", wt.dirty_files);
        return SweepVerdict::of(WORKTREE_SWEEP_KEPT_DIRTY, reason);
    }
    if wt.stashes > 0 {
        let entries = if wt.stashes == 1 { "entry" } else { "entries" };
        let reason = format!("{} stash {entries} on {}", wt.stashes, wt.branch);
        return SweepVerdict::of(WORKTREE_SWEEP_KEPT_DIRTY, reason);
    }
    let base = match facts.integration.as_str() {
        "" => "the integration branch",
        base => base,
    };
    if wt.detached && wt.merged_signal != MERGED_SIGNAL_ANCESTOR {
        let reason = format!(
            "detached HEAD at {} is not on {base}, so its commits are on no branch",
            short_sha(&wt.head_sha)
        );
        return SweepVerdict::of(WORKTREE_SWEEP_KEPT_DETACHED, reason);
    }
    if wt.merged_signal.is_empty() {
        let reason = format!("no merged signal for {} against {base}", wt.branch);
        return SweepVerdict::of(WORKTREE_SWEEP_KEPT_UNMERGED, reason);
    }
    if wt.unpushed > 0 {
        let reason = format!(
            "{} commit(s) on {} the merge does not account for",
            wt.unpushed, wt.branch
        );
        return SweepVerdict::of(WORKTREE_SWEEP_KEPT_UNPUSHED, reason);
    }
    let Some(last_activity) = parse_rfc3339(&wt.last_activity_at) else {
        return SweepVerdict::unknown("no activity date observed yet");
    };
    let last_activity = wt
        .created_at
        .map_or(last_activity, |at| at.max(last_activity));
    let idle = whole_days(now, last_activity);
    let eligible = last_activity + idle_for;
    if now < eligible {
        return SweepVerdict {
            status: WORKTREE_SWEEP_SCHEDULED,
            reason: format!("merged and clean; idle {idle} of {} days", days(idle_for)),
            at: Some(eligible),
        };
    }
    SweepVerdict {
        status: WORKTREE_SWEEP_REMOVED,
        reason: format!("merged ({}) and clean, idle {idle} days", wt.merged_signal),
        at: Some(now),
    }
}

fn short_sha(sha: &str) -> &str {
    sha.get(..8).unwrap_or(sha)
}

// How long the sweep trusts what it read inside a worktree it kept for its contents. Receipt (s-gapd6w, 2026-12-16): reading
// the contents of 63 backend-heavy candidates took 3 min 34 s on the Mac, so reading them every hour would keep the disk busy
// while idle.
pub const CONTENTS_RECHECK: Duration = Duration::from_secs(24 * 60 * 60);

/// The status when it is one that a look at the contents gave.
fn status_from_contents(status: &str) -> Option<&'static str> {
    [WORKTREE_SWEEP_KEPT_DIRTY, WORKTREE_SWEEP_KEPT_UNSAVEABLE]
        .into_iter()
        .find(|from_contents| *from_contents == status)
}

pub fn held_for_contents(status: &str) -> bool {
    status_from_contents(status).is_some()
}

pub fn kept_verdict(hold: WorktreeHold, now: SystemTime) -> SweepVerdict {
    SweepVerdict {
        status: hold.status,
        at: held_for_contents(hold.status).then(|| now + CONTENTS_RECHECK),
        reason: hold.why,
    }
}

/// What an earlier look at the contents found, while that is still trusted.
pub fn kept_for_contents(
    row: &Worktree,
    last_use: Option<SystemTime>,
    now: SystemTime,
    save_unfinished: bool,
) -> Option<WorktreeHold> {
    let status = status_from_contents(&row.sweep_status)?;
    if save_unfinished && status == WORKTREE_SWEEP_KEPT_DIRTY {
        return None;
    }
    let next = parse_rfc3339(&row.sweep_at)?;
    let looked = next - CONTENTS_RECHECK;
    // The table keeps whole seconds, so a use within the second of the look is not a later one.
    let used_since = last_use.is_some_and(|used| used >= looked + Duration::from_secs(1));
    (now < next && !used_since).then(|| WorktreeHold {
        status,
        why: row.sweep_reason.clone(),
    })
}

#[cfg(test)]
mod tests {
    use attn_rt::golang::rfc3339;
    use serde::Deserialize;

    use super::*;

    const PATH: &str = "/w/one";

    #[derive(Deserialize)]
    struct Values {
        swept: Vec<Swept>,
        kept: Vec<Kept>,
    }

    #[derive(Deserialize)]
    struct Swept {
        case: Case,
        cheap: Option<Answer>,
        looked: Answer,
    }

    #[derive(Debug, Clone, Default, Deserialize)]
    #[serde(default)]
    struct Case {
        created_at: String,
        last_activity_at: String,
        observed_at: String,
        pinned_at: String,
        refresh_error: String,
        branch: String,
        head_sha: String,
        merged_signal: String,
        detached: bool,
        prunable: bool,
        locked: bool,
        dirty_files: i64,
        stashes: i64,
        unpushed: i64,
        sessions: Vec<String>,
        seed_owned: bool,
        integration: String,
    }

    #[derive(Debug, Default, PartialEq, Deserialize)]
    #[serde(default)]
    struct Answer {
        status: String,
        reason: String,
        at: String,
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct Kept {
        status: String,
        sweep_at: String,
        last_use: String,
        save: bool,
        kept: bool,
    }

    impl From<SweepVerdict> for Answer {
        fn from(verdict: SweepVerdict) -> Answer {
            Answer {
                status: verdict.status.into(),
                reason: verdict.reason,
                at: verdict.at.map(rfc3339).unwrap_or_default(),
            }
        }
    }

    #[test]
    fn the_sweep_judges_as_go_does() {
        let values: Values =
            serde_json::from_str(include_str!("../testdata/worktree_sweeps.json")).unwrap();
        let now = parse_rfc3339("2026-12-25T12:00:00Z").unwrap();
        let idle_for = Duration::from_secs(14 * 24 * 60 * 60);
        for Swept {
            case,
            cheap,
            looked,
        } in values.swept
        {
            let named = format!("{case:?}");
            let state = WorktreeState {
                path: PATH.into(),
                prunable: case.prunable,
                locked: case.locked,
                ..WorktreeState::default()
            };
            let facts = SweepContext {
                live_sessions: HashMap::from([(PATH.into(), case.sessions)]),
                seed_owned: case.seed_owned.then(|| PATH.into()).into_iter().collect(),
                integration: case.integration,
            };
            let wt = Worktree {
                path: PATH.into(),
                created_at: parse_rfc3339(&case.created_at),
                last_activity_at: case.last_activity_at,
                observed_at: case.observed_at,
                pinned_at: case.pinned_at,
                refresh_error: case.refresh_error,
                branch: case.branch,
                head_sha: case.head_sha,
                merged_signal: case.merged_signal,
                detached: case.detached,
                prunable: case.prunable,
                dirty: case.dirty_files > 0,
                dirty_files: case.dirty_files,
                stashes: case.stashes,
                unpushed: case.unpushed,
                ..Worktree::default()
            };
            let early = cheap_verdict(&wt, &state, &facts, now, idle_for);
            assert_eq!(early.map(Answer::from), cheap, "{named}");
            let after = verdict(&wt, &facts, now, idle_for);
            assert_eq!(Answer::from(after), looked, "{named}");
        }
        for case in values.kept {
            let row = Worktree {
                sweep_status: case.status.clone(),
                sweep_at: case.sweep_at.clone(),
                ..Worktree::default()
            };
            let last_use = parse_rfc3339(&case.last_use);
            let kept = kept_for_contents(&row, last_use, now, case.save);
            assert_eq!(kept.is_some(), case.kept, "{case:?}");
        }
    }
}
