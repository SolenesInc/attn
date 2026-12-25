//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use attn_foundation::setting;

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "change_module_data",
        "module_program_set",
        "module_screen_report",
        "run_module_command",
        "surface_action",
    ],
    socket: &["surface_stream"],
    machine: &["module_folder_read", "module_folder_write"],
    catalog: &[
        "artifact list",
        "artifact publish",
        "artifact show",
        "artifact withdraw",
        "module data get",
        "module data put",
        "module data remove",
        "module files",
        "module guide",
        "module ls",
        "module new",
        "module open",
        "module programs",
        "module pull",
        "module push",
        "module remove",
        "module restore",
        "module run",
        "module show",
        "module start",
        "module stop",
        "module undo",
        "surface close",
        "surface guide",
        "surface ls",
        "surface open",
        "surface press",
        "surface read",
        "surface shot",
    ],
    gateway: &["artifact_comment"],
    bridge_channels: &["artifact"],
    steps: &[
        Step::EndRunningModuleCommandRuns,
        Step::ReapModulePrograms,
        Step::SetUpModules,
        Step::StopModules,
        Step::SweepOrphanSurfaceTiles,
    ],
    settings: &[&setting::SIDEBAR_SCREEN],
    ..Unconverted::NOTHING
};
