use std::collections::HashSet;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::command::{Caller, HandlerError, Refusal, Then};
use attn_foundation::who::Address;
use attn_garden::garden::Seed;
use attn_garden::inbox::{Item, Receipt};
use attn_harness::Error;
use attn_harness::chatlog::Log;
use attn_harness::harness::{AgentTools, ChatAdapter, Choice, Kind, NoChat, Refused, TurnUse};
use attn_links::bridge::CourierHold;
use attn_machine::courier::Screen;
use attn_protocol::{
    AgentTurnAction, AgentTurnOutcome, ApprovalRuleRevokeMessage, AttachmentGetMessage,
    ChatApproveMessage, ChatModelMessage, ChatSendMessage, ChatWatchMessage, Session, SessionID,
    SpawnSessionMessage,
};
use attn_ptyhost::harnesshost::Hosts;
use attn_rt::CancelCtx;
use attn_rt::receive::{From, PartError};
use attn_store::SeedWait;

use attnd_base::agents::agent_peek::NoPeek;
use attnd_base::agents::agent_tools::AgentCall;
use attnd_base::agents::chat_page::PageAsked;
use attnd_base::agents::chat_watch::NotCarried;
use attnd_base::agents::inbox_delivery::{Recipient, Result as InboxDeliveryResult};
use attnd_base::daemon::route::Nothing;
use attnd_macros::interface;
use attnd_state::agents::agent_credential::AgentKey;
use attnd_state::agents::agent_tools::{Audience, OfferedTools};
use attnd_state::daemon::Daemon;

