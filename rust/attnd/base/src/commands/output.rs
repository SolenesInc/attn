//! Printing as Go's fmt does.

use std::io;

use attn_machine::output;

pub fn write_stdout(text: &[u8]) {
    #[expect(
        clippy::disallowed_methods,
        reason = "the commands print through this module, which only they can name"
    )]
    output::write_stdout(text);
}

pub fn write_stderr(text: &[u8]) {
    #[expect(
        clippy::disallowed_methods,
        reason = "the commands print through this module, which only they can name"
    )]
    output::write_stderr(text);
}

pub fn try_write_stdout(text: &[u8]) -> io::Result<()> {
    #[expect(
        clippy::disallowed_methods,
        reason = "the commands print through this module, which only they can name"
    )]
    output::try_write_stdout(text)
}

#[macro_export]
macro_rules! outprint {
    ($($text:tt)*) => { $crate::commands::output::write_stdout(format!($($text)*).as_bytes()) };
}

#[macro_export]
macro_rules! outprintln {
    () => { $crate::commands::output::write_stdout(b"\n") };
    ($($text:tt)*) => { $crate::commands::output::write_stdout((format!($($text)*) + "\n").as_bytes()) };
}

#[macro_export]
macro_rules! errprint {
    ($($text:tt)*) => { $crate::commands::output::write_stderr(format!($($text)*).as_bytes()) };
}

#[macro_export]
macro_rules! errprintln {
    ($($text:tt)*) => { $crate::commands::output::write_stderr((format!($($text)*) + "\n").as_bytes()) };
}
