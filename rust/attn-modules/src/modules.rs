mod copy;
mod data;
mod folder;
mod guide;
mod manifest;
mod problem;
mod programs;
mod store;
mod types;
mod values;
mod versions;

pub use copy::{Copy, MAX_COPY_BYTES, read_copy, write_copy};
pub use data::{Change, SaveError, Tree, decode_value, format_path};
pub use folder::{Executables, Files, part_of_module};
pub use guide::{BOARD_GUIDE, GUIDE, LUAU_GUIDE, PROGRAMS_GUIDE, SURFACE_GUIDE, types};
pub use manifest::{
    ApiFit, ApiRange, At, BASELINE_API, CarriedOutBy, Command, CommandWhere, DataName, Error,
    Event, ItemList, MANIFEST_NAME, Manifest, Place, Program, RESERVED_NAME, Refusal, Screen, When,
    codes, parse_manifest, valid_name,
};
pub use problem::Problem;
pub use programs::Start;
pub use store::{
    BeforeRun, CHECKER_NAME, Check, CommitResult, Gate, Maker, MakerKind, Module, Origin,
    PluginModule, Source, Store, StoredFile, Taken, Version, built_in, built_ins, fill_run_folder,
    has_scripts, shipped, wire_files,
};
pub use types::{Field, Type, TypeKind};
pub use values::{
    ATTN_TAG, AttnKind, LocatedValue, MACHINE_FIELD, PATH_FIELD, located_machines, located_values,
    read_resolved_tagged, read_tagged, read_tagged_json, rekey_located, stamp_untyped,
};

pub fn pasted_picture(id: &str) -> String {
    format!("pasted/{id}.png")
}
