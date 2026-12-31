use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

use attn_asks::automation::ScheduleSpec;
use attn_documents::bot::Bot;
use attn_foundation::command::HandlerError;
use attn_foundation::launchmodel::ModelChoice;
use attn_foundation::protocol::RefusedError;
use attn_foundation::who::{MemberKey, Party};
use attn_garden::crew::Member;
use attn_garden::inbox::Receipt;
use attn_harness::chatlog::NoticeEvent;
use attn_harness::harness::BotTold;
use attn_protocol::{
    Ask, AutomationState, AutomationVersion, Bot as WireBot, BotExchange, BotFact, BotSkillChange,
    BotSkillShown, CrewCloseResult, CrewMember, CrewSetMessage, CrewStartResult, PR, SessionID,
};
use attn_rt::CancelCtx;
use attn_rt::receive::Denied;
use attn_session_monitor::Policy;
use attn_store::{Ask as StoredAsk, AutomationDefinition, AutomationRun, RoutineChat, StoreError};

use attnd_base::crew::CannotStart;
use attnd_base::crew::automation_provenance::StartingRun;
use attnd_base::crew::automations_actions::NextRun;
use attnd_base::crew::bot_turns::BotSaid;
use attnd_base::crew::crew_set::SetMember;
use attnd_base::crew::crew_start::{BeforeStart, CrewPriming, CrewStartRequest};
use attnd_base::crew::members::{CrewAsker, Roster, RosterError};
use attnd_macros::interface;
use attnd_state::daemon::Daemon;

