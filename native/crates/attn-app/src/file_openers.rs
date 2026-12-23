use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use attn_client::TileKey;
use rune::Tx;
use serde::Deserialize;

use crate::State;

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
    types: Rc<BTreeMap<String, FileType>>,
}

impl Openers {
    fn of(told: &str) -> Openers {
        Openers {
            told: told.to_owned(),
            types: Rc::new(read(told)),
        }
    }

    pub(crate) fn tile(&self, path: &str) -> Option<&str> {
        let opener = self.types.get(&file_type(path)?)?.opener.as_str();
        (!opener.is_empty()).then_some(opener)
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
    let told = (state.facts.settings.get(EFFECTIVE))
        .filter(|_| at_home)
        .map_or("", String::as_str);
    if state.readings.openers.told == told {
        return;
    }
    state.readings.openers = Openers::of(told);
    state.readings.revision += 1;
}

pub(crate) fn open(
    state: &mut State,
    path: String,
    host: Option<String>,
    session: Option<String>,
    tx: &mut Tx,
) {
    let at_home = host.as_deref().is_none_or(str::is_empty);
    match state.readings.openers.tile(&path).map(str::to_owned) {
        Some(opener) if at_home && Path::new(&path).is_file() => {
            show(state, &opener, &path, None, tx)
        }
        _ => crate::markdown::links::open_markdown(state, path, host, session, tx),
    }
}

pub(crate) fn show(
    state: &mut State,
    opener: &str,
    path: &str,
    beside: Option<&TileKey>,
    tx: &mut Tx,
) {
    crate::shell::uncover_tiles(state, tx);
    if opener == EDITOR {
        return crate::notebook::open_file_tile(state, path, tx);
    }
    let (module, screen) = opener.split_once('/').unwrap_or((opener, ""));
    let subject = serde_json::json!({ "path": path }).to_string();
    let beside = beside.map(|at| (at.desktop.clone(), at.tile.clone()));
    if let Err(why) =
        crate::module::show_tile_beside(state, module, screen, Some(&subject), beside, tx)
    {
        state
            .window
            .notify(format!("Could not open {path}: {why}"), tx);
    }
}
