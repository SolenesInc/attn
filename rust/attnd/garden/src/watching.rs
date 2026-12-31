use attn_protocol::go_values::REFUSAL_INVALID_INPUT;
use attn_protocol::{SeedWatchResult, SessionID};

use crate::error::failure;
use crate::prelude::*;
use attnd_base::garden::error::{Error, Result, refuse};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub async fn seed_watch(
        &self,
        id: &str,
        session: &str,
        watching: bool,
    ) -> Result<SeedWatchResult> {
        let verb = if watching { "watch" } else { "unwatch" };
        self.watch_as_session(id, session.trim(), watching)
            .await
            .map_err(failure(verb))
    }

    async fn watch_as_session(
        &self,
        id: &str,
        session: &str,
        watching: bool,
    ) -> Result<SeedWatchResult> {
        let (seed, _) = self.read_seed(id).await?;
        let live = match session {
            "" => None,
            session => {
                self.store
                    .for_profile(&seed.profile_id)
                    .session(session)
                    .await
            }
        };
        let Some(live) = live else {
            return refuse(
                REFUSAL_INVALID_INPUT,
                "watching is for a live attn session; pass --session or run it inside one",
            );
        };
        self.set_seed_watch(&live.id, &seed.id, watching).await
    }

    pub async fn set_seed_watch(
        &self,
        session: &SessionID,
        seed: &str,
        watching: bool,
    ) -> Result<SeedWatchResult> {
        let watcher = self.party_of_session(session.as_str()).await;
        if watching
            && let Some(member) = watcher.as_member()
            && let Some(retired) = self.retired_member_refusal(member).await
        {
            return Err(retired.into());
        }
        let roles = self.lock_garden_roles().await;
        let now = self.clock.wall();
        let changed = self
            .store
            .set_garden_seed_watch(&watcher, seed, watching, now)
            .await?;
        if !watching {
            let mailbox = watcher.address();
            let discarded = self.discard_ineligible_bells(&roles, &mailbox).await;
            discarded.map_err(|err| {
                Error::Other(format!(
                    "subscription removed, but queued updates could not be cleared; retry unwatch: {err}"
                ))
            })?;
        }
        let watching_via = self.watch_coverage(session.as_str(), seed).await?;
        Ok(SeedWatchResult {
            changed,
            seed_id: seed.into(),
            watching: !watching_via.is_empty(),
            watching_via,
        })
    }

    /// The seeds whose watch covers this one: itself, or a plot that it is in.
    pub async fn watch_coverage(&self, session: &str, seed: &str) -> Result<Vec<String>> {
        if session.trim().is_empty() {
            return Ok(Vec::new());
        }
        let subscriptions = self.read_subscriptions(&[seed]).await?;
        Ok(subscriptions.coverage(seed, &self.party_of_session(session).await))
    }
}
