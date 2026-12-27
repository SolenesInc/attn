use std::sync::Arc;
use std::time::SystemTime;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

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

#[methods]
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
        self.publish_arrangements_changed(&profiles).await;
        if let Some(next) = next {
            self.schedule_empty_desktop_removal(next);
        }
    }
}
