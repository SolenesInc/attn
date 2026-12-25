use attn_documents::notebook::seed_files_dir;
use attn_foundation::command::HandlerError;
use attn_rt::CancelCtx;

use crate::daemon::Daemon;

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
}
