use std::time::{Duration, SystemTime};

use attn_rt::golang::parse_rfc3339;
use attn_store::{WORKTREE_SWEEP_KEPT_DIRTY, WORKTREE_SWEEP_KEPT_UNSAVEABLE, Worktree};

use super::worktree_removal_policy::WorktreeHold;
use super::worktree_sweep::SweepVerdict;

// How long the sweep trusts what it read inside a worktree it kept for its contents. Receipt (s-gapd6w, 2026-12-16): reading
// the contents of 63 backend-heavy candidates took 3 min 34 s on the Mac, so reading them every hour would keep the disk busy
// while idle.
const CONTENTS_RECHECK: Duration = Duration::from_secs(24 * 60 * 60);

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
