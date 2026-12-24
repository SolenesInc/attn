use attn_protocol::FileAddress;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Address {
    Path {
        host: String,
        path: String,
    },
    AskPicture {
        ask_id: String,
        path: String,
    },
    Attachment {
        id: String,
    },
    NotebookFile {
        root: String,
        path: String,
    },
    SeedFile {
        seed_id: String,
        filename: String,
    },
    ModuleFile {
        module: String,
        path: String,
    },
    /// A file in a machine's cache of files brought for the viewer's profile.
    Brought {
        path: String,
    },
    /// A file in the folder a person edits a module in.
    ModuleSource {
        module: String,
        path: String,
    },
}

pub fn parse_address(wire: FileAddress) -> Result<Address, String> {
    let named = [
        wire.path.map(|at| Address::Path {
            host: at.host.unwrap_or_default(),
            path: at.path,
        }),
        wire.ask_picture.map(|at| Address::AskPicture {
            ask_id: at.ask_id,
            path: at.path,
        }),
        wire.attachment.map(|at| Address::Attachment { id: at.id }),
        wire.notebook_file.map(|at| Address::NotebookFile {
            root: at.root.unwrap_or_default(),
            path: at.path,
        }),
        wire.seed_file.map(|at| Address::SeedFile {
            seed_id: at.seed_id,
            filename: at.filename,
        }),
        wire.module_file.map(|at| Address::ModuleFile {
            module: at.module,
            path: at.path,
        }),
    ];
    let mut named = named.into_iter().flatten();
    match (named.next(), named.next()) {
        (Some(address), None) => Ok(address),
        _ => Err("a file address names exactly one file".to_owned()),
    }
}
