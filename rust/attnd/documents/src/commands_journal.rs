use std::io;
use std::sync::Arc;

use attn_documents::livedoc::{Author, Edit, diff};
use attn_documents::notebook;
use attn_foundation::command::{Caller, CommandError, JournalAppendArgs};
use attn_protocol::{JournalAppendResult, SessionID};
use attn_rt::golang;
use attn_rt::golang::filepath;
use attn_store::{FILE_ACTIVITY_EDITED, FileActivity};

use crate::prelude::*;
use attnd_base::documents::live_doc::new_id;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::documents::doc_backing::DocBacking;

#[methods]
impl Daemon {
    pub async fn journal_append(
        self: &Arc<Self>,
        caller: &Caller,
        args: JournalAppendArgs,
    ) -> Result<JournalAppendResult, CommandError> {
        let entry = args.text.trim();
        if entry.is_empty() {
            return Err(CommandError::usage("{text} is required"));
        }
        let mut date = args.date.trim().to_owned();
        if date.is_empty() {
            date = golang::rfc3339_local(self.clock.wall())[..10].to_owned();
        }
        let appended = self.append_to_journal(&caller.session, &date, entry).await;
        appended.map_err(|err| CommandError::internal("journal append", io::Error::other(err)))
    }

    async fn append_to_journal(
        self: &Arc<Self>,
        session: &str,
        date: &str,
        entry: &str,
    ) -> Result<JournalAppendResult, String> {
        let profile_id = self.session_notebook_profile(session).await?;
        let store = self.notebook_store_for(profile_id.as_str()).await?;
        let rel = notebook::journal_path(date)?;
        let root = store.root().to_owned();
        let by = self.session_author(session).await;
        let live = self
            .append_live_journal(&root, &rel, date, entry, by)
            .await?;
        let hash = match &live {
            Some(hash) => hash.clone(),
            None => {
                let (date, entry) = (date.to_owned(), entry.to_owned());
                let append =
                    move |fs: &attn_rt::files::Fs| match store.append_journal(fs, &date, &entry) {
                        Ok(write) => (Ok(write.hash.clone()), vec![write]),
                        Err(err) => (Err(err), Vec::new()),
                    };
                self.mutate_root(&root, append).await?
            }
        };
        let activity = FileActivity {
            profile_id: profile_id.to_string(),
            host: self.store.machine_id().to_owned(),
            path: filepath::join(&[&root, &rel]),
            source: FILE_ACTIVITY_EDITED.to_owned(),
            session_id: SessionID::new(session),
            at: self.clock.wall(),
        };
        let store = self.store.for_profile(profile_id.as_str());
        store.record_file_activity(activity).await;
        if live.is_none() {
            let changed = std::slice::from_ref(&rel);
            self.broadcast_fs_changed(&root, "agent", changed).await;
        }
        Ok(JournalAppendResult {
            rel_path: rel,
            hash,
        })
    }

    async fn append_live_journal(
        self: &Arc<Self>,
        root: &str,
        rel: &str,
        date: &str,
        entry: &str,
        by: Author,
    ) -> Result<Option<String>, String> {
        let (date, entry) = (date.to_owned(), entry.to_owned());
        let at = self.clock.wall();
        let backing = DocBacking::in_notebook(root, rel);
        let changed = self.change_live_doc_for_agent(&backing, false, true, move |actor| {
            Box::pin(async move {
                let text = actor.text();
                let next = notebook::appended_journal(Some(text.as_bytes()), &date, &entry)?;
                let next = String::from_utf8(next).map_err(|err| err.to_string())?;
                let splices = diff(text, &next);
                let edit = Edit {
                    id: new_id(),
                    author: by,
                    activity: "Journal entry".to_owned(),
                    at: at.into(),
                    ..Edit::default()
                };
                actor.sequence_by_daemon(splices, edit).await
            })
        });
        Ok(changed.await?.map(|((), hash)| hash))
    }
}
