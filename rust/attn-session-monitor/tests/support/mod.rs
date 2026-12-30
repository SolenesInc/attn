#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test harness exercises runtime, socket, and filesystem primitives directly"
)]
#![expect(
    dead_code,
    reason = "shared test support includes helpers used only by some integration tests"
)]
#![expect(
    clippy::unimplemented,
    reason = "test double stubs unexercised trait methods"
)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};

use attn_rt::clock;
use parking_lot::Mutex;

pub mod world;

/// The test's side of the step clock's socket.
pub struct Hub(Mutex<(BufReader<UnixStream>, bool)>);

impl Hub {
    pub fn start() -> Hub {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("clock.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        unsafe { std::env::set_var(clock::ENV_SOCKET, &socket) };
        unsafe { std::env::set_var(attn_session_monitor::ENV_SUBMIT_DELAY, "0s") };
        let accepting = std::thread::spawn(move || {
            let mut stream = BufReader::new(listener.accept().unwrap().0);
            let mut ready = String::new();
            stream.read_line(&mut ready).unwrap();
            writeln!(stream.get_mut(), "stepped []").unwrap();
            stream
        });
        clock::process();
        Hub(Mutex::new((accepting.join().unwrap(), false)))
    }

    /// Runs a command to its end, and says whether the clock is idle after it.
    pub fn command(&self, command: &str, ended: &str) -> bool {
        let mut hub = self.0.lock();
        writeln!(hub.0.get_mut(), "{command}").unwrap();
        loop {
            let mut line = String::new();
            assert!(hub.0.read_line(&mut line).unwrap() > 0, "the clock closed");
            match line.trim_end() {
                "busy" => hub.1 = true,
                "idle" => hub.1 = false,
                line if line.starts_with(ended) => return !hub.1,
                _ => {}
            }
        }
    }

    pub fn idle(&self) -> bool {
        self.command("fire nothing", "fired nothing")
    }
}
