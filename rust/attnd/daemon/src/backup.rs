//! Copies of the home's database, taken at the start and every six hours.

use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::config;
use attn_rt::files::Fs;
use attn_rt::{CancelCtx, files, pausepoint};
use attn_schema::backup;

use crate::prelude::*;
use attnd_base::daemon::ephemeral_fact::EphemeralFact;
use attnd_base::pausepoints::{DATABASE_BACKUP_COPIED, DATABASE_BACKUP_STARTING};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

const BACKUP_TIMER: &str = "daemon-backup";

const BACKUP_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

const BACKUP_KEEP: usize = 12;

pub fn register(f: &mut Features) {
    f.step(Step::StartPermanentMaintenance, |d, _| async move {
        let starting = d.clone();
        d.go_held("backUpAtStart", |_| async move {
            starting.back_up_at_start().await
        });
        let checking = d.clone();
        d.life.go("runReleaseCheckLoop", async move {
            checking.run_release_check_loop().await
        });
        let recording = d.clone();
        d.life.go("runMachineLoadLoop", async move {
            recording.run_machine_load_loop().await
        });
        let limiting = d.clone();
        d.life.go("runAgentLimitsLoop", async move {
            limiting.run_agent_limits_loop().await
        });
        let bus = d.bus.clone();
        d.life.go("reportLoudProducersAtStart", async move {
            bus.report_loud_producers().await
        });
        Ok(())
    });
}

#[methods]
impl Daemon {
    async fn back_up_at_start(self: Arc<Self>) {
        self.back_up_database().await;
        let repeating = self.clone();
        self.life.go("runDatabaseBackupLoop", async move {
            let d = &repeating;
            d.every(BACKUP_TIMER, BACKUP_INTERVAL, || d.back_up_database())
                .await
        });
    }

    async fn back_up_database(&self) {
        let Some(home) = self.role.context() else {
            return;
        };
        pausepoint::at(DATABASE_BACKUP_STARTING).await;
        let dir = self.data_root.join("backups");
        let copied = match home.err() {
            Some(err) => Err(err.to_string()),
            None => {
                let taken = self.store.home().backup_now(&dir).await;
                taken.map_err(|err| err.to_string())
            }
        };
        pausepoint::done(
            DATABASE_BACKUP_COPIED,
            copied.as_ref().err().map(String::as_str),
        )
        .await;
        let path = match copied {
            Ok(path) => path,
            Err(err) => {
                self.logf(&format!("database backup failed: {err}"));
                return;
            }
        };
        self.logf(&format!("database backup written to {}", path.display()));
        self.back_up_chats(&home, &path).await;
        self.prune_database_backups(dir).await;
        *self.last_backup_at.lock() = Some(self.clock.now());
        self.publish_ephemeral(EphemeralFact::BackupWritten {
            path: path.to_string_lossy().into_owned(),
        })
        .await;
    }

    async fn back_up_chats(&self, home: &CancelCtx, database: &Path) {
        let Some(path) = backup::chat_sessions_backup(database) else {
            return;
        };
        let path = path.to_string_lossy();
        let copied = match home.err() {
            Some(err) => Err(err.to_string()),
            None => self.copy_chats(&path).await,
        };
        match copied {
            Ok(Some(failed)) => {
                self.logf(&format!("chats backup written to {path}"));
                for chat in failed {
                    self.logf(&format!("chats backup is without {chat}"));
                }
            }
            Ok(None) => {}
            Err(err) => self.logf(&format!("chats backup failed: {err}")),
        }
    }

    /// When the home's database was last copied since the daemon started.
    pub fn last_backup_at(&self) -> Option<SystemTime> {
        *self.last_backup_at.lock()
    }

    async fn prune_database_backups(&self, dir: PathBuf) {
        let database = PathBuf::from(config::db_path());
        let problems = files::outside(move |fs| prune(fs, &dir, &database)).await;
        for problem in problems {
            self.logf(&problem);
        }
    }
}

fn prune(fs: &Fs, dir: &Path, database: &Path) -> Vec<String> {
    let kept = HashSet::new();
    let there = |dir: &Path| {
        !fs.metadata(dir)
            .is_err_and(|err| err.kind() == ErrorKind::NotFound)
    };
    let mut problems = Vec::new();
    if there(dir)
        && let Err(err) = backup::prune(fs, dir, BACKUP_KEEP, &kept)
    {
        problems.push(format!("database backup prune: {err}"));
    }
    let dir = backup::directory_for(database);
    if there(&dir)
        && let Err(err) = backup::prune_premigration(fs, &dir, backup::premigration_keep(), &kept)
    {
        problems.push(format!("pre-migration backup prune: {err}"));
    }
    problems
}
