//! Go's internal/surface: the nodes of a surface, what a frame changes in them, and their plain form.

pub mod catalog;
mod frame;
mod order;
mod plain;
mod read;
mod reference;

pub use catalog::KIND_NAMES as KINDS;
pub use frame::{In, MAX_DEPTH, Node, ROOT, Refusal, Surface};
pub use order::{between, spread};
pub use plain::{Frame, apply_frames, parse_input, plain};
pub use reference::{guide, reference};
