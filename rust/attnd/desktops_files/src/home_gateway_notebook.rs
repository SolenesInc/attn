//! The Notebook of a pairing's profile, as a phone reads it.

use std::sync::Arc;

use attn_documents::files::Error;
use attn_documents::notebook::{Found, Shelf};
use attn_links::homegateway::*;
use attn_protocol::{FileAddress, NotebookFileAddress};
use attn_rt::files;
use attn_rt::files::Fs;

use crate::prelude::*;
use attnd_base::phones::home_gateway_commands::notebook_unread;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.gateway(
        "notebook_folder",
        notebook_unread,
        |d, conn, asked: HomeGatewayNotebookFolder| async move {
            let life = d.life.clone();
            life.go("homeGatewayNotebookFolder", async move {
                let folder = asked.folder;
                let listed = d
                    .on_shelf(&conn.phone.profile_id, move |shelf, fs| {
                        shelf.folder(fs, &folder)
                    })
                    .await;
                let _ = conn.send(&result(asked.request_id, listed)).await;
            });
            Ok(())
        },
    );
    f.gateway(
        "notebook_notes",
        notebook_unread,
        |d, conn, asked: HomeGatewayNotebookNotes| async move {
            let life = d.life.clone();
            life.go("homeGatewayNotebookNotes", async move {
                let words = asked.words;
                let found = d
                    .on_shelf(&conn.phone.profile_id, move |shelf, fs| {
                        shelf.notes(fs, &words)
                    })
                    .await;
                let _ = conn.send(&result(asked.request_id, found)).await;
            });
            Ok(())
        },
    );
}

fn result(request_id: String, found: Result<Found, String>) -> HomeGatewayNotebookResult {
    let (found, error) = match found {
        Ok(found) => (found, None),
        Err(err) => (Found::default(), Some(err)),
    };
    let entries = found
        .entries
        .into_iter()
        .map(|entry| HomeGatewayNotebookEntry {
            path: entry.path,
            is_folder: entry.is_folder,
            title: (!entry.title.is_empty()).then_some(entry.title),
            changed_at: entry.changed.map(Into::into),
        });
    HomeGatewayNotebookResult {
        request_id,
        entries: entries.collect(),
        more: found.more,
        error,
        ..HomeGatewayNotebookResult::new()
    }
}

#[methods]
impl Daemon {
    async fn on_shelf<T: Send + 'static>(
        self: &Arc<Self>,
        profile: &str,
        read: impl FnOnce(&Shelf, &Fs) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let root = self.notebook_root(profile).await?;
        let shelf = Shelf::new(self.fs_store_in(profile, &root).await);
        files::outside(move |fs| read(&shelf, fs)).await
    }

    /// Where the file is that a note links, or that a phone names when no note does.
    pub async fn notebook_link(
        self: &Arc<Self>,
        profile: &str,
        note: &str,
        target: &str,
    ) -> Result<FileAddress, Error> {
        let (note, target) = (note.to_owned(), target.to_owned());
        let path = self
            .on_shelf(profile, move |shelf, fs| match note.is_empty() {
                true => shelf.file(fs, &target),
                false => shelf.linked(fs, &note, &target),
            })
            .await?;
        Ok(FileAddress {
            notebook_file: Some(NotebookFileAddress { path, root: None }),
            ..FileAddress::default()
        })
    }
}
