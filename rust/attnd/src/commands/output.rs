//! Writing to stdout and stderr as Go's fmt does: at once, and with the end that Go's runtime gives a program whose reader
//! went away.

use std::fs::File;
use std::io::{self, Error, ErrorKind, Write};
use std::mem::ManuallyDrop;
use std::os::fd::{FromRawFd, RawFd};

pub fn write_stdout(text: &[u8]) {
    ended_by_a_closed_pipe(write_all(libc::STDOUT_FILENO, text));
}

pub fn write_stderr(text: &[u8]) {
    ended_by_a_closed_pipe(write_all(libc::STDERR_FILENO, text));
}

/// For a command that answers with what went wrong while it wrote.
pub fn try_write_stdout(text: &[u8]) -> io::Result<()> {
    let written = write_all(libc::STDOUT_FILENO, text);
    if let Err(err) = &written
        && err.kind() == ErrorKind::BrokenPipe
    {
        end_by_sigpipe();
    }
    written
}

/// Whoever started this program can hand it a descriptor that does not block, and Go waits there too.
pub fn write_all(fd: RawFd, mut text: &[u8]) -> io::Result<()> {
    let mut to = ManuallyDrop::new(unsafe { File::from_raw_fd(fd) });
    while !text.is_empty() {
        match to.write(text) {
            Ok(written) => text = &text[written..],
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) if err.kind() == ErrorKind::WouldBlock => wait_until(fd, libc::POLLOUT)?,
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

pub fn wait_until(fd: RawFd, events: libc::c_short) -> io::Result<()> {
    let mut poll = libc::pollfd {
        fd,
        events,
        revents: 0,
    };
    match unsafe { libc::poll(&raw mut poll, 1, -1) } {
        -1 => Err(Error::last_os_error()).or_else(|err| match err.kind() {
            ErrorKind::Interrupted => Ok(()),
            _ => Err(err),
        }),
        _ => Ok(()),
    }
}

fn ended_by_a_closed_pipe(written: io::Result<()>) {
    if written.is_err_and(|err| err.kind() == ErrorKind::BrokenPipe) {
        end_by_sigpipe();
    }
}

fn end_by_sigpipe() -> ! {
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
        libc::raise(libc::SIGPIPE);
    }
    std::process::abort()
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
pub(crate) use {errprint, errprintln, outprint, outprintln};

#[cfg(test)]
mod tests {
    use std::io::{Read, pipe};
    use std::os::fd::AsRawFd;

    use super::write_all;

    #[test]
    #[allow(clippy::disallowed_methods)]
    fn a_pipe_that_does_not_block_gets_all_of_it() {
        let (mut reader, writer) = pipe().unwrap();
        assert_eq!(
            unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) },
            0
        );
        let sent = vec![b'x'; 400_000];
        let got = std::thread::spawn(move || {
            let mut got = Vec::new();
            reader.read_to_end(&mut got).unwrap();
            got.len()
        });
        write_all(writer.as_raw_fd(), &sent).unwrap();
        drop(writer);
        assert_eq!(got.join().unwrap(), sent.len());
    }
}
