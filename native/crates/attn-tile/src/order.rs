//! A keyed list held in order by an order function. The function sees one item and reads other
//! module data; each run's reads are recorded, so a change runs the function again only for the
//! items it touched and the items whose reads it touched. The order itself is native data.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::store::{Path, Store, Touched};

/// One part of an item's position. Positions compare part by part; a section name comes first.
/// A `Desc` part, which `store.desc` marks, compares in reverse.
#[derive(Clone, Debug)]
pub enum Part {
    Bool(bool),
    Number(f64),
    Text(String),
    Desc(Box<Part>),
}

impl Part {
    fn rank(&self) -> u8 {
        match self {
            Part::Bool(_) => 0,
            Part::Number(_) => 1,
            Part::Text(_) => 2,
            Part::Desc(_) => 3,
        }
    }
}

impl Ord for Part {
    fn cmp(&self, other: &Part) -> Ordering {
        match (self, other) {
            (Part::Bool(a), Part::Bool(b)) => a.cmp(b),
            (Part::Number(a), Part::Number(b)) => a.total_cmp(b),
            (Part::Text(a), Part::Text(b)) => a.cmp(b),
            (Part::Desc(a), Part::Desc(b)) => b.cmp(a),
            _ => self.rank().cmp(&other.rank()),
        }
    }
}

impl PartialOrd for Part {
    fn partial_cmp(&self, other: &Part) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Part {
    fn eq(&self, other: &Part) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Part {}

pub type Position = Vec<Part>;

/// What one run of the order function gave: the item's position, or none to leave it out, the
/// paths it read, and the earliest time it asked about that has not passed.
#[derive(Clone, Debug, Default)]
pub struct Run {
    pub position: Option<Position>,
    pub reads: Vec<Path>,
    pub wake_at: Option<String>,
}

struct Placed {
    position: Option<Position>,
    reads: Vec<Path>,
    wake_at: Option<String>,
}

/// Which keys read each path, so a change finds the keys whose reads it touched.
#[derive(Default)]
pub struct Readers {
    by_path: BTreeMap<Path, BTreeSet<String>>,
}

impl Readers {
    pub fn add(&mut self, key: &str, reads: &[Path]) {
        for read in reads {
            self.by_path
                .entry(read.clone())
                .or_default()
                .insert(key.to_owned());
        }
    }

    pub fn remove(&mut self, key: &str, reads: &[Path]) {
        for read in reads {
            if let Some(readers) = self.by_path.get_mut(read) {
                readers.remove(key);
                if readers.is_empty() {
                    self.by_path.remove(read);
                }
            }
        }
    }

    /// The keys that read a path `touched` moved, a path under it or a path above it.
    pub fn of(&self, touched: &Touched, keys: &mut BTreeSet<String>) {
        for path in &touched.paths {
            for end in 1..=path.len() {
                if let Some(readers) = self.by_path.get(&path[..end]) {
                    keys.extend(readers.iter().cloned());
                }
            }
            for (read, readers) in self.by_path.range(path.clone()..) {
                if !read.starts_with(path) {
                    break;
                }
                keys.extend(readers.iter().cloned());
            }
        }
    }
}

pub struct Ordered {
    list: Path,
    placed: HashMap<String, Placed>,
    order: BTreeSet<(Position, String)>,
    readers: Readers,
    wakes: BTreeMap<String, BTreeSet<String>>,
    sections: BTreeMap<String, usize>,
}

impl Ordered {
    pub fn new(list: Path) -> Ordered {
        Ordered {
            list,
            placed: HashMap::new(),
            order: BTreeSet::new(),
            readers: Readers::default(),
            wakes: BTreeMap::new(),
            sections: BTreeMap::new(),
        }
    }

    pub fn list(&self) -> &Path {
        &self.list
    }

    /// The keys whose order function must run again after `touched`: items changed, added or
    /// removed, and items that read a touched path, a path under it or a path above it.
    pub fn affected(&self, store: &Store, touched: &Touched) -> BTreeSet<String> {
        let mut keys = BTreeSet::new();
        for path in &touched.paths {
            if path.len() > self.list.len() && path.starts_with(&self.list) {
                keys.insert(path[self.list.len()].clone());
            } else if self.list.starts_with(path) {
                keys.extend(self.placed.keys().cloned());
                keys.extend(store.keys(&self.list));
            }
        }
        self.readers.of(touched, &mut keys);
        keys
    }

    /// The keys whose order asked about a time that has now passed.
    pub fn due(&self, now: &str) -> BTreeSet<String> {
        self.wakes
            .range(..=now.to_owned())
            .flat_map(|(_, keys)| keys.iter().cloned())
            .collect()
    }

    /// The earliest time an order asked about that is still to come.
    pub fn next_wake(&self, now: &str) -> Option<&str> {
        self.wakes
            .range::<str, _>((std::ops::Bound::Excluded(now), std::ops::Bound::Unbounded))
            .next()
            .map(|(at, _)| at.as_str())
    }

    /// Takes the order function's run for `key`, or the item's removal.
    pub fn place(&mut self, key: &str, run: Option<Run>) {
        if let Some(old) = self.placed.remove(key) {
            self.unplace(key, old);
        }
        let Some(run) = run else { return };
        self.readers.add(key, &run.reads);
        if let Some(at) = &run.wake_at {
            self.wakes
                .entry(at.clone())
                .or_default()
                .insert(key.to_owned());
        }
        if let Some(position) = &run.position {
            if let Some(section) = section_of(position) {
                *self.sections.entry(section.to_owned()).or_default() += 1;
            }
            self.order.insert((position.clone(), key.to_owned()));
        }
        self.placed.insert(
            key.to_owned(),
            Placed {
                position: run.position,
                reads: run.reads,
                wake_at: run.wake_at,
            },
        );
    }

    fn unplace(&mut self, key: &str, old: Placed) {
        self.readers.remove(key, &old.reads);
        if let Some(at) = old.wake_at
            && let Some(keys) = self.wakes.get_mut(&at)
        {
            keys.remove(key);
            if keys.is_empty() {
                self.wakes.remove(&at);
            }
        }
        if let Some(position) = old.position {
            if let Some(section) = section_of(&position)
                && let Some(n) = self.sections.get_mut(section)
            {
                *n -= 1;
            }
            self.order.remove(&(position, key.to_owned()));
        }
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.order.iter().map(|(_, key)| key.as_str())
    }

    /// The keys of `section`, in order.
    pub fn keys_of<'a>(&'a self, section: &'a str) -> impl Iterator<Item = &'a str> {
        let first = (vec![Part::Text(section.to_owned())], String::new());
        (self.order.range(first..))
            .take_while(move |(position, _)| section_of(position) == Some(section))
            .map(|(_, key)| key.as_str())
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn count(&self, section: &str) -> usize {
        self.sections.get(section).copied().unwrap_or(0)
    }

    /// The sections that hold an item, in the list's order.
    pub fn sections(&self) -> impl Iterator<Item = &str> {
        (self.sections.iter())
            .filter(|(_, n)| **n > 0)
            .map(|(section, _)| section.as_str())
    }

    /// The section of `key`'s position, while it has one.
    pub fn section(&self, key: &str) -> Option<&str> {
        (self.placed.get(key)).and_then(|placed| section_of(placed.position.as_ref()?))
    }
}

fn section_of(position: &Position) -> Option<&str> {
    match position.first() {
        Some(Part::Text(section)) => Some(section),
        _ => None,
    }
}
