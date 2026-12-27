use std::collections::HashMap;

use attn_machine::machinevitals::{Processes, Sampler};
use parking_lot::Mutex;

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct LoadOwner {
    pub kind: String,
    pub id: String,
}

pub struct OwnedLoad {
    pub owner: LoadOwner,
    pub cores: f32,
    pub memory_mb: i32,
}

pub struct Reading {
    pub at: i64,
    pub cores: f32,
    pub memory_mb: i32,
    pub owners: Vec<OwnedLoad>,
}

pub struct NamedOwner {
    pub name: String,
    pub last: i64,
}

#[derive(Default)]
pub struct Kept {
    pub readings: Vec<Reading>,
    pub names: HashMap<LoadOwner, NamedOwner>,
}

pub struct Load {
    pub vitals: Sampler,
    pub processes: Processes,
    pub kept: Mutex<Kept>,
}
