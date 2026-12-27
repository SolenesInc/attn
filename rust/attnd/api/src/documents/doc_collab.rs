use attn_documents::livedoc::Thread;

use crate::prelude::*;
use attnd_base::documents::doc_collab::{NOT_OPENED, OTHER_PROFILE};
use attnd_macros::methods;
use attnd_state::documents::live_doc::{Actor, Entry, EntryKind};

#[methods]
impl Actor {
    fn check_thread_client(&self, client_id: &str, profile_id: &str) -> Result<(), String> {
        if !self.floors.contains_key(client_id) || self.load_error().is_some() {
            return Err(NOT_OPENED.to_owned());
        }
        self.check_collab_profile(profile_id)
    }

    fn check_collab_profile(&self, profile_id: &str) -> Result<(), String> {
        let collab = self.document.collab.as_ref();
        match collab.filter(|collab| collab.active && collab.profile_id != profile_id) {
            Some(_) => Err(OTHER_PROFILE.to_owned()),
            None => Ok(()),
        }
    }

    async fn open_thread(
        &mut self,
        client_id: &str,
        profile_id: &str,
        base: Option<i64>,
        mut thread: Thread,
    ) -> Result<(), String> {
        self.check_thread_client(client_id, profile_id)?;
        if let Some(base) = base.filter(|_| !thread.quote.is_empty()) {
            let later = self.history.iter().filter(|entry| entry.rev > base);
            let ops = later.filter_map(|entry| entry.op.as_ref());
            let splices: Vec<_> = ops.flat_map(|op| op.splices.iter().cloned()).collect();
            if !splices.is_empty() {
                thread.go_through(self.text(), &splices);
            }
        }
        thread.fit_anchor(self.text());
        let open = Entry {
            thread: Some(thread),
            ..Entry::new(EntryKind::ThreadOpen)
        };
        self.sequence(open, client_id).await
    }
}
