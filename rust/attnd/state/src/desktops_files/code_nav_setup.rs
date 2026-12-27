use std::collections::HashSet;

use parking_lot::Mutex;

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct SetupKey {
    pub host: String,
    pub repository: String,
    pub language: String,
}

/// The setups whose agent is being started, so that none gets two.
#[derive(Default)]
pub struct CodeNavSetups(pub Mutex<HashSet<SetupKey>>);