#[interface(crew)]
pub trait CrewInterface {
    async fn holding_crew_starts(&self) -> tokio::sync::MutexGuard<'_, ()>;
    async fn holding_automations(&self) -> tokio::sync::MutexGuard<'_, ()>;
    async fn starting_runs(&self) -> HashMap<SessionID, StartingRun>;
    async fn starting_run(&self, session: &str) -> Option<StartingRun>;
    async fn session_in_automations_queue(&self, session: &str) -> bool;
    async fn automations_asked(
        &self,
        profile: &str,
        ids: &[i64],
    ) -> Result<Vec<AutomationDefinition>, StoreError>;
    async fn automation_state(
        &self,
        definition: &AutomationDefinition,
    ) -> Result<AutomationState, StoreError>;
    async fn automation_version_views(&self, id: i64)
    -> Result<Vec<AutomationVersion>, StoreError>;
    async fn automation_next_run(
        &self,
        definition: &AutomationDefinition,
        schedule: &ScheduleSpec,
        now: SystemTime,
    ) -> Option<NextRun>;
    async fn set_automation_paths(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: i64,
        scope: &str,
        paths: &BTreeMap<&str, &str>,
        by: SessionID,
    ) -> Result<AutomationDefinition, HandlerError>;
    async fn cancel_automation_run(
        self: &Arc<Self>,
        run: &AutomationRun,
        reason: &str,
        message: &str,
    ) -> Result<(), HandlerError>;
    async fn observe_github_review_requests(
        self: &Arc<Self>,
        host: &str,
        prs: &[PR],
        observed_at: SystemTime,
    );
    async fn recover_automations(self: &Arc<Self>, home: &CancelCtx);
    async fn rename_bot_or_routine_of(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        name: &str,
        by: &str,
    ) -> Option<Result<(), HandlerError>>;
    async fn routine_chat_of_session(&self, session: &str) -> Option<RoutineChat>;
    async fn bots_by_session(&self) -> HashMap<String, Bot>;
    async fn keeps_routine_chat(&self, session: &str) -> bool;
    async fn require_crew_request_in_profile(
        &self,
        selected: &str,
        named: &str,
    ) -> Result<(), Denied>;
    async fn same_bot_runs(&self, one: &str, other: &str) -> bool;
    async fn routine_of_session(&self, session: &str) -> Option<i64>;
    async fn crew_bound_sessions(&self) -> HashSet<SessionID>;
    async fn launch_requester(&self, session: &str, otherwise: &str) -> String;
    fn policy_of(&self, session: &str) -> Policy;
    async fn place_bot_question(self: &Arc<Self>, bot: &Bot, asked: &Ask);
    fn settle_worker_questions(self: &Arc<Self>, bot: &str);
    async fn pass_on(
        self: &Arc<Self>,
        from: &SessionID,
        bot: &Bot,
        asked: StoredAsk,
    ) -> Result<(), HandlerError>;
    async fn show_message_sent_alone(self: &Arc<Self>, session: &str);
    async fn standalone_is_newest(&self, session: &str, said: &BotSaid) -> bool;
    async fn said_earlier(&self, session: &str, said: &BotSaid) -> bool;
    async fn bot_last_said(&self, session: &str) -> BotSaid;
    fn bot_chat_seen(&self, session: &str) -> bool;
    async fn settle_seen_bot_chats(self: &Arc<Self>);
    fn bots_on(&self) -> bool;
    async fn bot_named(&self, profile: &str, named: &str) -> Result<Bot, HandlerError>;
    async fn bot_of_session(&self, session: &str) -> Option<Bot>;
    async fn bots_for(&self, profile: &str) -> Vec<WireBot>;
    async fn bot_exchanges(&self, profile: &str, ids: &[String]) -> Vec<BotExchange>;
    async fn bot_folder(&self, bot: &Bot) -> String;
    async fn attn_remembers_for(&self, session: &str) -> bool;
    async fn bot_skill_list(&self, bot: &Bot) -> String;
    async fn bot_memory_shown(&self, bot: &Bot) -> Vec<BotFact>;
    async fn bot_skills_shown(&self, bot: &Bot) -> Vec<BotSkillShown>;
    async fn bot_skill_change(
        &self,
        bot: &str,
        skill: &str,
        version: i64,
    ) -> Option<BotSkillChange>;
    async fn files_changed_for_bots(self: &Arc<Self>, root: &str, paths: &[String]);
    fn keep_skills_after_run(self: &Arc<Self>, session: &str);
    async fn bot_notes(
        &self,
        unnamed_1: &CancelCtx,
        session: &str,
        told: BotTold,
    ) -> (Vec<String>, BotTold);
    async fn require_member_harness(&self, party: &Party) -> Result<(), CannotStart>;
    async fn ensure_chiefs_deferred(self: &Arc<Self>) -> Vec<String>;
    async fn chief_member(&self, profile: &str) -> Option<Member>;
    async fn end_commands_of_profile(&self, profile: &str);
    async fn profile_delete_refusal(&self, profile: &str) -> Result<(), StoreError>;
    async fn chief_party(&self, profile: &str) -> Option<Party>;
    async fn profile_chiefs(&self) -> HashMap<String, SessionID>;
    async fn chief_of_profile(&self, profile: &str) -> Option<SessionID>;
    async fn is_chief_of_staff_session(&self, session: &str) -> bool;
    async fn crew_close(
        &self,
        asker: &CrewAsker,
        named: &str,
    ) -> Result<CrewCloseResult, HandlerError>;
    async fn request_crew_close(
        &self,
        member: &Member,
        session: &SessionID,
    ) -> Result<Receipt, HandlerError>;
    async fn crew_live_session(
        &self,
        member: &Member,
    ) -> Result<Result<SessionID, String>, HandlerError>;
    async fn crew_members_with_homes(&self, profile: &str) -> Result<i64, StoreError>;
    async fn validate_crew_bound_launch_dir(
        &self,
        session: &str,
        dir: &str,
    ) -> Result<String, RosterError>;
    async fn revive_members_interrupted_session(self: &Arc<Self>, key: &str) -> bool;
    async fn retired_member_refusal(&self, key: &MemberKey) -> Option<RefusedError>;
    async fn crew_set(
        self: &Arc<Self>,
        asker: &CrewAsker,
        asked: &CrewSetMessage,
    ) -> Result<SetMember, HandlerError>;
    async fn crew_start_asked(
        self: &Arc<Self>,
        asker: &CrewAsker,
        named: &str,
        agent: &str,
        request: CrewStartRequest,
    ) -> Result<CrewStartResult, HandlerError>;
    async fn crew_start(self: &Arc<Self>, key: &MemberKey)
    -> Result<CrewStartResult, HandlerError>;
    async fn crew_start_session(
        self: &Arc<Self>,
        key: &str,
        agent: &str,
        before_start: Option<BeforeStart>,
        request: CrewStartRequest,
    ) -> Result<CrewStartResult, HandlerError>;
    async fn crew_charter_text(&self, member: &Member) -> String;
    async fn crew_prime_for_session(
        &self,
        session: &str,
        agent_tools: bool,
    ) -> Result<Option<CrewPriming>, HandlerError>;
    async fn crew_profile_id(&self, key: &MemberKey) -> String;
    async fn crew_member(&self, key: &str) -> Result<Member, RosterError>;
    async fn crew_member_in(
        &self,
        profile: &str,
        named: &str,
    ) -> Result<Option<Member>, RosterError>;
    async fn crew_member_named(&self, profile: &str, named: &str) -> Result<Member, RosterError>;
    async fn read_crew_members(&self) -> Result<Roster, RosterError>;
    async fn crew_binding_live(&self, member: &Member) -> bool;
    async fn live_session_of(&self, party: &Party) -> Option<SessionID>;
    async fn claim_crew_binding(
        &self,
        key: &str,
        session: &SessionID,
    ) -> Result<String, RosterError>;
    async fn release_crew_binding_if_session(&self, session: &str);
    async fn release_exited_crew_binding(&self, session: &str);
    fn take_crew_exited_session(&self, key: &str) -> Option<SessionID>;
    async fn crew_members_by_session(&self) -> HashMap<SessionID, Member>;
    async fn crew_member_bound_to_session(&self, session: &str) -> Option<Member>;
    async fn crew_session_bound_to(&self, key: &str) -> Result<Option<SessionID>, RosterError>;
    async fn crew_member_for_session(&self, session: &str) -> Option<Member>;
    async fn crew_for_profile(&self, profile: &str) -> Vec<CrewMember>;
    async fn crew_member_name(&self, key: &str) -> String;
    async fn record_member_session(&self, key: &str, session: &SessionID);
    async fn crew_member_keyed(&self, named: &str) -> Option<Member>;
    fn crew_start_model(
        &self,
        member: &Member,
        agent: &str,
        kind: &attn_protocol::SessionKind,
    ) -> ModelChoice;
    fn crew_start_effort(
        &self,
        member: &Member,
        agent: &str,
        kind: &attn_protocol::SessionKind,
    ) -> Option<String>;
    async fn note_on_run(
        &self,
        ctx: &CancelCtx,
        session: &str,
        event: NoticeEvent,
        text: &str,
    ) -> Result<(), HandlerError>;
    async fn worker_started(self: &Arc<Self>, worker: &str);
    async fn bot_running(&self, session: &str) -> Option<Bot>;
    async fn running_for_bots(&self, profile: &str) -> HashMap<String, i64>;
    async fn require_automation_in_profile(&self, selected: &str, id: i64) -> Result<(), Denied>;
}
