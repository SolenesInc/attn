use std::sync::Arc;

use attn_foundation::command::{Caller, CrewRetireArgs, HandlerError, Then};
use attn_foundation::protocol::RefusedError;
use attn_foundation::who::{Actor, MemberKey, Party};
use attn_garden::crew::Member;
use attn_garden::garden::{Ask, Verb, held};
use attn_protocol::CrewRetireResult;
use attn_protocol::go_values::{CREW_KEY_REF_PREFIX, REFUSAL_CONFLICT, STATUS_GROWING};
use attn_rt::CancelCtx;
use attn_store::CrewRetireFacts;

use crate::commands_crew::{asker_of, failed};
use crate::prelude::*;
use attnd_base::crew::members::CrewAsker;
use attnd_base::crew::retired_member_error;
use attnd_base::daemon::facts::{ASK_CLOSED, CREW_UPDATED};
use attnd_base::garden::notes::NewNote;
use attnd_base::garden::transitions::MoveAsked;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.catalog("crew retire", Daemon::run_crew_retire);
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
        let member = member.map_err(failed("retire"))?;
        let retired = self.retire_crew_member(&member).await;
        Then::answer(&retired.map_err(failed("retire"))?)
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
        let retirement = {
            let _starting = self.crew.starts.lock().await;
            let at = self.clock.wall();
            self.store.retire_crew_member(key, at, Some(facts)).await?
        };
        self.cleanup_closed_asks(&retirement.closed_asks).await;
        self.announce_committed().await;
        let stopped = self.stop_member_pull_request_watches(key).await?;
        let released_seeds = self.release_retired_claims(member, key).await?;
        let asker = CrewAsker {
            profile: member.profile_id.clone(),
            ..CrewAsker::default()
        };
        let named = format!("{CREW_KEY_REF_PREFIX}{}", member.id);
        let closed = self.crew_close(&asker, &named).await?;
        let address = Party::member(key.clone()).address();
        let unread = self.store.inbox_attempt(&address).await?.unread;
        let (retired, revision) = self.crew_member_record(&member.id).await?;
        Ok(CrewRetireResult {
            already_retired: retirement.already_retired,
            closed_asks: retirement.closed_asks,
            removed_watches: (retirement.removed_watches + stopped) as i64,
            released_seeds,
            close: (!closed.already_closed).then_some(closed),
            unread: unread as i64,
            member: self.crew_member_wire(&retired, revision).await,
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
            let changed = changed.map_err(|err| {
                attnd_base::crew::failed(&format!("stop watching pull request {pr}"), err.into())
            })?;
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
            moved.map_err(|err| attnd_base::crew::failed(&format!("release {id}"), err.into()))?;
            let body = format!("{} was retired, so attn released their claim.", member.name);
            let note = NewNote {
                body: &body,
                ..NewNote::default()
            };
            let noted = self.append_seed_note(id, Some(Actor::ATTN), note).await;
            noted.map_err(|err| {
                attnd_base::crew::failed(&format!("note the release of {id}"), err.into())
            })?;
            released.push(id.clone());
        }
        Ok(released)
    }
}
