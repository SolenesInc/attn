use attn_protocol::{FileAddress, PathAddress};

/// A file that a message links, on the machine that its writer worked on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedFile {
    pub host: String,
    pub path: String,
}

impl LinkedFile {
    pub fn address(&self) -> FileAddress {
        FileAddress {
            path: Some(PathAddress {
                host: Some(self.host.clone()),
                path: self.path.clone(),
            }),
            ..FileAddress::default()
        }
    }
}
