#![expect(
    dead_code,
    reason = "shared test world includes helpers used only by some integration tests"
)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use attn_rt::{Clock, Database, clock, files};
use parking_lot::Mutex;
use tempfile::TempDir;
use tokio::sync::mpsc;

const SCHEMA_IMAGE: &[u8] = include_bytes!("../../../../internal/store/schema.sqlite.gz");
pub const READERS: usize = 2;
/// Healthy waits take milliseconds. No test needs it to pass: it turns a wait for nothing into a failure that says so.
const STUCK: Duration = Duration::from_secs(20);

/// A data folder that outlives the processes a test opens on it.
pub struct World {
    dir: TempDir,
}

impl World {
    pub fn new() -> World {
        let world = World {
            dir: tempfile::tempdir().unwrap(),
        };
        let mut image = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(SCHEMA_IMAGE), &mut image)
            .unwrap();
        files::here(|fs| fs.write(world.path(), image, 0o600)).unwrap();
        world
    }

    fn path(&self) -> PathBuf {
        self.dir.path().join("home.db")
    }

    pub fn open(&self) -> Arc<Database> {
        Arc::new(
            files::here(|fs| Database::open(fs, &self.path(), READERS, |_| Ok(false))).unwrap(),
        )
    }
}

/// The clock of every test of this file. It moves only when a test tells it to, so no poll or retry hides a missing wake.
pub fn still_clock() -> Clock {
    hub();
    clock::process()
}

/// Ends the wait of every timer of the name.
pub fn fire(timer: &str) {
    writeln!(&mut hub().stream.try_clone().unwrap(), "fire {timer}").unwrap();
}

/// Waits until every consumer woken so far has drained. Tests that run beside this one share the clock, so it waits for
/// a moment when theirs have too.
pub async fn settled() {
    static ASKED: AtomicU64 = AtomicU64::new(0);
    let asked = format!("settling-{}", ASKED.fetch_add(1, Ordering::Relaxed));
    let (tell, mut lines) = mpsc::unbounded_channel();
    hub().listening.lock().push(tell);
    let held = clock::process().hold();
    clock::process().receipt(&asked);
    drop(held);
    let settling = async {
        while lines.recv().await.unwrap() != format!("receipt {asked}") {}
        while lines.recv().await.unwrap() != "idle" {}
    };
    soon("every woken consumer to drain", settling).await;
}

struct Hub {
    stream: UnixStream,
    listening: Arc<Mutex<Vec<mpsc::UnboundedSender<String>>>>,
}

fn hub() -> &'static Hub {
    static HUB: OnceLock<Hub> = OnceLock::new();
    HUB.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("clock.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        unsafe { std::env::set_var(clock::ENV_SOCKET, &socket) };
        let listening = Arc::new(Mutex::new(Vec::<mpsc::UnboundedSender<String>>::new()));
        let telling = listening.clone();
        let accepting = std::thread::spawn(move || {
            let mut hub = listener.accept().unwrap().0;
            let mut lines = BufReader::new(hub.try_clone().unwrap()).lines();
            lines.next().unwrap().unwrap();
            writeln!(hub, "stepped []").unwrap();
            std::thread::spawn(move || {
                for line in lines {
                    let line = line.unwrap();
                    telling
                        .lock()
                        .retain(|listener| listener.send(line.clone()).is_ok());
                }
            });
            hub
        });
        clock::process();
        Hub {
            stream: accepting.join().unwrap(),
            listening,
        }
    })
}

pub fn thread_name() -> String {
    std::thread::current().name().unwrap_or_default().into()
}

pub async fn soon<T>(what: &str, wait: impl Future<Output = T>) -> T {
    tokio::time::timeout(STUCK, wait)
        .await
        .unwrap_or_else(|_| panic!("waited {STUCK:?} for {what}"))
}
