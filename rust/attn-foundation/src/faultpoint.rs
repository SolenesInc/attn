//! Faults that a test turns on and off in a running daemon.

#![expect(
    clippy::disallowed_types,
    reason = "test fault injection hook uses a dedicated blocking socket"
)]

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Mutex, OnceLock, PoisonError};

use attn_rt::golang::text::os_error;

pub const ENV_SOCKET: &str = "ATTN_FAULT_SOCK";

pub const DATABASE_COMMITS: &str = "database-commits";
pub const NOTEBOOK_ENGINE_CLOCK: &str = "notebook-engine-clock";
pub const SESSION_DIRECTORY_READS: &str = "session-directory-reads";

const NAMES: [&str; 3] = [
    DATABASE_COMMITS,
    NOTEBOOK_ENGINE_CLOCK,
    SESSION_DIRECTORY_READS,
];

static PROCESS: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();

/// Dials the socket that ENV_SOCKET names and takes the variable out of the environment, so no child inherits it.
///
/// # Safety
/// It changes the environment, so no other thread may be running yet.
pub unsafe fn connect() -> Result<(), String> {
    let socket = crate::config::env(ENV_SOCKET);
    if socket.is_empty() {
        return Ok(());
    }
    unsafe { std::env::remove_var(ENV_SOCKET) };
    let conn = UnixStream::connect(&socket).map_err(|err| {
        let why = os_error(&err);
        format!("faultpoint connect {socket}: dial unix {socket}: connect: {why}")
    })?;
    let set = PROCESS.get_or_init(Mutex::default);
    let serving = std::thread::Builder::new().name("faultpoint".into());
    #[expect(
        clippy::disallowed_methods,
        reason = "test fault injection hook uses a dedicated thread"
    )]
    let started = serving.spawn(move || serve(&conn, set));
    started.map(drop).map_err(|err| err.to_string())
}

pub fn on(name: &str) -> bool {
    let set = PROCESS.get();
    set.is_some_and(|set| {
        set.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(name)
    })
}

fn serve(conn: &UnixStream, set: &Mutex<HashSet<&'static str>>) {
    let mut answers = conn;
    for line in BufReader::new(conn).lines().map_while(Result::ok) {
        let (command, name) = line.split_once(' ').unwrap_or((&line, ""));
        let known = NAMES.into_iter().find(|known| *known == name);
        let answer = match (command, known) {
            ("set" | "clear", Some(name)) => {
                let mut set = set.lock().unwrap_or_else(PoisonError::into_inner);
                if command == "set" {
                    set.insert(name);
                } else {
                    set.remove(name);
                }
                writeln!(answers, "{line}")
            }
            _ => writeln!(answers, "unknown {line}"),
        };
        if answer.is_err() {
            return;
        }
    }
}
