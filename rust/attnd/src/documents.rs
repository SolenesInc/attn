mod annotation_payload;
mod annotations;
mod attn_doc_commands;
mod attndoc_files;
mod block_docs;
mod commands_doc;
mod commands_journal;
mod doc_backing;
mod doc_collab;
mod live_doc;
mod live_doc_commands;
mod live_docs;
mod notebook;
mod notebook_folders;
mod notebook_sync;
mod refine;
mod store_commands;
mod sync_engine;
mod sync_program;

pub use annotations::file_document_uri;
pub use doc_backing::{seed_backing_doc, seed_backing_hash};
pub use notebook::expand_notebook_root;
pub use notebook_sync::{NotebookState, Shown};

use std::sync::Arc;

use attn_foundation::command::{Caller, Then};
use attn_foundation::setting;
use attn_protocol::{
    DocBlockCloseMessage, DocBlockCommentMessage, DocBlockOpMessage, DocBlockOpenMessage,
    DocBlockReplyMessage, DocCollabSetMessage,
};
use attn_rt::CancelCtx;
use attn_rt::receive::{Beside, Holds, Recovery, Rules, Scope, Way, within_profile};

use crate::daemon::{Daemon, Features};
use commands_doc::AgentEditPolicy;

/// The documents that are open, and what is known of the Notebook folders.
#[derive(Default)]
pub struct OpenDocuments {
    live: live_docs::LiveDocs,
    pub blocks: block_docs::BlockDocs,
    notebooks: notebook::Notebooks,
    sync: Arc<notebook_sync::NotebookSync>,
}

impl OpenDocuments {
    pub fn live_count(&self) -> usize {
        self.live.count()
    }
}

/// The handler reads only what belongs to the profile that the client shows.
fn of_shown_profile<M: Sync>() -> Scope<Daemon, M> {
    within_profile(|_: &Daemon, _, _| Box::pin(async { Ok(()) }))
}

pub fn register(f: &mut Features) {
    store_commands::register(f);
    annotations::register(f);
    notebook_sync::register(f);
    register_live_docs(f);
    register_block_docs(f);
    register_catalog(f);
    f.setting_check(&setting::NOTEBOOK_AGENT_EDITS, |_, _, value| async move {
        AgentEditPolicy::parse(&value).map(|_| ())
    });
    f.client_gone(|d, client| async move {
        d.drop_live_doc_client(&client).await;
        d.drop_block_doc_client(&client).await;
    });
    f.left_profile(|d, client| async move {
        if !client.is_trusted() {
            let selected = client.selected_profile();
            d.drop_block_docs_outside(&client, &selected).await;
            d.drop_live_doc_client(&client).await;
        }
    });
}

macro_rules! serve {
    ($f:expr, $way:expr, [$($handler:expr),+ $(,)?]) => {
        $($f.commands.app($handler, $way, of_shown_profile(), Recovery::Served, Rules::default());)+
    };
}

macro_rules! serve_in_order_of_doc {
    ($f:expr, [$($message:ty => $handler:ident),+ $(,)?]) => {
        $(serve!($f, |_: &Daemon, m: &$message| Way::InOrderBeside(m.doc.clone()), [Daemon::$handler]);)+
    };
}

fn register_live_docs(f: &mut Features) {
    serve!(
        f,
        Beside,
        [
            Daemon::document_refine,
            Daemon::live_doc_open,
            Daemon::doc_collab_get,
            Daemon::doc_thread_act,
            Daemon::send_notebook_backlinks,
        ]
    );
    f.commands.app(
        Daemon::doc_collab_set,
        Beside,
        within_profile(|d: &Daemon, profile, m: &DocCollabSetMessage| {
            Box::pin(async move {
                for session in m.collaborators.iter().flatten() {
                    d.require_session_in_profile(profile, session).await?;
                }
                Ok(())
            })
        }),
        Recovery::Served,
        Rules {
            refuses: Some(Daemon::refuse_doc_collab_set),
            ..Rules::default()
        },
    );
    serve!(
        f,
        Holds,
        [
            Daemon::live_doc_close,
            Daemon::live_doc_op,
            Daemon::live_doc_review,
            Daemon::live_doc_revert,
            Daemon::live_doc_refine,
            Daemon::live_doc_suggestion,
        ]
    );
}

fn register_block_docs(f: &mut Features) {
    f.commands.app(
        Daemon::doc_block_open,
        |d: &Daemon, m: &DocBlockOpenMessage| {
            let open = d.open_documents.blocks.of_seed(block_docs::asked_seed(m));
            open.map_or(Way::Beside, Way::InOrderBeside)
        },
        within_profile(|d: &Daemon, profile, m: &DocBlockOpenMessage| {
            Box::pin(d.require_seed_ref_in_profile(profile, m.seed_id.as_deref(), true))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(Daemon::refuse_doc_block_open),
            ..Rules::default()
        },
    );
    serve!(
        f,
        Beside,
        [
            Daemon::doc_convert,
            Daemon::doc_copy_to_notebook,
            Daemon::doc_export_markdown,
        ]
    );
    serve_in_order_of_doc!(
        f,
        [
            DocBlockOpMessage => doc_block_op,
            DocBlockCommentMessage => doc_block_comment,
            DocBlockReplyMessage => doc_block_reply,
            DocBlockCloseMessage => doc_block_close,
        ]
    );
}

macro_rules! catalog {
    ($f:expr, $($name:literal => $run:ident),+ $(,)?) => {
        $($f.catalog($name, |d, _, caller: Caller, args| async move {
            Then::answer(&d.$run(&caller, args).await?)
        });)+
    };
}

macro_rules! catalog_until_the_caller_leaves {
    ($f:expr, $($name:literal => $run:ident),+ $(,)?) => {
        $($f.catalog($name, |d, ctx: CancelCtx, caller: Caller, args| async move {
            Then::answer(&d.$run(&ctx, &caller, args).await?)
        });)+
    };
}

fn register_catalog(f: &mut Features) {
    catalog_until_the_caller_leaves!(
        f,
        "doc read" => doc_read,
        "doc edit" => doc_edit,
        "doc patch" => doc_patch,
    );
    catalog!(
        f,
        "doc comment" => doc_comment,
        "doc reply" => doc_reply,
        "doc threads" => doc_threads,
        "journal append" => journal_append,
    );
}
