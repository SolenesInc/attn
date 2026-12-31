//! The offer to show the session that another one was forked from.

use std::sync::Arc;

use attn_protocol::{
    ForkOfferDismissMessage, ForkOfferOpenMessage, ProfileErrorCode, Session, SessionID,
};
use attn_rt::receive::{From, Holds, Recovery, Rules, within_profile};
use attn_store::{Kind, StoreError};

use crate::prelude::*;
use crate::server_start::kind_behind;
use attnd_api::profile_action;
use attnd_base::daemon::ephemeral_fact::EphemeralFact;
use attnd_base::daemon::profile_action::{ProfileActionOutcome, ProfileActionResult};
use attnd_base::sessions::session_profile::LaunchPlacement;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::sessions::fork_offer::ForkOffers;

#[methods]
impl ForkOffers {
    pub fn offer(&self, fork: &str, original: &str) {
        self.0
            .lock()
            .insert(SessionID::new(fork), SessionID::new(original));
    }

    pub fn of(&self, fork: &str) -> Option<SessionID> {
        self.0.lock().get(fork).cloned()
    }

    /// Whether there was one.
    pub fn end(&self, fork: &str) -> bool {
        self.0.lock().remove(fork).is_some()
    }
}

pub fn register(f: &mut Features) {
    profile_action!(
        f,
        Daemon::fork_offer_open,
        Served,
        |d, profile, m: ForkOfferOpenMessage| {
            d.require_session_in_profile(profile, m.session_id.as_str())
        }
    );
    f.commands.app(
        Daemon::fork_offer_dismiss,
        Holds,
        within_profile(|d: &Daemon, profile, m: &ForkOfferDismissMessage| {
            Box::pin(d.require_session_in_profile(profile, m.session_id.as_str()))
        }),
        Recovery::Served,
        Rules::default(),
    );
}

#[methods]
impl Daemon {
    pub fn decorate_session_fork_offer(&self, session: &mut Session) {
        session.fork_offer = self.sessions.fork_offers.of(session.id.as_str());
    }

    pub async fn end_fork_offer(&self, fork: &str) {
        if self.sessions.fork_offers.end(fork) {
            self.publish_ephemeral(EphemeralFact::ForkOfferChanged {
                session: fork.into(),
            })
            .await;
        }
    }

    async fn fork_offer_dismiss(self: Arc<Self>, _: From<Self>, m: ForkOfferDismissMessage) {
        self.end_fork_offer(m.session_id.as_str().trim()).await;
    }

    async fn fork_offer_open(self: Arc<Self>, from: From<Self>, m: ForkOfferOpenMessage) {
        let open = self.open_fork_original(&from.client, m.session_id.as_str().trim());
        self.run_profile_action(&from.client, &m.cmd, &m.request_id, open)
            .await;
    }

    async fn open_fork_original(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        fork: &str,
    ) -> ProfileActionResult {
        let store = self.client_store(client);
        if store.session(fork).await.is_none() {
            let reason = format!("session {fork} is not open");
            return Err(StoreError::of(
                Kind::Profile(ProfileErrorCode::NotFound),
                reason,
            ));
        }
        let Some(original) = self.sessions.fork_offers.of(fork) else {
            return Ok(ProfileActionOutcome::default());
        };
        let beside = self.placement_beside(fork).await;
        if store.session(original.as_str()).await.is_some() {
            let shown = self.show_session(client, original.as_str(), beside).await?;
            return Ok(self.ending_offer(fork, shown).await);
        }
        if store
            .session_ledger_entry(original.as_str())
            .await
            .is_none()
        {
            self.end_fork_offer(fork).await;
            return Err(StoreError::new(format!(
                "open the original of {fork}: the session it was forked from is gone"
            )));
        }
        let (d, client, fork) = (self.clone(), client.clone(), fork.to_string());
        let reopen = async move {
            let beside = beside.map(LaunchPlacement::focused_beside);
            let reopened = d
                .reopen_session(
                    original.as_str(),
                    &attn_protocol::SessionReopenAction::Reopen,
                    beside,
                )
                .await;
            reopened.map_err(|err| {
                let failed = format!("reopen {original}, which {fork} was forked from: {err}");
                StoreError::of(kind_behind(&*err), failed)
            })?;
            let shown = d.show_session(&client, original.as_str(), None).await?;
            Ok(d.ending_offer(&fork, shown).await)
        };
        Ok(ProfileActionOutcome {
            finish: Some(Box::pin(reopen)),
            ..Default::default()
        })
    }

    /// Ends the offer once the original shows, which is later for one on an outpost that has to be shown there first.
    async fn ending_offer(
        self: &Arc<Self>,
        fork: &str,
        mut shown: ProfileActionOutcome,
    ) -> ProfileActionOutcome {
        match shown.finish.take() {
            Some(finish) => {
                let (d, fork) = (self.clone(), fork.to_string());
                shown.finish = Some(Box::pin(async move {
                    let shown = finish.await?;
                    d.end_fork_offer(&fork).await;
                    Ok(shown)
                }));
            }
            None => self.end_fork_offer(fork).await,
        }
        shown
    }
}
