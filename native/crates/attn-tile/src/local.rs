//! Module data the app keeps itself: which data names live in the window or on this machine, the
//! writes screens made to them, and the machine's values the host has yet to save.

use std::collections::{BTreeMap, BTreeSet};

use rune_luau::Data;

use crate::fences;
use crate::store::{Change, Path, Store, Touched};

/// Where the app keeps a data name that the home does not hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// In the window, until it closes or shows another profile.
    Window,
    /// As in the window, and saved on this machine for the profile.
    Machine,
}

/// The data names the app keeps, by module.
pub type Kept = BTreeMap<String, BTreeMap<String, Keep>>;

/// The value of a machine name for the host to save for `profile`: none when it was removed.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub profile: String,
    pub module: String,
    pub name: String,
    pub value: Option<Data>,
}

#[derive(Default)]
pub(crate) struct Local {
    profile: String,
    names: Kept,
    written: Vec<Path>,
    unsaved: BTreeSet<(String, String)>,
    saved_at: Option<f64>,
}

impl Local {
    pub(crate) fn is(&self, profile: &str, names: &Kept) -> bool {
        self.profile == profile && self.names == *names
    }

    /// Keeps `names` of `profile` from now on, and gives the changes that fit the store to them: a
    /// name kept as before keeps its value, any other starts from its `saved` value on this machine
    /// or empty, and a name no longer kept goes.
    pub(crate) fn keep(
        &mut self,
        profile: &str,
        names: Kept,
        saved: impl Fn(&str, &str) -> Option<Data>,
    ) -> Vec<Change> {
        let of_another_profile = self.profile != profile;
        let mut changes: Vec<Change> = each(&self.names)
            .filter(|(module, name, _)| find(&names, module, name).is_none())
            .map(|(module, name, _)| Change::remove(path(module, name)))
            .collect();
        for (module, name, keep) in each(&names) {
            if of_another_profile || find(&self.names, module, name) != Some(keep) {
                changes.push(Change {
                    path: path(module, name),
                    value: (keep == Keep::Machine)
                        .then(|| saved(module, name))
                        .flatten(),
                });
            }
        }
        profile.clone_into(&mut self.profile);
        self.names = names;
        changes
    }

    pub(crate) fn keeps(&self, module: &str, name: &str) -> bool {
        find(&self.names, module, name).is_some()
    }

    /// Notes the paths a screen's own write moved.
    pub(crate) fn wrote(&mut self, touched: Touched) {
        for path in &touched.paths {
            if let [module, name, ..] = path.as_slice()
                && find(&self.names, module, name) == Some(Keep::Machine)
            {
                self.unsaved.insert((module.clone(), name.clone()));
            }
        }
        self.written.extend(touched.paths);
    }

    /// The changes that bring in what another window saved, but for a name this one has yet to save.
    pub(crate) fn heard(&self, saved: Vec<Saved>) -> Vec<Change> {
        (saved.into_iter())
            .filter(|s| {
                s.profile == self.profile
                    && find(&self.names, &s.module, &s.name) == Some(Keep::Machine)
                    && !(self.unsaved).contains(&(s.module.clone(), s.name.clone()))
            })
            .map(|s| Change {
                path: path(&s.module, &s.name),
                value: s.value,
            })
            .collect()
    }

    pub(crate) fn take_written(&mut self) -> Touched {
        Touched {
            paths: std::mem::take(&mut self.written),
        }
    }

    /// What the host saves now, or the seconds until it does when it last saved less than
    /// [`fences::SAVE_EVERY_S`] ago.
    pub(crate) fn due(&mut self, now: f64, store: &Store) -> (Vec<Saved>, Option<f64>) {
        if self.unsaved.is_empty() {
            return (Vec::new(), None);
        }
        let wait = (self.saved_at).map_or(0.0, |at| at + fences::SAVE_EVERY_S - now);
        if wait > 0.0 {
            return (Vec::new(), Some(wait));
        }
        self.saved_at = Some(now);
        (self.take_unsaved(store), None)
    }

    pub(crate) fn take_unsaved(&mut self, store: &Store) -> Vec<Saved> {
        (std::mem::take(&mut self.unsaved).into_iter())
            .map(|(module, name)| Saved {
                profile: self.profile.clone(),
                value: store.get(&[&module, &name]).cloned(),
                module,
                name,
            })
            .collect()
    }
}

fn each(names: &Kept) -> impl Iterator<Item = (&str, &str, Keep)> {
    (names.iter()).flat_map(|(module, names)| {
        (names.iter()).map(move |(name, keep)| (module.as_str(), name.as_str(), *keep))
    })
}

fn find(names: &Kept, module: &str, name: &str) -> Option<Keep> {
    names.get(module)?.get(name).copied()
}

fn path(module: &str, name: &str) -> Path {
    vec![module.to_owned(), name.to_owned()]
}
