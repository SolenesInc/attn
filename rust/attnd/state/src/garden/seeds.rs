use std::collections::{BTreeMap, HashMap};
use std::time::SystemTime;

use attn_garden::garden::{Bed, PlotTree, Seeds};
use attn_rt::docstore::Document;

/// What the garden keeps of a document beside what it says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub rev: i64,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

impl From<&Document> for Stamp {
    fn from(doc: &Document) -> Stamp {
        Stamp {
            rev: doc.rev,
            created_at: doc.created_at,
            updated_at: doc.updated_at,
        }
    }
}

/// Seeds with the newest first.
#[derive(Debug, Clone, Default)]
pub struct GardenSeeds {
    pub seeds: Seeds,
    pub stamps: HashMap<String, Stamp>,
    pub plots: PlotTree,
    pub unreadable: BTreeMap<String, String>,
}

/// Beds by name.
#[derive(Debug, Clone, Default)]
pub struct GardenBeds {
    pub beds: Vec<Bed>,
    pub stamps: HashMap<String, Stamp>,
}
