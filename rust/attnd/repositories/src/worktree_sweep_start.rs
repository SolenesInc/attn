//! When a machine's sweep may first remove a worktree, and the one notification that says so before.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_git::{Error, Result};
use attn_protocol::{WorktreeSweepStart, WorktreeSweepStartMessage};
use attn_rt::CancelCtx;
use attn_rt::golang::{parse_rfc3339, rfc3339_local, rfc3339_nano};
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

fn to_the_minute(at: SystemTime) -> String {
    let written = rfc3339_local(at).replace('T', " ");
    written.chars().take("2006-01-02 15:04".len()).collect()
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
        match start.at.as_deref().and_then(parse_rfc3339) {
            None => SweepStart::Untold,
            Some(at) if at > self.clock.wall() => SweepStart::Waits(WorktreeHold {
                status: WORKTREE_SWEEP_SCHEDULED,
                why: format!(
                    "eligible now; cleanup of unmerged worktrees starts on this machine at {}",
                    to_the_minute(at)
                ),
            }),
            Some(_) => SweepStart::Begun,
        }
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
            at: Some(rfc3339_nano(told.created_at + notice())),
        })
    }
}

fn sweep_start_notice(
    machine: &str,
    here: bool,
    removable: i64,
    at: SystemTime,
) -> NotificationRecord {
    let (worktrees, them) = match removable {
        1 => ("1 idle, unmerged worktree".to_string(), "it"),
        n => (format!("{n} idle, unmerged worktrees"), "them"),
    };
    let ways_out = match here {
        true => {
            "To keep one, choose Keep on its row in the Worktrees tab. To turn cleanup off, use Settings → Files and locations → Worktree sweep.".to_string()
        }
        false => format!(
            "To keep one, run `attn worktree keep <path>` on {machine}. To turn cleanup off there, run `attn settings set worktree_sweep_enabled false` on {machine}."
        ),
    };
    NotificationRecord {
        kind: SWEEP_START.into(),
        severity: NotificationSeverity::Warning,
        title: format!("attn will remove {worktrees} from {machine}"),
        body: format!(
            "From {}, attn saves and removes {them}. Reopening a session or seed brings its worktree back. {ways_out}",
            to_the_minute(at)
        ),
        source_kind: "machine".into(),
        ..NotificationRecord::default()
    }
}
