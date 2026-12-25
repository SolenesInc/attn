use attn_documents::bot::Bot;
use attn_protocol::Ask;
use attn_protocol::go_values::REFUSAL_INVALID_INPUT;
use std::time::SystemTime;

use attn_foundation::command::HandlerError;
use attn_foundation::protocol::{RefusedError, cli_text};
use attn_foundation::setting::{BOTS_ENABLED, CHAT_AGENTS_ENABLED, MODULES_ENABLED, parse_bool};
use attn_foundation::who::{MemberKey, Party};
use attn_garden::crew;
use attn_protocol::go_values::REFUSAL_CONFLICT;
use attn_protocol::{CrewStartResult, PR};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_rt::receive::Denied;
use attn_store::RoutineChat;

use crate::daemon::Daemon;

/// The namespace of the crew's documents, and what a caller is told to use instead.
pub const NAMESPACE: (&str, &str) = (
    "core/crew",
    "use attn crew commands to read or change crew in your profile",
);

impl Daemon {
    /// Starts the automations that wait for a review request. None runs yet.
    pub async fn observe_github_review_requests(&self, _: &str, _: &[PR], _: SystemTime) {}

    /// Starts what the automations missed while the home was away. None runs yet.
    pub async fn recover_automations(&self, _: &CancelCtx) {}

    pub fn bots_on(&self) -> bool {
        let needed = [&BOTS_ENABLED, &CHAT_AGENTS_ENABLED, &MODULES_ENABLED];
        needed
            .iter()
            .all(|setting| parse_bool(&self.setting(setting)))
    }

    pub async fn routine_chat_of_session(&self, session: &str) -> Option<RoutineChat> {
        let chat = self
            .store
            .routine_chat_of_session(&session.to_string())
            .await;
        chat.unwrap_or_else(|err| {
            self.logf(&format!(
                "routines: read the routine of session {session}: {err}"
            ));
            None
        })
    }

    /// Whether the session is the chat of a routine, which outlives its tile while bots are on.
    pub async fn keeps_routine_chat(&self, session: &str) -> bool {
        self.bots_on() && self.routine_chat_of_session(session).await.is_some()
    }

    /// Go's retiredCrewMember and its error. No member can be retired here yet, but one that Go retired stays so.
    pub async fn retired_member_refusal(&self, member: &MemberKey) -> Option<RefusedError> {
        let member = self.crew_member(member.as_str()).await.ok()?;
        let name = member.name;
        member.retired.then(|| {
            let refusal =
                format!("{name} is retired; {{attn crew restore {name}}} brings them back");
            RefusedError::new(REFUSAL_CONFLICT, refusal)
        })
    }

    /// Go's requireCrewRequestInProfile: refuses a request that names another profile, a session of one, or a member of one.
    pub async fn require_crew_request(
        &self,
        selected: &str,
        profile: Option<&str>,
        session: Option<&str>,
        named: &str,
    ) -> Result<(), Denied> {
        self.require_client_profile(selected, profile.unwrap_or_default())
            .await?;
        self.require_session_in_profile(selected, session.unwrap_or_default())
            .await?;
        self.require_crew_request_in_profile(selected, named).await
    }

    /// A member of no profile is refused by the command itself.
    pub async fn require_crew_request_in_profile(
        &self,
        selected: &str,
        named: &str,
    ) -> Result<(), Denied> {
        let named = named.trim();
        if named.is_empty() || matches!(self.crew_member_in(selected, named).await, Ok(Some(_))) {
            return Ok(());
        }
        let elsewhere = self.crew_member_keyed(named).await;
        if !elsewhere
            .is_some_and(|member| !member.profile_id.is_empty() && member.profile_id != selected)
        {
            return Ok(());
        }
        let profile = self.store.get_profile(selected).await;
        let profile = profile.map(|profile| profile.name).unwrap_or_default();
        let profile = if profile.is_empty() {
            selected
        } else {
            &profile
        };
        Err(Denied {
            reason: cli_text(&format!(
                "no crew member named {} in profile {}; {{attn crew list}} names the roster",
                quote(named),
                quote(profile)
            ))
            .into_owned(),
        })
    }

    /// Go's crewStart.
    pub async fn crew_start(&self, member: &MemberKey) -> Result<CrewStartResult, HandlerError> {
        Err(format!("{member} cannot be started yet").into())
    }

    /// The bot that runs its chat in the session.
    pub async fn bot_of_session(&self, session: &str) -> Option<Bot> {
        let bot = self.store.bot_of_session(&session.to_string()).await;
        let bot = bot.unwrap_or_else(|err| {
            self.logf(&format!("bots: read the bot of session {session}: {err}"));
            None
        });
        bot.map(|bot| bot.bot)
    }

    /// The bot that runs in the session, in its own chat or in the chat of one of its routines.
    async fn bot_running(&self, session: &str) -> Option<String> {
        if session.is_empty() {
            return None;
        }
        if let Some(bot) = self.bot_of_session(session).await {
            return Some(bot.id);
        }
        let id = self.routine_chat_of_session(session).await?.bot;
        let bots = self.store.all_bots().await.unwrap_or_else(|err| {
            self.logf(&format!(
                "routines: read the bot of session {session}: {err}"
            ));
            Vec::new()
        });
        bots.iter().any(|bot| bot.bot.id == id).then_some(id)
    }

    pub async fn same_bot_runs(&self, one: &str, other: &str) -> bool {
        let bot = self.bot_running(one).await;
        bot.is_some() && bot == self.bot_running(other).await
    }

    /// Shows the ask in the chat of the bot that asked. No chat runs yet, so no bot asks.
    pub async fn place_bot_question(&self, _bot: &Bot, _asked: &Ask) {}

    /// Refuses a member that nobody has given a harness, so that mail for it does not wait for a start that cannot come.
    pub async fn require_member_harness(&self, party: &Party) -> Result<(), HandlerError> {
        let Some(key) = party.as_member() else {
            return Ok(());
        };
        let member = self.crew_member(key.as_str()).await.ok();
        let Some(member) = member.filter(|member| member.harness().is_empty()) else {
            return Ok(());
        };
        let alias = match member.chief {
            true => crew::CHIEF_ALIAS,
            false => &member.name,
        };
        let refusal = format!(
            "{} has no harness yet; pick one with {{attn crew set {alias} --agent <harness> --model <model>}}",
            member.name
        );
        Err(RefusedError::new(REFUSAL_INVALID_INPUT, refusal).into())
    }
}
