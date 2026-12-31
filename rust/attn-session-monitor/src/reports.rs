use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::SystemTime;

use attn_harness::sessionstate::Claim;

use crate::registry::{Monitor, State};
use attn_harness::runtime::{BackgroundTask, Exit, FileReport, PullRequest};

type Files = Arc<BTreeMap<String, FileReport>>;

impl Monitor {
    pub async fn report_pick_failure(self: &Arc<Self>, failure: &str) -> bool {
        let view = {
            let mut locked = self.lock();
            if locked.state.pick_failure == failure {
                return true;
            }
            locked.state.pick_failure = failure.into();
            locked.view()
        };
        self.publish(view).await
    }

    pub async fn report_harness_title(self: &Arc<Self>, title: &str) -> bool {
        let view = {
            let mut locked = self.lock();
            if locked.harness_title == title {
                return true;
            }
            locked.harness_title = title.into();
            locked.view()
        };
        self.publish(view).await
    }

    pub async fn report_terminal_title(self: &Arc<Self>, title: &str) -> bool {
        let view = {
            let mut locked = self.lock();
            if locked.terminal_title == title {
                return true;
            }
            locked.terminal_title = title.into();
            locked.view()
        };
        self.publish(view).await
    }

    pub async fn report_pull_request(self: &Arc<Self>, id: &str, mut link: PullRequest) -> bool {
        let view = {
            let mut locked = self.lock();
            link.sequence = locked.revision + 1;
            Arc::make_mut(&mut locked.pull_requests).insert(id.into(), link);
            locked.view()
        };
        self.publish_acknowledged(view).await
    }

    pub async fn report_sent_files(
        self: &Arc<Self>,
        paths: Vec<String>,
        at: SystemTime,
        away: bool,
    ) -> bool {
        self.report_files(|state| &mut state.sent_files, paths, at, away)
            .await
    }

    pub async fn report_edited_files(
        self: &Arc<Self>,
        paths: Vec<String>,
        at: SystemTime,
        away: bool,
    ) -> bool {
        self.report_files(|state| &mut state.edited_files, paths, at, away)
            .await
    }

    async fn report_files(
        self: &Arc<Self>,
        files: fn(&mut State) -> &mut Files,
        paths: Vec<String>,
        at: SystemTime,
        away_from_home: bool,
    ) -> bool {
        let view = {
            let mut locked = self.lock();
            let report = FileReport {
                sequence: locked.revision + 1,
                at: Some(at),
                away_from_home,
            };
            let reports = paths.into_iter().map(|path| (path, report.clone()));
            Arc::make_mut(files(&mut locked)).extend(reports);
            locked.view()
        };
        self.publish_acknowledged(view).await
    }

    pub fn record_background_launch(self: &Arc<Self>, task: &str, at: SystemTime) {
        let mut locked = self.lock();
        let first = locked.launches.entry(task.into()).or_insert(at);
        *first = at.min(*first);
    }

    pub async fn record_background_reported(self: &Arc<Self>) {
        let view = {
            let mut locked = self.lock();
            if locked.background_reported {
                return;
            }
            locked.background_reported = true;
            locked.view()
        };
        self.publish(view).await;
    }

    pub async fn record_background_tasks(
        self: &Arc<Self>,
        tasks: Vec<attn_protocol::BackgroundTask>,
        at: SystemTime,
    ) -> bool {
        let view = {
            let mut locked = self.lock();
            let launches = std::mem::take(&mut locked.launches);
            if tasks.is_empty() && locked.background_tasks.is_empty() {
                return false;
            }
            let mut listed = HashMap::new();
            for known in locked.background_tasks.iter() {
                if let Some(id) = known.task.id.as_deref().filter(|id| !id.is_empty()) {
                    listed.insert(id, known.started_at);
                }
            }
            let started_at = |id: &str| {
                let launched = launches.get(id).copied();
                match listed.get(id) {
                    _ if id.is_empty() => Some(at),
                    None => Some(launched.unwrap_or(at)),
                    Some(started) if launched.is_some() => launched.min(*started),
                    Some(started) => *started,
                }
            };
            let running = tasks.into_iter().map(|task| BackgroundTask {
                started_at: started_at(task.id.as_deref().unwrap_or_default()),
                task,
            });
            let running = running.collect();
            locked.background_tasks = Arc::new(running);
            locked.view()
        };
        self.publish(view).await
    }

    pub fn held_exit(self: &Arc<Self>, lifecycle: &str) -> Option<Exit> {
        let exit = self.lock().exit.clone()?;
        let held = exit.held && !lifecycle.is_empty() && exit.lifecycle_id == lifecycle;
        held.then(|| (*exit).clone())
    }

    pub async fn report_exit(self: &Arc<Self>, exit: Exit) -> bool {
        let view = {
            let mut locked = self.lock();
            locked.exit = Some(Arc::new(exit));
            locked.view()
        };
        self.publish(view).await
    }

    /// Reports the outcome of an exit held earlier. False when a new run has cleared that exit since.
    pub async fn settle_held_exit(self: &Arc<Self>, exit: Exit) -> bool {
        let view = {
            let mut locked = self.lock();
            if locked.exit.is_none() {
                return false;
            }
            locked.exit = Some(Arc::new(exit));
            locked.view()
        };
        self.publish(view).await
    }

    /// Whether an exit was there to clear, and whether that was saved.
    pub async fn clear_exit_before(self: &Arc<Self>, before: SystemTime) -> (bool, bool) {
        let (cleared, recomputed) = {
            let mut locked = self.lock();
            let earlier = |exit: &mut Arc<Exit>| exit.at < Some(before);
            let cleared = locked.exit.take_if(earlier).is_some();
            let process_cleared = locked.exit.is_none() && {
                let mut terminal = locked.watch.terminal.lock();
                let process = terminal.process.take_if(|process| {
                    process.claim == Claim::Exited && (cleared || process.observed_at <= before)
                });
                process.is_some()
            };
            if !cleared && !process_cleared {
                return (false, false);
            }
            let recomputed = if process_cleared {
                let now = locked.wall();
                locked.recompute(now, true)
            } else {
                crate::evidence::Recomputed::view(locked.view())
            };
            (cleared, recomputed)
        };
        (cleared, self.finish_recompute(recomputed).await)
    }

    pub async fn forget_pull_request(self: &Arc<Self>, id: &str) -> bool {
        let view = {
            let mut locked = self.lock();
            if !locked.pull_requests.contains_key(id) {
                return true;
            }
            Arc::make_mut(&mut locked.pull_requests).remove(id);
            locked.view()
        };
        self.publish_acknowledged(view).await
    }
}
