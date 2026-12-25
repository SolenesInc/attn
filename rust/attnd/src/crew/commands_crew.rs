use std::error::Error;
use std::fmt;
use std::sync::Arc;

use attn_foundation::command::{
    Caller, CrewListArgs, CrewRestoreArgs, HandlerError, Refusal, Then,
};
use attn_foundation::who::Party;
use attn_protocol::{CrewListResult, CrewRestoreResult};
use attn_rt::CancelCtx;
use attn_rt::bus::Event;

use super::members::CrewAsker;
use crate::daemon::facts::CREW_UPDATED;
use crate::daemon::{Daemon, Features};

pub fn register(f: &mut Features) {
    f.catalog("crew list", Daemon::run_crew_list);
    f.catalog("crew restore", Daemon::run_crew_restore);
}

/// Go's fmt.Errorf("crew list: %w", err): what the error refuses is still found behind it.
#[derive(Debug)]
struct Failed {
    verb: &'static str,
    cause: HandlerError,
}

impl fmt::Display for Failed {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "crew {}: {}", self.verb, self.cause)
    }
}

impl Error for Failed {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&*self.cause)
    }
}

fn failed(verb: &'static str) -> impl FnOnce(HandlerError) -> HandlerError {
    move |cause| match cause.is::<Refusal>() {
        true => cause,
        false => Failed { verb, cause }.into(),
    }
}

fn asker_of(caller: Caller) -> CrewAsker {
    CrewAsker {
        session: caller.session,
        profile: caller.profile,
    }
}

impl Daemon {
    async fn run_crew_list(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: CrewListArgs,
    ) -> Result<Then, HandlerError> {
        let listed = self.crew_list(&asker_of(caller), args.all).await;
        Then::answer(&listed.map_err(failed("list"))?)
    }

    async fn crew_list(
        &self,
        asker: &CrewAsker,
        retired_too: bool,
    ) -> Result<CrewListResult, HandlerError> {
        let profile = self.crew_asker_profile(asker).await?;
        let roster = self.read_crew_members().await?;
        let shown = roster.members.iter();
        let shown =
            shown.filter(|member| member.profile_id == profile && (retired_too || !member.retired));
        let mut members = Vec::new();
        for member in shown {
            let revision = roster.revision(member);
            members.push(self.crew_member_wire(member, revision).await);
        }
        Ok(CrewListResult { members })
    }

    async fn run_crew_restore(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: CrewRestoreArgs,
    ) -> Result<Then, HandlerError> {
        let restored = self.crew_restore(&asker_of(caller), &args.member).await;
        Then::answer(&restored.map_err(failed("restore"))?)
    }

    async fn crew_restore(
        &self,
        asker: &CrewAsker,
        named: &str,
    ) -> Result<CrewRestoreResult, HandlerError> {
        let member = self.crew_asked_member(asker, named).await?;
        let updated = vec![Event::new(CREW_UPDATED, &member.id)];
        let restored = {
            let _starting = self.crew.starts.lock().await;
            self.store.restore_crew_member(&member.id, updated).await?
        };
        if restored {
            self.announce_committed().await;
        }
        if let Some(key) = &member.key {
            self.kick_inbox(&Party::member(key.clone()).address());
        }
        let (member, revision) = self.crew_member_record(&member.id).await?;
        Ok(CrewRestoreResult {
            member: self.crew_member_wire(&member, revision).await,
            already_active: !restored,
        })
    }
}
