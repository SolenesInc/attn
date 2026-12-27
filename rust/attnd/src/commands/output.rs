//! Printing as Go's fmt does.

use std::io;

use attn_machine::output;
pub use attn_machine::output::{wait_until, write_all};

#[expect(
    clippy::disallowed_methods,
    reason = "the commands print through this module, which only they can name"
)]
pub fn write_stdout(text: &[u8]) {
    output::write_stdout(text);
}

#[expect(
    clippy::disallowed_methods,
    reason = "the commands print through this module, which only they can name"
)]
pub fn write_stderr(text: &[u8]) {
    output::write_stderr(text);
}

#[expect(
    clippy::disallowed_methods,
    reason = "the commands print through this module, which only they can name"
)]
pub fn try_write_stdout(text: &[u8]) -> io::Result<()> {
    output::try_write_stdout(text)
}

macro_rules! outprint {
    ($($text:tt)*) => { $crate::commands::output::write_stdout(format!($($text)*).as_bytes()) };
}
macro_rules! outprintln {
    () => { $crate::commands::output::write_stdout(b"\n") };
    ($($text:tt)*) => { $crate::commands::output::write_stdout((format!($($text)*) + "\n").as_bytes()) };
}
macro_rules! errprint {
    ($($text:tt)*) => { $crate::commands::output::write_stderr(format!($($text)*).as_bytes()) };
}
macro_rules! errprintln {
    ($($text:tt)*) => { $crate::commands::output::write_stderr((format!($($text)*) + "\n").as_bytes()) };
}
pub(super) use {errprint, errprintln, outprint, outprintln};
