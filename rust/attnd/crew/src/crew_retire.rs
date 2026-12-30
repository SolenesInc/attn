use std::sync::Arc;

use attn_foundation::command::{Caller, CrewRetireArgs, HandlerError, Then};
use attn_foundation::crashpoint;
use attn_foundation::protocol::RefusedError;
use attn_foundation::who::{Actor, MemberKey, Party};
use attn_garden::crew::Member;
use attn_garden::garden::{Ask, Verb, held};
use attn_machine::jobs::{Failure, Job, State, encode};
use attn_protocol::go_values::{REFUSAL_CONFLICT, STATUS_GROWING};
use attn_protocol::{CrewCloseResult, CrewRetireResult};
use attn_rt::CancelCtx;
use attn_store::CrewRetireFacts;
use serde::{Deserialize, Serialize};

use crate::commands_crew::{asker_of, failed as refused};
use crate::crew_jobs::{job_of, unlimited};
use crate::prelude::*;
use attnd_base::crew::crew_jobs::{MEMBER_RETIRED_KIND, RetiredMember};
use attnd_base::crew::{failed, retired_member_error};
use attnd_base::daemon::facts::{ASK_CLOSED, CREW_UPDATED};
use attnd_base::garden::notes::NewNote;
use attnd_base::garden::transitions::MoveAsked;
use attnd_base::pausepoints::{CREW_CLAIM_RELEASING, CREW_CLOSE_REQUESTED, CREW_MEMBER_RETIRED};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

pub fn register(f: &mut Features) {
    f.catalog_legacy("crew retire", Daemon::run_crew_retire);
    f.job(
        MEMBER_RETIRED_KIND,
        Runs::AtHome,
        unlimited(),
        |d, ctx, job| async move {
            let retired: RetiredMember = job.decode_payload()?;
            let followed = d.follow_retirement(&ctx, &job.id, &retired).await;
            encode(&followed.map_err(|err| match ctx.err() {
                Some(_) => Failure::not_now(err.to_string()),
                None => err.to_string().into(),
            })?)
        },
    );
}

#[derive(Default, Serialize, Deserialize)]
pub struct RetirementFollowed {
    stopped_watches: usize,
    released_seeds: Vec<String>,
    /// None when the member was restored first.
    closed: Option<CrewCloseResult>,
}

fn followed_retirement(name: &str, job: Option<Job>) -> Result<RetirementFollowed, HandlerError> {
    let why = match job {
        Some(job) if job.state == State::Done => {
            return Ok(serde_json::from_str(&job.result)?);
        }
        Some(job) => job.last_error,
        None => "the background jobs are stopped, and it is done when they run again".into(),
    };
    Err(format!(
        "{name} is retired, but releasing their work and closing their session failed: {why}"
    )
    .into())
}

fn chief_refuses_retire(member: &Member) -> Result<(), RefusedError> {
    if !member.chief {
        return Ok(());
    }
    let refusal = format!(
        "{} is this profile's Chief and can't be retired; its session can close: {{attn crew close chief}}",
        member.name
    );
    Err(RefusedError::new(REFUSAL_CONFLICT, refusal))
}

#[methods]
impl Daemon {
    async fn run_crew_retire(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: CrewRetireArgs,
    ) -> Result<Then, HandlerError> {
        let asker = asker_of(caller);
        let member = self.crew_asked_member(&asker, &args.member).await;
        let member = member.map_err(refused("retire"))?;
        let retired = self.retire_crew_member(&member).await;
        Then::answer(&retired.map_err(refused("retire"))?)
    }

    /// Why the member can be given no work, or None when it is not retired.
    pub async fn retired_member_refusal(&self, key: &MemberKey) -> Option<RefusedError> {
        let member = self.crew_member(key.as_str()).await.ok()?;
        member.retired.then(|| retired_member_error(&member).0)
    }

