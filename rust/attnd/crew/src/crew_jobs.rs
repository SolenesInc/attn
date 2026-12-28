use attn_machine::jobs::{EnqueueOptions, HandlerConfig, Job, NewJob, encode};
use attn_store::StoreError;
use serde::Serialize;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// One of these jobs may wait for another's asker, so none waits for a turn of its kind.
pub(super) fn unlimited() -> HandlerConfig {
    HandlerConfig {
        max_concurrent: usize::MAX,
        ..HandlerConfig::default()
    }
}

pub(super) fn job_of(kind: &str, payload: &impl Serialize) -> Result<NewJob, String> {
    let options = EnqueueOptions {
        payload: encode(payload).map_err(|err| err.to_string())?,
        ..EnqueueOptions::default()
    };
    Ok(NewJob::new(kind, options))
}

#[methods]
impl Daemon {
    /// Saves a change together with its job, and waits until the job has run once. The job is None when it did not run,
    /// because the queue is stopped: it then runs when the queue starts again.
    pub(super) async fn save_and_follow<T: Send>(
        &self,
        job: &str,
        save: impl Future<Output = Result<T, StoreError>> + Send,
    ) -> Result<(T, Option<Job>), StoreError> {
        let runner = self.jobs.runner();
        let followed = runner.as_ref().map(|runner| runner.follow(job));
        let saved = save.await?;
        self.announce_committed().await;
        if let Some(runner) = &runner {
            runner.wake();
        }
        let ended = match followed {
            Some(followed) => followed.ended().await,
            None => None,
        };
        Ok((saved, ended))
    }
}
