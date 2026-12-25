use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_rt::clock::FuncTimer;
use attn_rt::golang;
use parking_lot::Mutex;

use crate::daemon::{Daemon, Features, Step};

/// Outlasts a launch picked from an empty desktop's launcher after the user moves on. Tests that cannot fake the clock
/// shorten it with ATTN_EMPTY_DESKTOP_GRACE.
const EMPTY_DESKTOP_GRACE: Duration = Duration::from_secs(30);

pub struct EmptyDesktopRemoval {
    grace: Duration,
    /// The timer that waits, and when it is due.
    waiting: Mutex<Option<(FuncTimer, SystemTime)>>,
}

impl Default for EmptyDesktopRemoval {
    fn default() -> EmptyDesktopRemoval {
        let set = std::env::var("ATTN_EMPTY_DESKTOP_GRACE").unwrap_or_default();
        EmptyDesktopRemoval {
            grace: golang::parse_duration(&set).unwrap_or(EMPTY_DESKTOP_GRACE),
            waiting: Mutex::default(),
        }
    }
}

pub fn register(f: &mut Features) {
    f.step(Step::ListenForEmptyDesktops, |d, _| async move {
        let listening = Arc::downgrade(&d);
        d.store.on_empty_desktop(move |at| {
            if let Some(d) = listening.upgrade() {
                d.schedule_empty_desktop_removal(at + d.desktops_files.empty_desktops.grace);
            }
        });
        Ok(())
    });
    f.step(Step::RemoveEmptyDesktops, |d, _| async move {
        d.remove_empty_desktops().await;
        Ok(())
    });
    f.step(Step::StopEmptyDesktopRemoval, |d, _| async move {
        d.desktops_files.empty_desktops.waiting.lock().take();
        Ok(())
    });
}

impl Daemon {
    fn schedule_empty_desktop_removal(self: &Arc<Self>, due: SystemTime) {
        if !self.role.active() {
            return;
        }
        let mut waiting = self.desktops_files.empty_desktops.waiting.lock();
        if waiting.as_ref().is_some_and(|(_, earlier)| due >= *earlier) {
            return;
        }
        let d = Arc::downgrade(self);
        let remove = move || -> attn_rt::BoxFuture<()> {
            Box::pin(async move {
                if let Some(d) = d.upgrade() {
                    d.remove_empty_desktops().await;
                }
            })
        };
        let delay = due.duration_since(self.clock.wall()).unwrap_or_default();
        let timer = self
            .life
            .after_func(&self.clock, "removeEmptyDesktops", delay, remove);
        *waiting = Some((timer, due));
    }

    async fn remove_empty_desktops(self: &Arc<Self>) {
        let removal = &self.desktops_files.empty_desktops;
        removal.waiting.lock().take();
        if !self.role.active() {
            return;
        }
        let (profiles, next) = match self.store.remove_empty_desktops(removal.grace).await {
            Ok(removed) => removed,
            Err(err) => return self.logf(&format!("removing empty desktops: {err}")),
        };
        for profile in profiles {
            self.publish_arrangement_changed(&profile).await;
        }
        if let Some(next) = next {
            self.schedule_empty_desktop_removal(next);
        }
    }
}
