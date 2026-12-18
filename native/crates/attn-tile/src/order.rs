//! A keyed list held in order by an order function. The function sees one item and reads other
//! kept data; each run's reads are recorded, so a change runs the function again only for the
//! items it touched and the items whose reads it touched. The order itself is native data.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::kept::{Kept, Path, Touched};

/// One part of an item's position. Positions compare part by part; a section name comes first.
#[derive(Clone, Debug)]
pub enum Part {
    Bool(bool),
    Number(f64),
    Text(String),
}

impl Part {
    fn rank(&self) -> u8 {
        match self {
            Part::Bool(_) => 0,
            Part::Number(_) => 1,
            Part::Text(_) => 2,
        }
    }
}

impl Ord for Part {
    fn cmp(&self, other: &Part) -> Ordering {
        match (self, other) {
            (Part::Bool(a), Part::Bool(b)) => a.cmp(b),
            (Part::Number(a), Part::Number(b)) => a.total_cmp(b),
            (Part::Text(a), Part::Text(b)) => a.cmp(b),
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

pub struct Ordered {
    list: Path,
    placed: HashMap<String, Placed>,
    order: BTreeSet<(Position, String)>,
    readers: BTreeMap<Path, BTreeSet<String>>,
    wakes: BTreeMap<String, BTreeSet<String>>,
    sections: HashMap<String, usize>,
}

impl Ordered {
    pub fn new(list: Path) -> Ordered {
        Ordered {
            list,
            placed: HashMap::new(),
            order: BTreeSet::new(),
            readers: BTreeMap::new(),
            wakes: BTreeMap::new(),
            sections: HashMap::new(),
        }
    }

    pub fn list(&self) -> &Path {
        &self.list
    }

    /// The keys whose order function must run again after `touched`: items changed, added or
    /// removed, and items that read a touched path, a path under it or a path above it.
    pub fn affected(&self, kept: &Kept, touched: &Touched) -> BTreeSet<String> {
        let mut keys = BTreeSet::new();
        for path in &touched.paths {
            if path.len() > self.list.len() && path.starts_with(&self.list) {
                keys.insert(path[self.list.len()].clone());
            } else if self.list.starts_with(path) {
                keys.extend(self.placed.keys().cloned());
                keys.extend(kept.keys(&self.list));
            }
            for end in 1..=path.len() {
                if let Some(readers) = self.readers.get(&path[..end]) {
                    keys.extend(readers.iter().cloned());
                }
            }
            for (read, readers) in self.readers.range(path.clone()..) {
                if !read.starts_with(path) {
                    break;
                }
                keys.extend(readers.iter().cloned());
            }
        }
        keys
    }

    /// The keys whose order asked about a time that has now passed.
    pub fn due(&self, now: &str) -> BTreeSet<String> {
        self.wakes
            .range(..=now.to_owned())
            .flat_map(|(_, keys)| keys.iter().cloned())
            .collect()
    }

    /// Takes the order function's run for `key`, or the item's removal.
    pub fn place(&mut self, key: &str, run: Option<Run>) {
        if let Some(old) = self.placed.remove(key) {
            self.unplace(key, old);
        }
        let Some(run) = run else { return };
        for read in &run.reads {
            self.readers
                .entry(read.clone())
                .or_default()
                .insert(key.to_owned());
        }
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
        for read in old.reads {
            if let Some(readers) = self.readers.get_mut(&read) {
                readers.remove(key);
                if readers.is_empty() {
                    self.readers.remove(&read);
                }
            }
        }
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

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn count(&self, section: &str) -> usize {
        self.sections.get(section).copied().unwrap_or(0)
    }
}

fn section_of(position: &Position) -> Option<&str> {
    match position.first() {
        Some(Part::Text(section)) => Some(section),
        _ => None,
    }
}
