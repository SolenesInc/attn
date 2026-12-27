//! The records, the protocol and the program files of the processes that hold terminals and agents.

pub mod conn;
pub mod harnesshost;
mod process;
pub mod ptyhost;
pub mod ptyworker;
mod records;
pub mod starting;

pub use records::ReadError;
