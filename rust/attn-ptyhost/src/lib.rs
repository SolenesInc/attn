//! The records, the protocol and the program files of the processes that hold terminals and agents, converted from Go one
//! module for each package. LEFT_OUT.md lists what each module leaves out, and what happens in its place.

pub mod conn;
pub mod harnesshost;
mod process;
pub mod ptyhost;
pub mod ptyworker;
mod records;
pub mod starting;

pub use records::ReadError;
