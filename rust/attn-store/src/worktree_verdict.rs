//! What the sweep does with a worktree, from its record.

use std::time::{Duration, SystemTime};

use attn_rt::golang::parse_rfc3339;

use crate::worktree_removal_policy::WorktreeHold;
use crate::*;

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
    use serde::Deserialize;

    use super::*;

    #[derive(Deserialize)]
    struct Values {
        kept: Vec<Kept>,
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

    #[test]
    fn a_look_at_the_contents_is_trusted_for_a_day() {
        let values: Values =
            serde_json::from_str(include_str!("../testdata/worktree_sweeps.json")).unwrap();
        let now = parse_rfc3339("2026-12-25T12:00:00Z").unwrap();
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
