use std::sync::Arc;

use attn_documents::notebook::seed_files_dir;
use attn_foundation::command::HandlerError;
use attn_links::bridge::Conn;
use attn_protocol::OutpostNotebook;
use attn_rt::CancelCtx;

use crate::daemon::Daemon;
use crate::machines::outposts::Dial;

impl Daemon {
    /// The state of the copies between machines, and its error. Nothing copies yet.
    pub fn notebook_sync_settings(&self) -> (String, String) {
        ("off".into(), String::new())
    }

    /// Where a file of an outpost's copy of the Notebook is in the home's. No outpost has a copy yet.
    pub fn notebook_path_at_home(
        &self,
        _profile: &str,
        _host: &str,
        _path: &str,
    ) -> Option<String> {
        None
    }

    /// Where a file of the home's Notebook is in an outpost's copy. No outpost has a copy yet.
    pub fn notebook_path_on(&self, _profile: &str, _host: &str, _path: &str) -> Option<String> {
        None
    }

    /// Go's outpostNotebookCopy. No outpost connects yet, so the home has no copy of one's Notebook folder.
    pub async fn outpost_notebook_copy(&self, _folder: &str) -> Result<String, HandlerError> {
        Err("the home keeps no outpost copy of a Notebook folder".into())
    }

    /// How far the copies of an outpost are. None has one yet, so each still waits for its first.
    pub fn notebook_peer_state(&self, _daemon: &str, _name: &str) -> OutpostNotebook {
        OutpostNotebook {
            state: "first_sync".into(),
            ..OutpostNotebook::default()
        }
    }

    /// Go's seedNotebookFolder: the id that the home and its outposts know the Notebook folder of a seed by.
    pub async fn seed_notebook_folder(&self, _seed: &str) -> Result<String, HandlerError> {
        Err("the home shares no Notebook folder with its outposts yet".into())
    }

    /// Waits until a file that an outpost put on a seed is at the home too.
    pub async fn wait_for_notebook_seed_file(
        &self,
        _: &CancelCtx,
        host: &str,
    ) -> Result<(), HandlerError> {
        Err(format!("{host} shares no Notebook folder with the home yet").into())
    }

    /// Go's callerSeedFileDir: the folder of a seed's files, as the machine that asks has it.
    pub async fn seed_files_dir_of_caller(
        &self,
        _caller: &str,
        seed: &str,
    ) -> Result<String, HandlerError> {
        Ok(seed_files_dir(&self.seed_notebook_root(seed).await?, seed))
    }

    /// Syncs the Notebook with the machines that this one is paired with now.
    pub async fn configure_notebook_sync(&self) {}

    pub async fn forget_notebook_sync_peer(&self, _daemon_id: &str) {}

    /// Tells the outpost which folders the Notebook syncs. `told` runs once it knows.
    pub async fn push_notebook_folders(&self, _: &CancelCtx, _: &Conn, _told: impl Fn() + Send) {}

    pub async fn keep_notebook_stream(&self, _: &CancelCtx, _: &Conn) {}

    pub async fn push_notebook_verdicts(&self, _: &CancelCtx, _: &Arc<Dial>, _: &Conn) {}
}

impl Daemon {
    /// Keys the state of the sync with a home on another id of it. Answers whether there was any.
    pub async fn adopt_notebook_sync_home(&self, _from: &str, _to: &str) -> Result<bool, String> {
        Ok(false)
    }

    pub async fn drop_notebook_sync_from_other_home(&self, _home: &str) -> Result<(), String> {
        Ok(())
    }
}
