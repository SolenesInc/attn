use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use attn_client::TileKey;
use rune::Tx;
use serde::Deserialize;

use crate::State;
use crate::asks::panel::ScreenFile;

pub(crate) const CHOSEN: &str = "file_openers";
const EFFECTIVE: &str = "file_openers.effective";
pub(crate) const SYSTEM: &str = "system";
pub(crate) const EDITOR: &str = "notebook";
pub(crate) const VIDEO_PLAYER: &str = "video/player";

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
    let mut types = serde_json::from_str(told).unwrap_or_default();
    if !crate::files::player::on_a_mac() {
        leave_out(VIDEO_PLAYER, &mut types);
    }
    types
}

fn leave_out(screen: &str, types: &mut BTreeMap<String, FileType>) {
    for known in types.values_mut() {
        known.options.retain(|option| option != screen);
        let next = (known.options.iter().find(|option| *option != SYSTEM))
            .cloned()
            .unwrap_or_default();
        for opener in [&mut known.default, &mut known.opener] {
            if opener == screen {
                opener.clone_from(&next);
            }
        }
    }
    types.retain(|_, known| {
        known.options.iter().any(|option| option != SYSTEM) || !known.chosen.is_empty()
    });
}

fn file_type(path: &str) -> Option<String> {
    let extension = Path::new(path).extension()?.to_str()?;
    Some(extension.to_ascii_lowercase())
}

pub(crate) fn follow(state: &mut State) {
    let told = (state.facts.settings.get(EFFECTIVE)).map_or("", String::as_str);
    let known = &state.readings.openers;
    if known.told == told {
        return;
    }
    state.readings.openers = Openers::of(told);
    state.readings.revision += 1;
}

pub(crate) fn show(
    state: &mut State,
    file: ScreenFile,
    start: Option<f64>,
    beside: Option<TileKey>,
    tx: &mut Tx,
) {
    if state.window.tile.is_some() {
        let show = move |state: &mut State, tx: &mut Tx| show(state, file, start, beside, tx);
        crate::desktop::to_main(state, Box::new(show));
        crate::frame::raise_main();
        return;
    }
    crate::shell::uncover_tiles(state, tx);
    let (module, screen) = file.opened_in();
    let subject = file.subject(&state.facts.home_machine_id).to_string();
    let beside = beside.map(|at| (at.desktop, at.tile));
    match crate::module::show_tile_beside(state, module, screen, Some(&subject), beside, None, tx) {
        Ok(tile) => crate::files::parts::open(state, tile, &file, start, tx),
        Err(why) => {
            let path = &file.path;
            state
                .window
                .notify(format!("Could not open {path}: {why}"), tx);
        }
    }
}
