use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_garden::garden::{Execution, Seed};
use attn_git::Result as GitResult;
use attn_git::checkout::Admission;
use attn_git::worktree_maintenance::ForegroundProtection;
use attn_harness::Error;
use attn_harness::harness::{Availability, Compaction, ConversationRef, SaidPages};
use attn_machine::jobs::Runner;
use attn_protocol::{
    KeptConversation as WireKept, ReopenWorktreeResult, SavedPath, Session, SessionID,
    SessionReopenResult, TranscriptActivityResult, VentTranscript,
};
use attn_rt::CancelCtx;
use attn_rt::receive::PartError;

use attnd_base::conversations::agent_close::Closing;
use attnd_base::conversations::conversation_keep::ConversationKey;
use attnd_base::conversations::session_reopen::runtime::{
    ReopenPlan, Reopened, Result as RuntimeResult,
};
use attnd_base::conversations::session_reopen::{NoReturn, WorktreeReturn};
use attnd_base::conversations::session_transcript::OpenTranscript;
use attnd_base::garden::continuations::NoAnswer;
use attnd_base::garden::wait_moves::CloseSelf;
use attnd_base::sessions::session_profile::LaunchPlacement;
use attnd_macros::interface;
use attnd_state::daemon::Daemon;

#[interface(conversations)]
pub trait ConversationsInterface {
    async fn begin_agent_close(self: &Arc<Self>, close: CloseSelf) -> Closing;
    async fn close_ended_agent(self: &Arc<Self>, session: &str) -> Result<(), Error>;
    async fn refuse_growing_seeds_self_close(
        &self,
        session: &Session,
        starting_to_wait: &str,
    ) -> Result<(), HandlerError>;
    fn kick_compacting_close(self: &Arc<Self>, session: &str);
    fn compaction_reported(self: &Arc<Self>, session: &str, compaction: Compaction);
    async fn can_compact(&self, session: &str) -> bool;
    async fn keep_conversations_at_start(&self, runner: &Runner);
    async fn queue_conversation_keep_for(&self, profile: &str);
    async fn queue_conversation_keep_if_reference_moved(&self, before: &Seed, after: &Seed);
    async fn gone_conversation_reason(&self, agent: &str, resume_id: &str) -> String;
    async fn conversation_ready(&self, agent: &str, resume_id: &str) -> bool;
    async fn restore_conversation(&self, key: &ConversationKey) -> Result<(), String>;
    async fn kept_conversation_for_session(&self, session: &str) -> Option<WireKept>;
    async fn send_home_reports(self: &Arc<Self>, ctx: &CancelCtx);
    fn home_answered(&self, err: &PartError) -> bool;
    async fn resumable_in_its_session(&self, conversation: ConversationRef) -> Availability;
    async fn admit_session_directory(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        directory: &str,
    ) -> GitResult<Admission>;
    async fn execution_return(&self, execution: &Execution, conversation: &str) -> WorktreeReturn;
    async fn worktree_return_refusal(
        self: &Arc<Self>,
        execution: &Execution,
        conversation: &str,
    ) -> std::result::Result<Option<String>, NoAnswer>;
    async fn return_to_worktree(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        back: WorktreeReturn,
    ) -> std::result::Result<ReopenWorktreeResult, NoReturn>;
    async fn admit_recorded_start(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        host: &str,
        directory: &SavedPath,
    ) -> GitResult<Admission>;
    async fn lost_conversation(self: &Arc<Self>, id: &str) -> Option<String>;
    async fn reopen_session(
        self: &Arc<Self>,
        id: &str,
        action: &attn_protocol::SessionReopenAction,
        beside: Option<LaunchPlacement>,
    ) -> RuntimeResult<SessionReopenResult>;
    async fn reopen_session_runtime(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        plan: ReopenPlan,
    ) -> RuntimeResult<Reopened>;
    async fn open_inspectable_transcript(
        &self,
        session: &str,
        agent: &str,
    ) -> Option<OpenTranscript>;
    async fn inspectable_transcript(&self, session: &Session) -> Option<VentTranscript>;
    async fn read_activity(
        &self,
        session: &str,
        kind: &str,
        cursor: &str,
    ) -> Result<TranscriptActivityResult, Error>;
    async fn notify_supervisor_close(&self, session: &str, reason: &str);
    fn messages_may_be_new(self: &Arc<Self>, session: &str);
    async fn read_messages_now(self: &Arc<Self>, session: &str);
    async fn owe_last_read(
        &self,
        session: &SessionID,
        harness: &str,
        profile: &str,
        deletes_log: bool,
    );
    async fn forget_last_read(&self, session: &str);
    async fn read_last_messages(self: &Arc<Self>, session: &str, pages: &dyn SaidPages) -> bool;
}
