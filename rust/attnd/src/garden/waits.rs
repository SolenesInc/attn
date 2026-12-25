use attn_foundation::protocol::PrId;
use attn_foundation::setting::GARDEN_TENDER_RESUME;
use attn_foundation::who::Party;
use attn_garden::garden::{Seed, Wait};
use attn_protocol::{
    SeedWaitCondition, SeedWaitEnd, SeedWaitView, SeedWatchedPullRequest, WaitTender, WakeCheck,
};
use attn_rt::golang;
use attn_store::WatchedPullRequest;
use std::sync::Arc;

use super::parties::{Parties, wait_of};
use super::read::GardenRead;
use crate::daemon::Daemon;

const WAKES_MEMBER: &str = "member";
const WAKES_OPEN_SESSION: &str = "open_session";
const WAKES_CLOSED_SESSION: &str = "closed_session";
const CHECK_OK: &str = "ok";
const CHECK_AT_RISK: &str = "at_risk";

/// Whether to take for granted that a closed tender can come back.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scrutiny {
    PresumeReturn,
    VerifyReturn,
}

impl Daemon {
    pub async fn wait_view(
        self: &Arc<Self>,
        read: &GardenRead,
        seed: &Seed,
    ) -> Option<SeedWaitView> {
        let row = read.parties.waits.get(&seed.id)?;
        if wait_of(seed, row).is_none() && row.ended.is_none() {
            return None;
        }
        let conditions = row
            .wait
            .conditions
            .iter()
            .map(|condition| SeedWaitCondition {
                kind: condition.kind.clone(),
                target: condition.target.clone(),
            });
        let mut view = SeedWaitView {
            check: None,
            conditions: conditions.collect(),
            deadline: golang::rfc3339(row.wait.deadline.0),
            ended: None,
            note: row.wait.note.clone(),
            pull_requests: Vec::new(),
            resume_blocked: None,
            set_at: golang::rfc3339_nano(row.wait.set_at.0),
            set_by: read.parties.actor(row.wait.set_by.as_ref()),
            tender: None,
            wakes: wakes(&read.parties, seed.tender.as_ref()).into(),
        };
        if let Some(ended) = &row.ended {
            view.ended = Some(SeedWaitEnd {
                at: golang::rfc3339_nano(ended.at.0),
                cause: ended.cause.clone(),
                detail: Some(ended.detail.clone()).filter(|detail| !detail.is_empty()),
                woke: ended.woke.as_ref().map(|woke| read.parties.view(woke)),
            });
            return Some(view);
        }
        let watches = read.watches.get(&seed.id).map_or(&[][..], Vec::as_slice);
        let watched = watches.iter().map(|watched| SeedWatchedPullRequest {
            pr_id: watched.watch.pr_id.clone(),
            readiness_state: watched.watch.readiness_state.clone(),
            state: watched.record.status.state.clone(),
            url: watched.record.url.clone(),
        });
        view.pull_requests = watched.collect();
        let blocked = match self.resume_blocked_until_stop(&seed.id) {
            reason if reason.is_empty() => row.resume_blocked.clone(),
            reason => reason,
        };
        view.resume_blocked = Some(blocked).filter(|reason| !reason.is_empty());
        view.tender = self.waiting_tender(read, seed.tender.as_ref()).await;
        let check = self.wake_check(seed, &read.parties, &row.wait, watches);
        view.check = Some(check.await);
        Some(view)
    }

    async fn waiting_tender(
        &self,
        read: &GardenRead,
        tender: Option<&Party>,
    ) -> Option<WaitTender> {
        let entry = self.closed_session_of(&read.parties, tender?).await?;
        let dispatches = self.dispatches().await;
        let dispatcher = dispatches.dispatchers.get(&entry.id);
        let chain = self.chain_above(dispatcher, &dispatches, &read.parties);
        let above = chain.await;
        Some(WaitTender {
            agent: entry.agent,
            closed_dispatchers: above.closed,
            dispatcher: dispatcher.map(|by| read.parties.actor(Some(by))),
            dispatcher_session_id: above.dispatcher,
            label: entry.label,
            session_id: entry.id,
        })
    }

    async fn wake_check(
        self: &Arc<Self>,
        seed: &Seed,
        parties: &Parties,
        wait: &Wait,
        to_seed: &[WatchedPullRequest],
    ) -> WakeCheck {
        let reason = match pull_request_wake_risk(&seed.id, wait, to_seed) {
            Some(reason) => Some(reason),
            None => {
                self.tender_wake_risk(seed, parties, None, Scrutiny::PresumeReturn)
                    .await
            }
        };
        WakeCheck {
            state: match reason {
                Some(_) => CHECK_AT_RISK.into(),
                None => CHECK_OK.into(),
            },
            reason,
        }
    }

    /// Why the tender could not hear that the wait ended. The session that is `closing` counts as closed.
    pub async fn tender_wake_risk(
        self: &Arc<Self>,
        seed: &Seed,
        parties: &Parties,
        closing: Option<&str>,
        scrutiny: Scrutiny,
    ) -> Option<String> {
        let tender = seed.tender.as_ref()?;
        if let Some(member) = tender.as_member() {
            let retired = self.retired_member_refusal(member).await;
            return retired.map(|refusal| refusal.to_string());
        }
        let session = tender.as_session()?;
        if let Some(reason) = self.unreachable_session_reason(session).await {
            return Some(reason);
        }
        let stays = closing != Some(session);
        if stays && (parties.is_open(session) || self.session_has_live_worker(session).await) {
            return None;
        }
        if !self.tender_resume_on(&seed.profile_id).await {
            return Some("garden.tender_resume=off resumes no closed tender".into());
        }
        self.resume_risk(seed, scrutiny).await
    }

    pub async fn tender_resume_on(&self, profile_id: &str) -> bool {
        let key = &GARDEN_TENDER_RESUME.key;
        let value = self.store.profile_setting(profile_id, key).await;
        golang::text::to_lower(value.trim()) != "off"
    }
}

fn wakes(parties: &Parties, tender: Option<&Party>) -> &'static str {
    let Some(tender) = tender else {
        return WAKES_CLOSED_SESSION;
    };
    if tender.as_member().is_some() {
        return WAKES_MEMBER;
    }
    match tender.as_session().is_some_and(|id| parties.is_open(id)) {
        true => WAKES_OPEN_SESSION,
        false => WAKES_CLOSED_SESSION,
    }
}

fn pull_request_wake_risk(
    seed_id: &str,
    wait: &Wait,
    to_seed: &[WatchedPullRequest],
) -> Option<String> {
    let watched = |id: &&str| to_seed.iter().any(|watched| watched.watch.pr_id == **id);
    let mut awaited = wait.pull_requests_awaited().into_iter();
    let id = awaited.find(|id| !watched(id))?;
    let url = pull_request_url_of(id);
    Some(format!(
        "no watch on {id} sends its updates to {seed_id}, so they cannot end the wait; watch it for the seed: {{attn pr watch {url} --seed {seed_id}}}"
    ))
}

fn pull_request_url_of(id: &str) -> String {
    match PrId::parse(id) {
        Ok(pr) => format!("https://{}/{}/pull/{}", pr.host, pr.repo, pr.number),
        Err(_) => id.into(),
    }
}
