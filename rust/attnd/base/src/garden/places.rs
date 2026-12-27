/// A folder on a machine, as attn compares folders.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Place {
    pub machine: String,
    pub path: String,
}
