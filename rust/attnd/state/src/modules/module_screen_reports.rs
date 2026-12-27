use std::collections::HashMap;

use parking_lot::Mutex;

#[derive(Default)]
pub struct ModuleScreenReports(pub Mutex<HashMap<u64, HashMap<Place, Report>>>);

#[derive(PartialEq, Eq, Hash)]
pub struct Place {
    pub desktop: String,
    pub tile: String,
}

pub struct Report {
    pub profile: String,
    pub screen: ScreenRun,
    pub problem: String,
    pub line: i64,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenRun {
    pub module: String,
    pub screen: String,
    pub version: i64,
}
