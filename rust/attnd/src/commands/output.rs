//! Printing as Go's fmt does.

pub use attn_machine::output::*;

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
pub(crate) use {errprint, errprintln, outprint, outprintln};
