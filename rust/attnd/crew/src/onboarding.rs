use std::sync::Arc;

use attn_foundation::command::{Caller, HandlerError, Then};
use attn_garden::crew::{CHIEF_ALIAS, FirstDay, Member};
use attn_protocol::{OnboardingPath, OnboardingResult, ProfileRef};
use attn_rt::CancelCtx;
use serde::Deserialize;

use crate::prelude::*;
use attnd_base::crew::members::CrewAsker;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct NoArgs {}

#[derive(Clone, Copy)]
enum Action {
    Show,
    Done,
    Again,
}

impl Action {
    pub fn name(self) -> &'static str {
        match self {
            Action::Show => "show",
            Action::Done => "done",
            Action::Again => "again",
        }
    }

    fn apply(self, chief: &mut Member) {
        chief.first_day = match (self, chief.first_day.take()) {
            (Action::Show, day) => day,
            (Action::Done, _) => None,
            (Action::Again, day) => Some(FirstDay {
                onboarding: OnboardingPath::Full,
                ..day.unwrap_or_default()
            }),
        };
    }
}

pub fn register(f: &mut Features) {
    f.catalog_legacy("onboarding", Daemon::run_onboarding);
    f.catalog_legacy("onboarding done", Daemon::run_onboarding_done);
    f.catalog_legacy("onboarding again", Daemon::run_onboarding_again);
}

#[methods]
impl Daemon {
    async fn run_onboarding(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        _: NoArgs,
    ) -> Result<Then, HandlerError> {
        self.onboard(caller, Action::Show).await
    }

    async fn run_onboarding_done(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        _: NoArgs,
    ) -> Result<Then, HandlerError> {
        self.onboard(caller, Action::Done).await
    }

    async fn run_onboarding_again(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        _: NoArgs,
    ) -> Result<Then, HandlerError> {
        self.onboard(caller, Action::Again).await
    }

    async fn onboard(&self, caller: Caller, action: Action) -> Result<Then, HandlerError> {
        let asker = CrewAsker {
            session: caller.session,
            profile: ProfileRef::new(caller.profile),
        };
        let shown = self.onboarding(&asker, action).await;
        Then::answer(&shown.map_err(|err| attnd_base::crew::failed("onboarding", err))?)
    }

    async fn onboarding(
        &self,
        asker: &CrewAsker,
        action: Action,
    ) -> Result<OnboardingResult, HandlerError> {
        let mut chief = self.crew_asked_member(asker, CHIEF_ALIAS).await?;
        if !matches!(action, Action::Show) {
            let change = |member: &mut Member| {
                action.apply(member);
                true
            };
            chief = self.update_crew_member(&chief.id, change).await?;
            self.logf(&format!(
                "chief: {} ran onboarding {} for {} in profile {}",
                asker.session,
                action.name(),
                chief.name,
                chief.profile_id
            ));
        }
        Ok(OnboardingResult {
            configured: !chief.agent.is_empty(),
            pending: chief.pending_onboarding(),
            chief: chief.name,
        })
    }
}
