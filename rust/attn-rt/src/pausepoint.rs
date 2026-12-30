#![expect(
    clippy::disallowed_types,
    reason = "test pausepoint hook connects over a blocking unix socket"
)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::OnceLock;

use parking_lot::Mutex;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

pub const ENV_POINTS: &str = "ATTN_PAUSE_AT";
pub const ENV_SOCKET: &str = "ATTN_PAUSE_SOCK";
const RELEASE: &str = "go";
const FAILED: &str = "failed";
const EVERY: &str = "*";

struct Armed {
    socket: String,
    points: Mutex<HashMap<String, bool>>,
    asked: bool,
}

static LOAD: OnceLock<Option<Armed>> = OnceLock::new();

fn load() -> Option<&'static Armed> {
    LOAD.get_or_init(|| {
        let names = std::env::var(ENV_POINTS).unwrap_or_default();
        let socket = std::env::var(ENV_SOCKET).unwrap_or_default();
        if names.is_empty() || socket.is_empty() {
            return None;
        }
        let mut armed = Armed {
            socket,
            points: Mutex::new(HashMap::new()),
            asked: false,
        };
        for name in names.split(',').map(str::trim) {
            if name == EVERY {
                armed.asked = true;
            } else if !name.is_empty() {
                let trimmed = name.strip_suffix(EVERY).unwrap_or(name);
                armed
                    .points
                    .get_mut()
                    .insert(trimmed.to_string(), trimmed != name);
            }
        }
        Some(armed)
    })
    .as_ref()
}

impl Armed {
    fn reaches(&self, name: &str) -> bool {
        let mut points = self.points.lock();
        let every = points.get(name).copied();
        if every == Some(false) {
            points.remove(name);
        }
        every.is_some() || self.asked
    }
}

fn announcement(name: &str, failed: Option<&str>) -> String {
    let pid = std::process::id();
    match failed {
        Some(failed) => format!("{name} {pid} {FAILED} {}\n", crate::golang::quote(failed)),
        None => format!("{name} {pid}\n"),
    }
}

pub async fn at(name: &str) {
    reach(name, None).await;
}

pub async fn done(name: &str, failed: Option<&str>) {
    reach(name, failed).await;
}

async fn reach(name: &str, failed: Option<&str>) {
    let Some(armed) = load() else { return };
    if !armed.reaches(name) {
        return;
    }
    let Ok(mut conn) = tokio::net::UnixStream::connect(&armed.socket).await else {
        return;
    };
    if conn
        .write_all(announcement(name, failed).as_bytes())
        .await
        .is_err()
        || failed.is_some()
    {
        return;
    }
    let mut lines = tokio::io::BufReader::new(conn).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if line.trim() == RELEASE {
            return;
        }
    }
}

/// For code that runs on a thread of its own, such as a database closure. On a runtime worker it would stall other tasks.
pub fn at_blocking(name: &str) {
    let Some(armed) = load() else { return };
    if !armed.reaches(name) {
        return;
    }
    let Ok(mut conn) = UnixStream::connect(&armed.socket) else {
        return;
    };
    if conn.write_all(announcement(name, None).as_bytes()).is_err() {
        return;
    }
    for line in BufReader::new(conn).lines() {
        match line {
            Ok(line) if line.trim() != RELEASE => {}
            _ => return,
        }
    }
}
