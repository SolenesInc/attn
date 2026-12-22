//! The data module screens keep on this machine, in one preference: by profile, module and name.

use std::collections::BTreeMap;

use attn_tile::{Data, Saved};

use crate::{State, UpdateIf};

const PREF: &str = "modules.machine_data";

type Values = BTreeMap<String, BTreeMap<String, BTreeMap<String, serde_json::Value>>>;

fn stored() -> Values {
    crate::frame::pref_string(PREF)
        .and_then(|stored| serde_json::from_str(&stored).ok())
        .unwrap_or_default()
}

/// What `profile`'s screens kept, by module and name.
pub(super) fn of(profile: &str) -> impl Fn(&str, &str) -> Option<Data> {
    let kept = stored().remove(profile).unwrap_or_default();
    move |module, name| Some(crate::view::data_of(kept.get(module)?.get(name)?))
}

/// Saves what the screens of this window kept, and tells the app's other windows.
pub(crate) fn save(state: &State, saved: Vec<Saved>) {
    if saved.is_empty() {
        return;
    }
    write(saved.clone());
    let hear = || -> UpdateIf {
        let saved = saved.clone();
        Box::new(move |state, _| {
            state.views.scripts.hear_saved(saved);
            true
        })
    };
    if state.window.tile.is_some() {
        state.shared.wake_main_for(hear());
    }
    state.shared.wake_pop_outs_for(hear);
}

/// Saves what the screens of this window have yet to save, for a window that closes.
pub(crate) fn save_the_rest(state: &State) {
    save(state, state.views.scripts.take_unsaved());
}

fn write(saved: Vec<Saved>) {
    let mut all = stored();
    for Saved {
        profile,
        module,
        name,
        value,
    } in saved
    {
        let names = (all.entry(profile).or_default()).entry(module).or_default();
        match value {
            Some(value) => names.insert(name, crate::view::value_of(&value)),
            None => names.remove(&name),
        };
    }
    match serde_json::to_string(&all) {
        Ok(json) => crate::frame::set_pref_string(PREF, &json),
        Err(why) => eprintln!("attn-app: {PREF} was not saved: {why}"),
    }
}
