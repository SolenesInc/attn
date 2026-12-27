mod copy;
mod data;
mod folder;
mod guide;
mod manifest;
mod problem;
mod programs;
mod store;
mod take;
mod types;
mod versions;

pub use copy::{Copy, MAX_COPY_BYTES, Pulled, read_copy, record_pull, write_copy};
pub use data::{Change, SaveError, Tree, decode_value, format_path};
pub use folder::{Executables, Files, part_of_module, watched_path};
pub use guide::{GUIDE, LUAU_GUIDE, PROGRAMS_GUIDE, SURFACE_GUIDE, types};
pub use manifest::{
    At, Caller, Command, DataIn, DataName, Effect, Error, Event, MANIFEST_NAME, Manifest, Place,
    Program, RESERVED_NAME, Refusal, Screen, When, codes, parse_manifest, valid_name,
};
pub use problem::Problem;
pub use programs::{Label, Labels, Start};
pub use store::{
    BeforeRun, CHECKER_NAME, Gate, Maker, MakerKind, Module, PluginModule, Source, Store,
    StoredFile, Version, built_in, built_ins, fill_run_folder, has_scripts, shipped, wire_files,
};
pub use take::{Check, Taken};
pub use types::{Field, Type, TypeKind};

pub fn pasted_picture(id: &str) -> String {
    format!("pasted/{id}.png")
}
