use std::collections::HashSet;
use std::sync::Arc;

use attn_documents::attndoc::{BlockOp, Doc};
use attn_documents::livedoc::{Author, Thread};
use attn_foundation::command::{Caller, HandlerError};
use attn_links::bridge::Conn;
use attn_protocol::{OutpostNotebook, ProfileID, SetSettingMessage};
use attn_rt::CancelCtx;
use attn_rt::receive::PartError;
use attn_transcript::prompts::LaunchProfileInstructions;

use attnd_base::desktops_files::file_copies::LinkedFile;
use attnd_base::documents::file_comments::{CommentReceiver, Commented, FileComment};
use attnd_base::documents::live_docs::{Holder, Opening};
use attnd_base::garden::file_transfers::Receipt;
use attnd_base::home::home_move::target::FrozenFolder;
use attnd_macros::interface;
use attnd_state::daemon::Daemon;
use attnd_state::documents::doc_backing::DocBacking;
use attnd_state::documents::live_doc::LiveDoc;
use attnd_state::documents::notebook_folders::NotebookFolder;
use attnd_state::machines::bridge_session::BridgeSession;
use attnd_state::machines::outposts::Dial;

#[interface(documents)]
pub trait DocumentsInterface {
    fn has_open_seed_block_doc(&self, profile_id: &str, seed_id: &str) -> bool;
    async fn sync_open_seed_block_doc(
        self: &Arc<Self>,
        profile_id: &str,
        seed_id: &str,
        made_on_hash: &str,
        ops: Vec<BlockOp>,
        next: Doc,
        by: (Author, String),
    );
    async fn caller_directory(&self, caller: &Caller) -> String;
    async fn resolve_doc_backing(
        self: &Arc<Self>,
        profile_id: &str,
        host: &str,
        path: &str,
        caller_dir: &str,
    ) -> Result<DocBacking, String>;
    async fn rekey_live_docs_host(&self, old: &str, new: &str);
    async fn acquire_live_doc(
        self: &Arc<Self>,
        backing: &DocBacking,
        client: Option<Opening<'_>>,
        create: bool,
    ) -> Option<(LiveDoc, Holder)>;
    async fn release_live_doc(&self, doc: &LiveDoc, holder: Holder);
    async fn notify_live_doc_key(&self, key: &str, content: &str);
    async fn notify_open_local_live_docs(&self, root: &str, rels: &[String]);
    async fn session_author(&self, id: &str) -> Author;
    async fn note_comment_receiver(&self, profile_id: &str) -> Result<CommentReceiver, String>;
    async fn session_comment_receiver(&self, session: &str) -> Result<CommentReceiver, String>;
    async fn comment_receivers(
        self: &Arc<Self>,
        profile_id: &str,
        file: &LinkedFile,
        receiver: &CommentReceiver,
    ) -> Vec<String>;
    async fn comment_on_file(
        self: &Arc<Self>,
        profile_id: &str,
        file: &LinkedFile,
        receiver: CommentReceiver,
        comment: FileComment,
    ) -> Result<Commented, String>;
    async fn file_comment_threads(
        self: &Arc<Self>,
        profile_id: &str,
        file: &LinkedFile,
    ) -> Result<Vec<Thread>, String>;
    async fn live_doc_edited(self: &Arc<Self>, session: &str, path: &str);
    async fn notebook_root(&self, profile_id: &str) -> Result<String, String>;
    async fn profile_notebook_root(&self, profile_id: &str) -> String;
    async fn profile_instructions_file(&self, profile_id: &str) -> Result<String, String>;
    async fn profile_instructions(&self, profile_id: &str) -> LaunchProfileInstructions;
    async fn notebook_roots(&self) -> HashSet<String>;
    async fn is_notebook_root(&self, root: &str) -> bool;
    async fn root_changed(self: &Arc<Self>, root: &str, paths: &[String]);
    async fn ensure_notebook_scaffold(
        self: &Arc<Self>,
        profile_id: &str,
    ) -> Result<(String, bool), String>;
    async fn session_notebook_profile(&self, session: &str) -> Result<ProfileID, String>;
    async fn notebook_folders(&self) -> Result<Vec<NotebookFolder>, String>;
    async fn refuse_nested_notebook_setting(
        &self,
        asked: &SetSettingMessage,
    ) -> Result<(), PartError>;
    async fn notebook_folders_changed(self: &Arc<Self>);
    async fn configure_notebook_sync(self: &Arc<Self>);
    async fn adopt_notebook_sync_home(&self, from: &str, to: &str) -> Result<bool, String>;
    async fn drop_notebook_sync_from_other_home(&self) -> Result<(), String>;
    async fn forget_notebook_sync_peer(&self, peer: &str);
    async fn notebook_path_at_home(&self, profile: &str, host: &str, path: &str) -> Option<String>;
    async fn notebook_path_on(&self, profile: &str, host: &str, path: &str) -> Option<String>;
    async fn outpost_notebook_copy(&self, folder: &str) -> Result<String, HandlerError>;
    async fn seed_notebook_folder(&self, seed: &str) -> Result<String, HandlerError>;
    async fn wait_for_notebook_seed_file(
        &self,
        ctx: &CancelCtx,
        session: &Arc<BridgeSession>,
        host: &str,
        receipt: &Receipt,
    ) -> Result<(), HandlerError>;
    async fn seed_files_dir_of_caller(
        &self,
        ctx: &CancelCtx,
        seed: &str,
    ) -> Result<String, HandlerError>;
    async fn set_notebook_folders_rejection(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        conn: &Conn,
        reason: &str,
    );
    fn notebook_sync_settings(&self) -> (String, String);
    fn notebook_peer_state(&self, daemon: &str, name: &str) -> OutpostNotebook;
    async fn notebook_ready(&self, host: &str, profile: &str) -> Result<(), HandlerError>;
    fn notebook_sync(&self) -> &Arc<attnd_state::documents::notebook_sync::NotebookSync>;
    async fn keep_notebook_stream(self: &Arc<Self>, ctx: &CancelCtx, conn: &Conn);
    async fn push_notebook_verdicts(&self, ctx: &CancelCtx, dial: &Arc<Dial>, conn: &Conn);
    fn check_notebook_for_move(&self, daemon: &str, name: &str) -> Result<(), String>;
    fn sync_notebook_while_held(&self);
    fn close_notebook_sync(&self);
    fn end_notebook_move(&self);
    async fn freeze_notebook(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        conn: &Conn,
        name: &str,
    ) -> Result<Vec<FrozenFolder>, String>;
    async fn take_over_notebook(self: &Arc<Self>, frozen: Vec<FrozenFolder>) -> Result<(), String>;
}
