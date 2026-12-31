use attn_protocol::{NotebookSyncFolder, ProfileID};

use attnd_state::documents::notebook_folders::NotebookFolder;

pub const RETRY_TIMER: &str = "notebook-folders-retry";

pub fn wire(folders: &[NotebookFolder]) -> Vec<NotebookSyncFolder> {
    let folders = folders.iter().map(|folder| NotebookSyncFolder {
        epoch: folder.epoch.clone(),
        id: folder.id.clone(),
        key: folder.key.clone(),
        name: folder.name.clone(),
        profiles: folder.profiles.iter().map(ProfileID::new).collect(),
        own_instructions: Some(folder.own_instructions.iter().map(ProfileID::new).collect()),
    });
    folders.collect()
}

/// Whether an outpost that was sent the first list knows the second.
pub fn tells_the_same(sent: &[NotebookSyncFolder], now: &[NotebookSyncFolder]) -> bool {
    let told = |folder: &NotebookSyncFolder| {
        (
            folder.id.clone(),
            folder.epoch.clone(),
            folder.profiles.clone(),
            folder.own_instructions.clone(),
        )
    };
    sent.iter().map(told).eq(now.iter().map(told))
}
