use std::sync::Arc;

use attn_documents::files::{Address, Machines, Opened, Viewer};
use attn_rt::CancelCtx;
use futures_util::future::BoxFuture;

use crate::prelude::*;
use attnd_state::daemon::Daemon;

/// What the home and its outposts tell the file service of their files.
pub struct AddressedFiles {
    pub d: Arc<Daemon>,
    pub here: String,
}

impl Machines for AddressedFiles {
    fn here(&self) -> String {
        self.here.clone()
    }

    fn find<'a>(&'a self, by: &'a Viewer, at: &'a Address) -> BoxFuture<'a, Opened> {
        Box::pin(self.d.find_held_file(&by.profile_id, at))
    }

    fn open_here<'a>(&'a self, by: &'a Viewer, path: &'a str) -> BoxFuture<'a, Opened> {
        Box::pin(self.d.open_path_here(&by.profile_id, path))
    }

    fn outpost(&self, host: &str) -> String {
        self.d.machine_for(host).outpost().into()
    }

    fn open_on<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        by: &'a Viewer,
        outpost: &'a str,
        path: &'a str,
    ) -> BoxFuture<'a, Opened> {
        Box::pin(
            self.d
                .open_file_on_outpost(ctx, &by.profile_id, outpost, path),
        )
    }
}
