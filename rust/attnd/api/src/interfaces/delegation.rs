use std::collections::BTreeMap;
use std::sync::Arc;

use attn_documents::bot::Bot;
use attn_foundation::command::{HandlerError, Then};
use attn_foundation::who::Actor;
use attn_protocol::{
    DelegateMessage, DelegationOperation, Harness, Session, SessionDelegationRole, SessionID,
};
use attn_rt::CancelCtx;
use attn_store::{DelegationChanges, SessionClose};

use attnd_base::delegation::delegation_routing::MachineGroup;
use attnd_base::garden::dispatches::BotChats;
use attnd_macros::interface;
use attnd_state::daemon::Daemon;

#[interface(delegation)]
pub trait DelegationInterface {
    async fn install_workflow_skill(
        self: &Arc<Self>,
        message: &str,
        render: bool,
    ) -> Result<Then, HandlerError>;
    async fn in_delegation_chain(&self, caller: &str, profile: &str, target: &str) -> bool;
    async fn bot_chats(&self) -> BotChats;
    async fn bot_of_worker(&self, session: &str) -> Option<Bot>;
    async fn seed_of_worker(&self, session: &str) -> Option<String>;
    async fn chat_above_worker(&self, worker: &str) -> Option<SessionID>;
    async fn is_worker_of(&self, session: &str, above: &str) -> bool;
    async fn open_workers_of(&self, bot: &Bot) -> Vec<SessionID>;
    async fn open_workers_below(&self, chat: &str) -> Vec<SessionID>;
    async fn show_workers(&self, sessions: &mut [Session]);
    fn delegation_changes(&self) -> &DelegationChanges;
    async fn start_delegation(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: DelegateMessage,
        by: Option<Actor>,
    ) -> Result<DelegationOperation, HandlerError>;
    async fn end_delegation_of_closed(self: &Arc<Self>, session: &str, closed: &SessionClose);
    async fn delegation_operation(
        &self,
        profile: &str,
        id: &str,
    ) -> Result<DelegationOperation, HandlerError>;
    async fn delegation_harnesses(&self) -> Vec<Harness>;
    async fn session_delegation_role(&self, session: &str) -> Option<SessionDelegationRole>;
    async fn ensure_delegation_workflow_skill(
        &self,
        harness: &str,
        required: bool,
        attn_stack: bool,
    ) -> Result<(), HandlerError>;
    async fn show_routings(&self, sessions: &mut [Session]);
    async fn set_session_routing(&self, session: &str, text: &str) -> Result<String, HandlerError>;
    async fn machine_groups(&self) -> Result<BTreeMap<String, MachineGroup>, HandlerError>;
    async fn launcher_pool(&self) -> Result<Option<Vec<String>>, HandlerError>;
    async fn delegations_in_flight(&self) -> BTreeMap<String, i64>;
}
