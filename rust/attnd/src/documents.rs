mod annotation_payload;
mod annotations;
mod awaited;
mod commands_doc;
mod commands_journal;
mod doc_backing;
mod doc_collab;
mod live_doc;
mod live_doc_commands;
mod live_docs;
mod notebook;
mod notebook_folders;
mod refine;
mod store_commands;
mod unconverted;

pub use notebook::expand_notebook_root;

use attn_foundation::command::{Caller, Then};
use attn_foundation::setting;
use attn_protocol::DocCollabSetMessage;
use attn_rt::CancelCtx;
use attn_rt::receive::{Beside, Holds, Recovery, Rules, Scope, within_profile};

use crate::daemon::{Daemon, Features};
use commands_doc::AgentEditPolicy;

/// The documents that are open, and what is known of the Notebook folders.
#[derive(Default)]
pub struct OpenDocuments {
    live: live_docs::LiveDocs,
    notebooks: notebook::Notebooks,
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
    register_live_docs(f);
    register_catalog(f);
    f.setting_check(&setting::NOTEBOOK_AGENT_EDITS, |_, _, value| async move {
        AgentEditPolicy::parse(&value).map(|_| ())
    });
    f.client_gone(|d, client| async move {
        d.drop_live_doc_client(&client).await;
    });
    f.left_profile(|d, client| async move {
        if !client.is_trusted() {
            d.drop_live_doc_client(&client).await;
        }
    });
    f.left_out(&unconverted::UNCONVERTED);
}

macro_rules! serve {
    ($f:expr, $way:expr, [$($handler:expr),+ $(,)?]) => {
        $($f.commands.app($handler, $way, of_shown_profile(), Recovery::Served, Rules::default());)+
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
        "doc edit" => doc_edit,
    );
    catalog!(
        f,
        "doc comment" => doc_comment,
        "doc reply" => doc_reply,
        "doc threads" => doc_threads,
        "journal append" => journal_append,
    );
}
