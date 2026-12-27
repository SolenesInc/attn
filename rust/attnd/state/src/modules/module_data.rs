use std::collections::HashMap;

use attn_modules::modules::Tree;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModuleKey {
    pub profile: String,
    pub module: String,
}

/// The data of every module that the home has read. Whoever holds it reads, changes, saves and sends in one step.
#[derive(Default)]
pub struct Trees(pub HashMap<ModuleKey, Tree>);
