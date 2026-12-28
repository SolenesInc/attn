//! When a machine's sweep may first remove a worktree, and the one notification that says so before.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_git::{Error, Result};
use attn_protocol::{WorktreeSweepStart, WorktreeSweepStartMessage};
use attn_rt::CancelCtx;
use attn_rt::golang::{parse_rfc3339, rfc3339_local};
use attn_store::worktree_removal_policy::WorktreeHold;
use attn_store::{
    NotificationRecord, NotificationSeverity, WORKTREE_SWEEP_SCHEDULED, WORKTREE_SWEEP_UNKNOWN,
    Worktree,
};

use crate::prelude::*;
use attnd_base::daemon::facts::NOTIFICATION_CREATED;
use attnd_base::repositories::error_of;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const SWEEP_START: &str = "worktree_sweep_start";

// Receipt (s-gapd6w, 2026-12-16): p95 of the idle time before a return to a worktree was 3.4 days.
const NOTICE_DAYS: u64 = 3;

const DAY_SECONDS: u64 = 24 * 60 * 60;

pub fn register(f: &mut Features) {
    f.commands.machine(
        true,
        |d: Arc<Daemon>, ctx, m: WorktreeSweepStartMessage| async move {
            let target = d.origin_host(&ctx);
            Ok(d.worktree_sweep_start_here(&target, m.removable).await?)
        },
    );
}

/// What the sweep may remove, on the way to its first removal of a worktree that is not merged.
pub enum SweepStart {
    /// Nothing may go.
    Stays(WorktreeHold),
    /// The user has not been told yet that unmerged worktrees will go.
    Untold,
    /// Only what is merged may go, until the time that the user was told.
    Waits(WorktreeHold),
    Begun,
}

impl SweepStart {
    pub fn asks_what_is_merged(&self) -> bool {
        matches!(self, SweepStart::Untold | SweepStart::Waits(_))
    }

    pub fn hold(&self, merged: bool) -> Option<&WorktreeHold> {
        match self {
            SweepStart::Stays(hold) => Some(hold),
            SweepStart::Waits(hold) if !merged => Some(hold),
            _ => None,
        }
    }
}

/// Whether the last look found all of its work on the integration branch.
pub fn merged(wt: &Worktree) -> bool {
    wt.refresh_error.is_empty() && !wt.merged_signal.is_empty() && wt.unpushed == 0
}

fn notice() -> Duration {
    let set = std::env::var("ATTN_WORKTREE_SWEEP_NOTICE_DAYS").unwrap_or_default();
    let days = set.trim().parse::<u64>().unwrap_or(NOTICE_DAYS);
    Duration::from_secs(days * DAY_SECONDS)
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The day and the time in an RFC 3339 text, on the clock of the machine that wrote it.
fn day_and_time(at: &str) -> Option<(String, &str)> {
    let (date, time) = at.split_once('T')?;
    let (month, day) = date.get("2006-".len()..)?.split_once('-')?;
    let month = MONTHS.get(month.parse::<usize>().ok()?.checked_sub(1)?)?;
    let day: u8 = day.parse().ok()?;
    Some((format!("{day} {month}"), time.get(.."15:04".len())?))
}

#[methods]
impl Daemon {
    /// Where this machine stands on the way to its first removal of a worktree that is not merged.
    pub async fn sweep_start(self: &Arc<Self>, ctx: &CancelCtx) -> SweepStart {
        if self.store.sweep_removed_an_unmerged_worktree().await {
            return SweepStart::Begun;
        }
        self.ask_sweep_start(ctx, 0).await
    }

    /// Tells the user how many unmerged worktrees would go now, unless the user was told before.
    pub async fn tell_sweep_start(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        removable: usize,
    ) -> SweepStart {
        self.ask_sweep_start(ctx, removable as i64).await
    }

    async fn ask_sweep_start(self: &Arc<Self>, ctx: &CancelCtx, removable: i64) -> SweepStart {
        let asked = WorktreeSweepStartMessage {
            removable,
            ..WorktreeSweepStartMessage::new()
        };
        let answer = self.call(ctx, asked).await;
        let answer: Result<WorktreeSweepStart> =
            answer.map_err(|err| error_of(err).within("asking the home when cleanup starts here"));
        let start = match answer {
            Ok(start) => start,
            Err(err) => {
                return SweepStart::Stays(WorktreeHold {
                    status: WORKTREE_SWEEP_UNKNOWN,
                    why: err.to_string(),
                });
            }
        };
        let Some(told) = start.at else {
            return SweepStart::Untold;
        };
        if parse_rfc3339(&told).is_some_and(|at| at <= self.clock.wall()) {
            return SweepStart::Begun;
        }
        let (day, time) = day_and_time(&told).unwrap_or_default();
        SweepStart::Waits(WorktreeHold {
            status: WORKTREE_SWEEP_SCHEDULED,
            why: format!("attn can remove it after {day} at {time}"),
        })
    }

    /// The home's answer about the machine `target`. The notification itself is the record that the user was told.
    async fn worktree_sweep_start_here(
        &self,
        target: &str,
        removable: i64,
    ) -> Result<WorktreeSweepStart> {
        let machine = self.machine_id_of(target);
        let id = format!("{SWEEP_START}:{machine}");
        let failed = |err| Error::new(format!("telling the user about worktree cleanup: {err}"));
        let told = self.store.notification(&id).await.map_err(failed)?;
        let told = match told {
            Some(told) => told,
            None if removable == 0 => return Ok(WorktreeSweepStart::default()),
            None => {
                let now = self.clock.wall();
                let name = self.repository_machine_name(target).await;
                let record = NotificationRecord {
                    id,
                    source_id: machine,
                    ..sweep_start_notice(&name, self.is_here(target), removable, now + notice())
                };
                let raised = self
                    .store
                    .ensure_notification(record, now, NOTIFICATION_CREATED);
                let (raised, _) = raised.await.map_err(failed)?;
                self.announce_committed().await;
                raised
            }
        };
        Ok(WorktreeSweepStart {
            at: Some(rfc3339_local(told.created_at + notice())),
        })
    }
}

fn sweep_start_notice(
    machine: &str,
    here: bool,
    removable: i64,
    at: SystemTime,
) -> NotificationRecord {
    let qualify = match removable {
        1 => "1 worktree qualifies".to_string(),
        n => format!("{n} worktrees qualify"),
    };
    let ways_out = match here {
        true => format!(
            "To keep a worktree, choose Keep in the Worktrees tab. To stop automatic cleanup on {machine}, turn off Worktree sweep in Settings → Files and locations."
        ),
        false => format!(
            "To keep a worktree, run attn worktree keep <path> on {machine}. To stop automatic cleanup, run attn settings set worktree_sweep_enabled false on {machine}."
        ),
    };
    let at = rfc3339_local(at);
    let (day, time) = day_and_time(&at).unwrap_or_default();
    NotificationRecord {
        kind: SWEEP_START.into(),
        severity: NotificationSeverity::Warning,
        title: format!("Worktree cleanup on {machine}"),
        body: format!(
            "attn will remove idle worktrees on {machine} whose branch is not merged, starting on {day} at {time}. Today, {qualify}. Nothing is lost: before removing a worktree, attn records its path, branch, and commit in the repository's local Git. The branch stays, and resuming a session recreates the worktree at the same path. Worktrees with unfinished changes stay by default. {ways_out}"
        ),
        source_kind: "machine".into(),
        ..NotificationRecord::default()
    }
}
