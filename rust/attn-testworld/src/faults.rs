use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;

use crate::door::{Door, send_line};
use crate::watched::{HANG_GUARD, Watched};

/// The test's end of the fault socket, which each run of the daemon dials once, as it starts.
pub struct Faults {
    daemon: Arc<Watched<Option<UnixStream>>>,
    _door: Door,
}

/// A named failure that is in force in the running daemon until it is lifted. A restarted daemon starts without it.
#[must_use = "the fault stays in force until it is lifted"]
pub struct Fault {
    name: String,
    daemon: Arc<Watched<Option<UnixStream>>>,
}

impl Faults {
    pub fn listen(socket: &Path) -> Faults {
        let daemon = Arc::new(Watched::<Option<UnixStream>>::default());
        let dialed = daemon.clone();
        Faults {
            daemon,
            _door: Door::open(socket, move |conn| {
                dialed.change(|daemon| *daemon = Some(conn));
            }),
        }
    }

    pub fn end_run(&self) {
        self.daemon.change(Option::take);
    }

    pub fn put_in_force(&self, name: &str) -> Fault {
        let conn = self.daemon.wait(
            |_| "the daemon on the fault socket".into(),
            |daemon| daemon.as_ref()?.try_clone().ok(),
        );
        ask(&conn, &format!("set {name}"));
        Fault {
            name: name.into(),
            daemon: self.daemon.clone(),
        }
    }
}

impl Fault {
    pub fn lift(self) {
        let conn = (self.daemon).change(|daemon| daemon.as_ref()?.try_clone().ok());
        if let Some(conn) = conn {
            ask(&conn, &format!("clear {}", self.name));
        }
    }
}

fn ask(conn: &UnixStream, request: &str) {
    conn.set_read_timeout(Some(HANG_GUARD)).unwrap();
    send_line(conn, request).unwrap();
    let mut answer = String::new();
    BufReader::new(conn).read_line(&mut answer).unwrap();
    assert_eq!(answer.trim_end(), request, "the daemon's fault socket");
}