#[interface(agents)]
pub trait AgentsInterface {
    async fn save_attachment(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        asked: AttachmentGetMessage,
        file: File,
        held: &Path,
        out: &str,
    ) -> Result<(), HandlerError>;
    async fn agent_key(&self) -> std::result::Result<&AgentKey, String>;
    async fn tools_of_server(&self, subject: &str) -> Option<AgentTools>;
    async fn tools_of_terminal(&self, terminal: &str) -> Option<AgentTools>;
    async fn tools_of_chat(&self, session: &str) -> Option<AgentTools>;
    async fn carries_agent_tools(&self, agent: &str, kind: Kind) -> bool;
    async fn session_carries_agent_tools(&self, session: &str) -> bool;
    async fn address_carries_agent_tools(&self, address: &Address) -> bool;
    async fn session_of_caller(&self, caller: &Caller) -> Option<Session>;
    async fn agent_peek_target(&self, caller: &Caller, target: &str) -> Result<Session, NoPeek>;
    async fn ensure_available_agent_skills(&self);
    async fn ensure_plugin_skills(&self);
    async fn available_delegation_harnesses(&self) -> Vec<String>;
    async fn ensure_enabled_workflow_skills(&self);
    fn offered_tools(&self, to: Audience) -> Arc<OfferedTools>;
    fn log_agent_command(&self, call: &AgentCall, what: &str, refusal: Option<&Refusal>);
    fn log_agent_refusal(&self, call: &AgentCall, what: &str, refusal: &Refusal);
    async fn run_agent_command(
        &self,
        ctx: CancelCtx,
        caller: Caller,
        name: &str,
        args: &str,
    ) -> Result<Then, Refusal>;
    async fn agent_turn(
        self: &Arc<Self>,
        session: &str,
        action: AgentTurnAction,
    ) -> Result<AgentTurnOutcome, PartError>;
    async fn revoke_approval_rule(self: Arc<Self>, from: From<Self>, m: ApprovalRuleRevokeMessage);
    async fn sync_attn_stack(&self, on: bool) -> Result<Option<String>, String>;
    async fn follow_attn_stack_setting(&self);
    async fn open_chat_log(&self) -> Result<Arc<Log>, Error>;
    async fn copy_chats(&self, to: &str) -> Result<Option<Vec<String>>, String>;
    fn chat_hosts(&self) -> Arc<Hosts>;
    fn chat_host_pids(&self) -> Vec<i32>;
    fn chat_agent_pids(&self) -> Vec<(String, i32)>;
    async fn chats_holding(&self, conversation: &str) -> Vec<String>;
    async fn sync_chat_desired(&self, session: &str, refused: Refused);
    async fn chat_left(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        to: &Choice,
    ) -> Result<(), Error>;
    async fn switch_chat(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        to: &Choice,
    ) -> Result<(), Error>;
    async fn chat_switch_failed(&self, session: &str);
    async fn relearn_monitor_adapter(&self, ctx: &CancelCtx, session: &str) -> Result<(), Error>;
    async fn relearn_monitor_adapter_locked(&self, session: &str);
    async fn send_to_chat(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        m: &ChatSendMessage,
    ) -> Result<(), PartError>;
    async fn answer_chat_call(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: ChatApproveMessage,
    ) -> Result<(), PartError>;
    async fn chat_picked_harness(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
    ) -> Result<String, PartError>;
    async fn choose_chat_model(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatModelMessage,
    ) -> Result<Nothing, PartError>;
    async fn match_chat_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        to: Choice,
    ) -> Result<(), PartError>;
    async fn user_acted_in_chat(&self, session: &str);
    async fn new_chat_harness(&self) -> String;
    async fn take_new_chat_default(&self, m: &mut SpawnSessionMessage);
    fn seen_chats(&self) -> HashSet<SessionID>;
    async fn route_courier(
        self: &Arc<Self>,
        m: &ChatWatchMessage,
        screen: Screen,
    ) -> Result<Arc<dyn CourierHold>, NotCarried>;
    async fn framed_chat_page(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        asked: PageAsked,
    ) -> Result<Option<Vec<u8>>, PartError>;
    async fn chat_profile_for(&self, profile: &str, session: &str) -> Result<(), NoChat>;
    async fn chat_of(&self, id: &str) -> Result<Arc<dyn ChatAdapter>, NoChat>;
    async fn call_is_live(&self, call: &AgentCall) -> bool;
    async fn send_to_inbox(&self, item: Item) -> Result<Receipt, HandlerError>;
    async fn deliver_saved_inbox(
        &self,
        to: &Address,
        item: &str,
        before_save: SystemTime,
    ) -> Receipt;
    async fn addressee_name(&self, of: &Address) -> Option<String>;
    async fn inbox_address_of(&self, session: &str) -> Address;
    async fn work_mail_of(&self, session: &str) -> Option<Address>;
    async fn tended_stake_of(&self, session: &str) -> Option<Seed>;
    async fn inbox_role_addresses(&self, session: &str) -> Vec<Address>;
    async fn inbox_addresses_of(&self, session: &str) -> Result<Vec<Address>, HandlerError>;
    fn kick_session_inbox_addresses(self: &Arc<Self>, session: SessionID);
    fn kick_inboxes(&self, addresses: &[Address]);
    async fn inbox_holder(&self, of: &Address) -> Option<Session>;
    fn kick_inbox(&self, of: &Address);
    async fn inbox_recipient(&self, of: &Address) -> InboxDeliveryResult<Recipient>;
    fn kick_session_inbox(&self, session: &str, state: &attn_protocol::SessionState);
    fn return_input(self: &Arc<Self>, session: &str, id: &str, text: &str, turn: TurnUse);
    fn place_returned(self: &Arc<Self>, session: &str);
    fn forget_tender_resume(&self, seed: &str);
    fn resume_blocked_until_stop(&self, seed: &str) -> String;
    fn tender_resume_blocked_by(&self, seed: &str, wait: &SeedWait) -> String;
    async fn kick_waiting_tenders_on(&self, host: &str);
    async fn unblock_tender_resume(&self, seed: &str);
    async fn tender_resume_mod_missed(&self, ctx: &CancelCtx, session: &SessionID, reason: &str);
}
