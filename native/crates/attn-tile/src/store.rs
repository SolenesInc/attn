//! Module data: values of any shape that attn holds for screens. A list of things is a keyed list,
//! a map from each item's key to the item. A change is a path and a new value, or a path and a
//! removal, and applying changes says which paths they touched.

use std::collections::{BTreeMap, BTreeSet};

use rune_luau::Data;

pub type Path = Vec<String>;

pub fn path(parts: &[&str]) -> Path {
    parts.iter().map(|p| (*p).to_owned()).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub path: Path,
    pub value: Option<Data>,
    /// The home has a value at `path` that it did not send.
    pub withheld: bool,
}

impl Change {
    pub fn put(path: Path, value: Data) -> Change {
        Change {
            path,
            value: Some(value),
            withheld: false,
        }
    }

    pub fn remove(path: Path) -> Change {
        Change {
            path,
            value: None,
            withheld: false,
        }
    }

    pub fn withhold(path: Path) -> Change {
        Change {
            withheld: true,
            ..Change::remove(path)
        }
    }
}

/// The paths that changes moved. A change that left its value as it was touches nothing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Touched {
    pub paths: Vec<Path>,
}

#[derive(Clone, Debug, Default)]
pub struct Store {
    root: BTreeMap<String, Data>,
    withheld: BTreeSet<Path>,
}

impl Store {
    pub fn apply(&mut self, changes: impl IntoIterator<Item = Change>) -> Touched {
        let mut touched = Touched::default();
        for change in changes {
            let withheld = self.withhold(&change);
            if set(&mut self.root, &change.path, change.value) || withheld {
                touched.paths.push(change.path);
            }
        }
        touched
    }

    /// Notes whether the home withholds what is at the change's path, and says whether that is new.
    fn withhold(&mut self, change: &Change) -> bool {
        if change.withheld {
            return self.withheld.insert(change.path.clone());
        }
        let before = self.withheld.len();
        (self.withheld)
            .retain(|held| !held.starts_with(&change.path) && !change.path.starts_with(held));
        self.withheld.len() < before
    }

    /// The withheld paths that hold, or lie in, what is at `path`.
    pub fn withheld_at<'a>(&'a self, path: &'a [String]) -> impl Iterator<Item = &'a Path> {
        (self.withheld.iter()).filter(move |held| held.starts_with(path) || path.starts_with(held))
    }

    pub fn get<S: AsRef<str>>(&self, path: &[S]) -> Option<&Data> {
        let (first, rest) = path.split_first()?;
        rest.iter()
            .try_fold(self.root.get(first.as_ref())?, |at, part| match at {
                Data::Map(map) => map.get(part.as_ref()),
                _ => None,
            })
    }

    pub fn get_child<S: AsRef<str>>(&self, parent: &[S], key: &str) -> Option<&Data> {
        match self.get(parent) {
            Some(Data::Map(map)) => map.get(key),
            _ => None,
        }
    }

    /// The keys of the keyed list at `list`, in key order.
    pub fn keys<S: AsRef<str>>(&self, list: &[S]) -> Vec<String> {
        match self.get(list) {
            Some(Data::Map(items)) => items.keys().cloned().collect(),
            _ => Vec::new(),
        }
    }
}

fn set(map: &mut BTreeMap<String, Data>, path: &[String], value: Option<Data>) -> bool {
    let Some((first, rest)) = path.split_first() else {
        return false;
    };
    if rest.is_empty() {
        return match value {
            Some(value) if map.get(first) == Some(&value) => false,
            Some(value) => {
                map.insert(first.clone(), value);
                true
            }
            None => map.remove(first).is_some(),
        };
    }
    if value.is_none() && !map.contains_key(first) {
        return false;
    }
    let child = map
        .entry(first.clone())
        .or_insert_with(|| Data::Map(BTreeMap::new()));
    if !matches!(child, Data::Map(_)) {
        if value.is_none() {
            return false;
        }
        *child = Data::Map(BTreeMap::new());
    }
    match child {
        Data::Map(inner) => set(inner, rest, value),
        _ => false,
    }
}
