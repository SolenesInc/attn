use std::fmt::Display;
use std::io::{self, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

/// A socket of the test. Each caller gets a thread, and nobody is let in once this is dropped.
pub struct Door {
    socket: PathBuf,
    closed: Arc<AtomicBool>,
}

impl Door {
    pub fn open(socket: &Path, greet: impl Fn(UnixStream) + Send + Sync + 'static) -> Door {
        let listener = UnixListener::bind(socket).unwrap();
        let closed = Arc::new(AtomicBool::new(false));
        let (closing, greet) = (closed.clone(), Arc::new(greet));
        thread::spawn(move || {
            while let Ok((caller, _)) = listener.accept() {
                if closing.load(Ordering::Acquire) {
                    return;
                }
                let greet = greet.clone();
                thread::spawn(move || greet(caller));
            }
        });
        Door {
            socket: socket.into(),
            closed,
        }
    }
}

/// Sends the line in one write: the daemon may answer and close as soon as it has read the message, before a newline sent apart.
pub fn send_line(mut to: &UnixStream, line: impl Display) -> io::Result<()> {
    to.write_all(format!("{line}\n").as_bytes())
}

impl Drop for Door {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        let _ = UnixStream::connect(&self.socket);
    }
}