    async fn retire_crew_member(
        self: &Arc<Self>,
        member: &Member,
    ) -> Result<CrewRetireResult, HandlerError> {
        chief_refuses_retire(member)?;
        let key = member.key.as_ref().ok_or("the member has no key")?;
        let facts = CrewRetireFacts {
            updated: CREW_UPDATED.into(),
            ask_closed: ASK_CLOSED.into(),
        };
        let follow_up = RetiredMember {
            profile: member.profile_id.clone(),
            member: member.id.clone(),
        };
        let job = job_of(MEMBER_RETIRED_KIND, &follow_up)?;
        let id = job.id.clone();
        let saving = async {
            let _starting = self.crew.starts.lock().await;
            let at = self.clock.wall();
            let retiring = self
                .store
                .retire_crew_member(key, at, Some(facts), Some(job));
            let retirement = retiring.await?;
            crashpoint::at(CREW_MEMBER_RETIRED).await;
            self.cleanup_closed_asks(&retirement.closed_asks).await;
            Ok(retirement)
        };
        let (retirement, followed) = self.save_and_follow(&id, saving).await?;
        let RetirementFollowed {
            stopped_watches,
            released_seeds,
            closed,
        } = followed_retirement(&member.name, followed)?;
        let address = Party::member(key.clone()).address();
        let unread = self.store.inbox_attempt(&address).await?.unread;
        let (retired, revision) = self.crew_member_record(&member.id).await?;
        Ok(CrewRetireResult {
            already_retired: retirement.already_retired,
            closed_asks: retirement.closed_asks,
            removed_watches: (retirement.removed_watches + stopped_watches) as i64,
            released_seeds,
            close: closed.filter(|closed| !closed.already_closed),
            unread: unread as i64,
            member: self.crew_member_wire(&retired, revision).await,
        })
    }

    /// Safe to run twice: then a seed can get the note of its release twice.
    async fn follow_retirement(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        job: &str,
        retired: &RetiredMember,
    ) -> Result<RetirementFollowed, HandlerError> {
        let member = self.crew_member(&retired.member).await?;
        if !member.retired {
            return Ok(RetirementFollowed::default());
        }
        let key = member.key.as_ref().ok_or("the member has no key")?;
        let stopped_watches = self.stop_member_pull_request_watches(key).await?;
        let released_seeds = self.release_retired_claims(&member, key).await?;
        ctx.wait(self.recovery_settled()).await?;
        let closed = {
            let _starting = self.crew.starts.lock().await;
            let member = self.crew_member(&retired.member).await?;
            self.close_crew_member(member, job).await?
        };
        crashpoint::at(CREW_CLOSE_REQUESTED).await;
        Ok(RetirementFollowed {
            stopped_watches,
            released_seeds,
            closed: Some(closed),
        })
    }

    async fn stop_member_pull_request_watches(
        &self,
        key: &MemberKey,
    ) -> Result<usize, HandlerError> {
        let address = Party::member(key.clone()).address();
        let mut watches = self.store.pull_request_watches().await;
        watches.retain(|watch| watch.to == address);
        let mut stopped = 0;
        for watch in watches {
            let pr = &watch.pr_id;
            let changed = self
                .store
                .stop_pull_request_watch(address.clone(), pr)
                .await;
            let changed = changed
                .map_err(|err| failed(&format!("stop watching pull request {pr}"), err.into()))?;
            if changed {
                stopped += 1;
                self.publish_membership_changed(pr, &watch.session_id).await;
            }
        }
        Ok(stopped)
    }

    async fn release_retired_claims(
        self: &Arc<Self>,
        member: &Member,
        key: &MemberKey,
    ) -> Result<Vec<String>, HandlerError> {
        let read = self.read_garden(&member.profile_id).await?;
        let mut tended = held(read.seeds(), key);
        tended.retain(|seed| seed.status == STATUS_GROWING);
        let mut released = Vec::new();
        for seed in tended {
            let id = &seed.id;
            let body = format!("{} was retired, so attn released their claim.", member.name);
            let notes = self.read_every_note(id).await;
            let notes =
                notes.map_err(|err| failed(&format!("read the notes of {id}"), err.into()))?;
            if notes.first().is_none_or(|newest| newest.body != body) {
                let note = NewNote {
                    body: &body,
                    ..NewNote::default()
                };
                let noted = self.append_seed_note(id, Some(Actor::ATTN), note).await;
                noted.map_err(|err| failed(&format!("note the release of {id}"), err.into()))?;
            }
            crashpoint::at(CREW_CLAIM_RELEASING).await;
            let replant = MoveAsked {
                id,
                verb: Verb::Replant,
                ask: Ask {
                    actor: Some(Actor::ATTN),
                    force: true,
                    ..Ask::default()
                },
                comment: "",
                expected: None,
            };
            let moved = self.move_seed(replant).await;
            moved.map_err(|err| failed(&format!("release {id}"), err.into()))?;
            released.push(id.clone());
        }
        Ok(released)
    }
}
