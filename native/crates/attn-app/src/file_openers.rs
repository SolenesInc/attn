use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::rc::Rc;

use attn_client::TileKey;
use attn_protocol::go_values::PLAYER_FILE_TYPES;
use rune::Tx;
use serde::Deserialize;

use crate::State;
use crate::asks::panel::ScreenFile;

pub(crate) const CHOSEN: &str = "file_openers";
const EFFECTIVE: &str = "file_openers.effective";
pub(crate) const ENABLED: &str = "tile_calls_enabled";
pub(crate) const SYSTEM: &str = "system";
pub(crate) const EDITOR: &str = "notebook";

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Hash)]
#[serde(default)]
pub(crate) struct FileType {
    pub(crate) opener: String,
    pub(crate) default: String,
    pub(crate) chosen: String,
    pub(crate) options: Vec<String>,
}

#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub(crate) struct Openers {
    told: String,
    plays_video: bool,
    at_home: bool,
    /// The module screens that take a file on another machine than the home, as <module>/<screen>.
    take_remote: BTreeSet<String>,
    types: Rc<BTreeMap<String, FileType>>,
}

impl Openers {
    /// Away from the home's machine only the screens that take a remote file open anything.
    fn of(told: &str, plays_video: bool, take_remote: BTreeSet<String>, at_home: bool) -> Openers {
        let mut types = read(told);
        types.retain(|_, of_type| at_home || take_remote.contains(&of_type.opener));
        Openers {
            told: told.to_owned(),
            plays_video,
            at_home,
            take_remote,
            types: Rc::new(types),
        }
    }

    pub(crate) fn takes_remote(&self, opener: &str) -> bool {
        self.take_remote.contains(opener)
    }

    pub(crate) fn tile(&self, path: &str) -> Option<&str> {
        let opener = self.types.get(&file_type(path)?)?.opener.as_str();
        (!opener.is_empty()).then_some(opener)
    }

    pub(crate) fn plays(&self, path: &str) -> bool {
        self.plays_video && crate::markdown::links::is_one_of(path, PLAYER_FILE_TYPES)
    }

    pub(crate) fn chose_system(&self, path: &str) -> bool {
        file_type(path)
            .and_then(|file_type| self.types.get(&file_type))
            .is_some_and(|known| known.chosen == SYSTEM && known.opener.is_empty())
    }

    pub(crate) fn opens(&self, opener: &str, path: &str) -> bool {
        file_type(path)
            .and_then(|file_type| self.types.get(&file_type))
            .is_some_and(|known| {
                !known.opener.is_empty() && known.options.iter().any(|option| option == opener)
            })
    }
}

pub(crate) fn types(state: &State) -> BTreeMap<String, FileType> {
    (state.facts.settings.get(EFFECTIVE)).map_or_else(BTreeMap::new, |told| read(told))
}

fn read(told: &str) -> BTreeMap<String, FileType> {
    if told.is_empty() {
        return BTreeMap::new();
    }
    serde_json::from_str(told).unwrap_or_default()
}

fn file_type(path: &str) -> Option<String> {
    let extension = Path::new(path).extension()?.to_str()?;
    Some(extension.to_ascii_lowercase())
}

pub(crate) fn follow(state: &mut State) {
    let at_home = crate::machine::Machines::of(&state.facts).on_app_machine(None);
    let told = (state.facts.settings.get(EFFECTIVE)).map_or("", String::as_str);
    let plays_video = crate::files::player::enabled(state);
    let take_remote = crate::module::take_remote_files(&state.facts);
    let known = &state.readings.openers;
    if known.told == told
        && known.plays_video == plays_video
        && known.at_home == at_home
        && known.take_remote == take_remote
    {
        return;
    }
    state.readings.openers = Openers::of(told, plays_video, take_remote, at_home);
    state.readings.revision += 1;
}

pub(crate) fn show(state: &mut State, file: ScreenFile, beside: Option<TileKey>, tx: &mut Tx) {
    if state.window.tile.is_some() {
        let show = move |state: &mut State, tx: &mut Tx| show(state, file, beside, tx);
        crate::desktop::to_main(state, Box::new(show));
        crate::frame::raise_main();
        return;
    }
    crate::shell::uncover_tiles(state, tx);
    let (module, screen) = file.opened_in();
    let subject = file.subject().to_string();
    let path = &file.path;
    let beside = beside.map(|at| (at.desktop, at.tile));
    if let Err(why) =
        crate::module::show_tile_beside(state, module, screen, Some(&subject), beside, tx)
    {
        state
            .window
            .notify(format!("Could not open {path}: {why}"), tx);
    }
}
