//! The guides to writing a module, from the files that Go embeds.

/// The default module guide overview, workflow, and module.toml reference.
pub const GUIDE: &str = include_str!("../../../../internal/modules/guide.md");
/// Teaches writing Luau module screens.
pub const LUAU_GUIDE: &str = include_str!("../../../../internal/modules/luau.md");
/// Teaches writing module programs, their stdio JSON protocol, and module data.
pub const PROGRAMS_GUIDE: &str = include_str!("../../../../internal/modules/programs.md");
/// Teaches writing program-driven module surface screens and their frame/action protocol.
pub const SURFACE_GUIDE: &str = include_str!("../../../../internal/modules/surface.md");

/// Teaches an agent to read and change the user's Board.
pub const BOARD_GUIDE: &str = include_str!("../../../../internal/modules/board.md");

mod generated;

/// The Luau types of the data a module screen reads: attn.d.luau, then Session and the types it uses as the protocol
/// defines them.
pub fn types() -> String {
    let store = include_str!("../../../../internal/modules/attn.d.luau");
    format!("{store}{}", generated::SESSION_TYPES)
}
