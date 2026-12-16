use rune::{FileDialogOptions, Tx};

use crate::State;
use crate::machine::Machines;

pub(crate) enum FolderFor {
    Setting {
        key: &'static str,
        title: &'static str,
    },
    PluginSource,
    ChiefNotebook {
        draft: Option<Box<crate::chief::setup::Draft>>,
    },
    AutomationDirectory,
    EditorRoot {
        tile: String,
    },
    HomePath {
        record: String,
        id: String,
        field: String,
    },
}

impl FolderFor {
    pub(crate) fn title(&self) -> &str {
        match self {
            FolderFor::Setting { title, .. } => title,
            FolderFor::PluginSource => "Select Plugin Directory",
            FolderFor::ChiefNotebook { .. } => "Choose the Notebook folder",
            FolderFor::AutomationDirectory => "Choose a folder",
            FolderFor::EditorRoot { .. } => "Choose editor root",
            FolderFor::HomePath { .. } => "Choose a folder",
        }
    }
}

pub(crate) fn choose(state: &mut State, purpose: FolderFor, start: Option<String>, tx: &mut Tx) {
    if Machines::of(&state.facts).on_app_machine(None) {
        let options = FileDialogOptions {
            title: purpose.title().into(),
            directory: start.map(Into::into),
            ..FileDialogOptions::default()
        };
        tx.open_folder(options, move |state: &mut State, folder, tx| match folder {
            Ok(Some(folder)) => {
                answered(
                    state,
                    purpose,
                    Some(folder.to_string_lossy().into_owned()),
                    tx,
                );
            }
            Ok(None) => {}
            Err(why) => state
                .window
                .notify(format!("Could not ask for a folder: {why}"), tx),
        });
    } else {
        let purpose = match purpose {
            FolderFor::ChiefNotebook { .. } => FolderFor::ChiefNotebook {
                draft: crate::chief::setup::set_aside(state),
            },
            other => other,
        };
        crate::launcher::choose_folder(state, purpose, start, tx);
    }
}

pub(crate) fn answered(state: &mut State, purpose: FolderFor, folder: Option<String>, tx: &mut Tx) {
    if let FolderFor::ChiefNotebook { draft } = purpose {
        crate::chief::setup::notebook_chosen(state, draft, folder, tx);
        return;
    }
    let Some(folder) = folder else {
        return;
    };
    match purpose {
        FolderFor::Setting { key, .. } => crate::settings::autosave::apply(state, key, &folder, tx),
        FolderFor::PluginSource => crate::settings::plugin_source_chosen(state, folder),
        FolderFor::AutomationDirectory => {
            crate::automations::form::directory_chosen(state, folder);
        }
        FolderFor::EditorRoot { tile } => {
            crate::notebook::switch_root(state, &tile, Some(folder), tx);
        }
        FolderFor::HomePath { record, id, field } => {
            crate::settings::machines::path_chosen(state, (record, id, field), folder, tx);
        }
        FolderFor::ChiefNotebook { .. } => {}
    }
}
