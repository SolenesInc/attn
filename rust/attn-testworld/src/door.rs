use std::fmt::Display;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::thread;

/// A socket of the test. Each caller gets a thread, and nobody is let in once this is dropped.
pub struct Door(Arc<UnixListener>);

impl Door {
    pub fn open(socket: &Path, greet: impl Fn(UnixStream) + Send + Sync + 'static) -> Door {
        let listener = Arc::new(UnixListener::bind(socket).unwrap());
        let (listening, greet) = (listener.clone(), Arc::new(greet));
        thread::spawn(move || {
            while let Ok((caller, _)) = listening.accept() {
                let greet = greet.clone();
                thread::spawn(move || greet(caller));
            }
        });
        Door(listener)
    }
}

/// Sends the line in one write: the daemon may answer and close as soon as it has read the message, before a newline sent apart.
pub fn send_line(mut to: &UnixStream, line: impl Display) -> io::Result<()> {
    to.write_all(format!("{line}\n").as_bytes())
}

impl Drop for Door {
    fn drop(&mut self) {
        unsafe { libc::shutdown(self.0.as_raw_fd(), libc::SHUT_RDWR) };
    }
}
