use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use attn_foundation::command::{CommandError, HandlerError};
use attn_foundation::who::Actor;
use attn_garden::garden::Seed;
use attn_protocol::{
    AskAnswerMessage, AttachmentOwner, AttachmentPutMessage, AttachmentPutResult, ChatPicture,
    Draft, DraftOwner, SeedAnswer, SeedClosedAsk, SeedOpenAsk, Session, SessionPlacePicture,
    SpawnSessionMessage,
};
use attn_rt::BoxFuture;
use attn_rt::bus::Event;
use attn_rt::receive::Denied;
use attn_store::{Ask, DraftError, StoreError, StoredAttachment};

use attnd_base::asks::answering::{AnswerError, Answerer};
use attnd_base::asks::ask_command_runs::AskCommandOpen;
use attnd_base::asks::attachments::Places;
use attnd_base::asks::reading::ShownAsk;
use attnd_macros::interface;
use attnd_state::asks::{HeldAsks, UnheldAsk};
use attnd_state::daemon::Daemon;

#[interface(asks)]
pub trait AsksInterface {
    async fn answer_ask(
        self: &Arc<Self>,
        m: &AskAnswerMessage,
        profile: &str,
        client: Option<Answerer<'_>>,
    ) -> Result<(), AnswerError>;
    async fn why_no_tender_reads(&self, id: &str, closing: &str) -> Option<String>;
    async fn dismiss_ask(self: &Arc<Self>, id: &str, profile: &str) -> Result<(), AnswerError>;
    async fn cleanup_closed_asks(&self, ids: &[String]);
    async fn announce_closed_asks(&self, ids: &[String]);
    async fn prepare_ask_command(
        self: &Arc<Self>,
        m: &mut SpawnSessionMessage,
    ) -> Result<Option<AskCommandOpen>, HandlerError>;
    fn run_ask_command(self: &Arc<Self>, session: &str, open: AskCommandOpen) -> BoxFuture<()>;
    async fn ask_shown_to(&self, id: &str, profile: &str) -> Result<Ask, HandlerError>;
    async fn ask_image_copy(
        &self,
        ask: &str,
        image: &str,
    ) -> Result<(&'static str, PathBuf), HandlerError>;
    async fn machine_names_by_host(&self) -> HashMap<String, String>;
    async fn launched_with_asks(&self, session: &str) -> bool;
    fn attachment_places(&self, held: &StoredAttachment) -> Places;
    async fn phone_attachment_put(
        &self,
        profile: &str,
        m: AttachmentPutMessage,
        max_bytes: i64,
        chat_picture_max_bytes: i64,
    ) -> Result<AttachmentPutResult, HandlerError>;
    async fn phone_attachment_discard(&self, profile: &str, id: &str) -> Result<(), HandlerError>;
    async fn verify_chat_file_to_bring(
        &self,
        profile: &str,
        session: &str,
        id: &str,
    ) -> Result<(), HandlerError>;
    async fn forget_pastes(
        &self,
        profile: &str,
        owner: &AttachmentOwner,
    ) -> Result<(), HandlerError>;
    async fn forget_session_pictures(&self, closed: &Session);
    async fn finalized_attachment(
        &self,
        profile: &str,
        id: &str,
    ) -> Result<StoredAttachment, HandlerError>;
    async fn phone_chat_picture(
        &self,
        profile: &str,
        chat: &str,
        id: &str,
    ) -> Result<(String, PathBuf), HandlerError>;
    async fn chat_picture(
        &self,
        profile: &str,
        chat: &str,
        id: &str,
    ) -> Result<ChatPicture, HandlerError>;
    async fn chat_pictures(
        &self,
        profile: &str,
        chat: &str,
        ids: &[String],
    ) -> Result<Vec<SessionPlacePicture>, HandlerError>;
    async fn save_draft(
        &self,
        profile: &str,
        draft: Draft,
    ) -> Result<Result<(), DraftError>, HandlerError>;
    async fn project_draft(self: &Arc<Self>, profile: &str, owner: DraftOwner);
    async fn may_strand_shown_asks(&self, event: &Event) -> bool;
    async fn held_asks(&self) -> Arc<HeldAsks>;
    async fn unheld_asks(&self) -> Arc<Vec<UnheldAsk>>;
    async fn shown_asks(&self) -> Vec<ShownAsk>;
    async fn asks_shown_in(&self, profile: &str) -> Vec<attn_protocol::Ask>;
    async fn require_ask_in_profile(&self, selected: &str, id: &str) -> Result<(), Denied>;
    async fn read_ask(&self, stored: Ask) -> Result<ShownAsk, CommandError>;
    async fn answers_of_seeds(&self, seeds: &[attn_protocol::Seed]) -> Vec<SeedAnswer>;
    async fn seed_open_asks(&self, seed: &str) -> Vec<SeedOpenAsk>;
    async fn refuse_release_with_open_asks(
        &self,
        seed: &str,
        then: &str,
    ) -> Result<(), HandlerError>;
    async fn has_unanswered_asks(&self, session: &str) -> bool;
    async fn open_unanswered_asks_held_by(&self, session: &str) -> Result<Vec<Ask>, StoreError>;
    async fn refuse_closing_wait_with_held_asks(
        &self,
        session: &str,
        seed: &str,
    ) -> Result<(), HandlerError>;
    async fn refuse_stranding_self_close(&self, session: &str) -> Result<(), HandlerError>;
    async fn tell_worker_of_closed_asks(&self, worker: &str, asks: &[Ask]);
    async fn close_seed_asks(&self, seed: &Seed, by: Option<&Actor>) -> Vec<SeedClosedAsk>;
}
