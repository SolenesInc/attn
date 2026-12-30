//! What waits while the disk takes in the log of a chat, and that the log begins again after it.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex as StdMutex};
use std::time::Duration;

use attn_harness::Error;
use attn_harness::chatlog::{
    Add, AgentWork, Assistant, Batch, Change, Chat, Data, Log, Mark, Next, SESSION_CHECKPOINTED,
    TaskStep, User,
};
use attn_rt::bus::Logf;
use attn_rt::files::here;
use attn_rt::pausepoint;
use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use rusqlite::Connection;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Mutex, MutexGuard};

const JOURNAL: &str = "host/agent";

/// Only what waits for the held checkpoint takes this long.
const STUCK: Duration = Duration::from_secs(20);

/// A chat's log goes to the disk once it has 1,000 pages, each with a header of 24 bytes.
const LOG_THAT_IS_DUE: u64 = 1000 * (4096 + 24);

static PAUSES: LazyLock<(TempDir, Mutex<()>)> = LazyLock::new(|| {
    let folder = tempfile::tempdir().unwrap();
    unsafe {
        std::env::set_var(pausepoint::ENV_POINTS, format!("{SESSION_CHECKPOINTED}*"));
        std::env::set_var(pausepoint::ENV_SOCKET, folder.path().join("pause.sock"));
    }
    (folder, Mutex::default())
});

/// Holds each checkpoint of the process once it has moved its pages, for one test at a time.
struct Checkpoints(
    UnixListener,
    #[expect(dead_code, reason = "field held for drop side effects in test")]
    MutexGuard<'static, ()>,
);

impl Checkpoints {
    async fn held() -> Checkpoints {
        let (folder, one_test) = &*PAUSES;
        let one_test = one_test.lock().await;
        let socket = folder.path().join("pause.sock");
        let _ = fs::remove_file(&socket);
        Checkpoints(UnixListener::bind(socket).unwrap(), one_test)
    }

    async fn next(&self) -> Held {
        let (paused, _) = self.0.accept().await.unwrap();
        let mut paused = BufReader::new(paused);
        paused.read_line(&mut String::new()).await.unwrap();
        Held(paused)
    }
}

struct Held(BufReader<UnixStream>);

impl Held {
    async fn goes_on(mut self) {
        self.0.write_all(b"go\n").await.unwrap();
    }
}

fn at(offset: i64) -> Mark {
    Mark {
        host: JOURNAL.into(),
        offset,
    }
}

/// Stores a line each time it is asked to read on.
#[derive(Default)]
struct Agent(AtomicBool);

impl AgentWork for Agent {
    fn drain(self: Arc<Self>, step: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async move {
            if !self.0.fetch_xor(true, Ordering::Relaxed) {
                let to = step.from.offset + 10;
                let line = Change::Append {
                    id: "answer".into(),
                    text: "line ".into(),
                };
                let line = Batch {
                    entries: vec![line],
                    journal: Some(at(to)),
                    ..Batch::default()
                };
                step.commit(line, Next::GoOn(to)).await?;
            }
            Ok(())
        })
    }

    fn start(self: Arc<Self>, _: String, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing starts an agent") })
    }

    fn stop(self: Arc<Self>, _: String) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }

    fn go_back(self: Arc<Self>, _: String, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing goes back") })
    }

    fn switch(self: Arc<Self>, _: String, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing switches") })
    }
}

fn asks(id: &str) -> Batch {
    let asks = Add {
        id: id.into(),
        data: Data::User(User::default()),
    };
    Batch {
        entries: vec![Change::Add(asks)],
        ..Batch::default()
    }
}

struct Answering {
    log: Log,
    chat: Chat,
    agent: Arc<Agent>,
    wal: PathBuf,
    _folder: TempDir,
}

impl Answering {
    async fn new() -> Answering {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path().to_str().unwrap();
        let log = here(|fs| Log::open(fs, dir, Arc::new(|_| {}))).unwrap();
        let chat = log.chat("c");
        let mut began = asks("user");
        began.entries.push(Change::Add(Add {
            id: "answer".into(),
            data: Data::Assistant(Assistant::default()),
        }));
        began.journal = Some(at(0));
        chat.commit(began).await.unwrap();
        Answering {
            log,
            chat,
            agent: Arc::default(),
            wal: folder.path().join("chat-sessions/c.db-wal"),
            _folder: folder,
        }
    }

    async fn line(&self) {
        self.chat.drain(at(0), self.agent.clone()).await.unwrap();
    }

    async fn lines_until_the_log_has(&self, bytes: u64) {
        while self.wal_size() < bytes {
            self.line().await;
        }
    }

    /// A checkpoint that left some of the log, as when lines come in while it runs: another reader still needs the older half.
    async fn overtaken(&self, checkpoints: &Checkpoints) -> Held {
        self.lines_until_the_log_has(LOG_THAT_IS_DUE / 2).await;
        let reader = Connection::open(self.wal.with_file_name("c.db")).unwrap();
        let reads = "BEGIN; SELECT count(*) FROM sqlite_schema";
        reader.execute_batch(reads).unwrap();
        self.lines_until_the_log_has(LOG_THAT_IS_DUE).await;
        checkpoints.next().await
    }

    async fn lines_until_the_next(&self, checkpoints: &Checkpoints) -> Held {
        let lines = async {
            loop {
                self.line().await;
            }
        };
        tokio::select! {
            held = checkpoints.next() => held,
            () = lines => unreachable!(),
        }
    }

    /// The checkpoint that moves what the one before it left.
    async fn moves_the_rest(&self, checkpoints: &Checkpoints) -> Held {
        self.overtaken(checkpoints).await.goes_on().await;
        self.lines_until_the_next(checkpoints).await
    }

    fn wal_size(&self) -> u64 {
        fs::metadata(&self.wal).unwrap().len()
    }
}

async fn answers<T>(what: &str, asked: impl Future<Output = Result<T, Error>>) {
    let answered = tokio::time::timeout(STUCK, asked).await;
    let answered = answered.unwrap_or_else(|_| panic!("{what} waits for the disk"));
    answered.unwrap();
}

#[tokio::test]
async fn nothing_but_the_lines_of_a_chat_waits_while_the_disk_takes_in_its_log() {
    let checkpoints = Checkpoints::held().await;
    let answering = Answering::new().await;
    let held = answering.moves_the_rest(&checkpoints).await;
    let Answering {
        log, chat, agent, ..
    } = &answering;
    answers("a message", chat.commit(asks("next"))).await;
    answers("another chat", log.chat("d").commit(asks("other"))).await;
    answers("a stop", chat.stop(JOURNAL, agent.clone())).await;
    held.goes_on().await;
}

#[tokio::test]
async fn a_message_after_a_checkpoint_that_lines_overtook_does_not_wait_for_the_disk() {
    let checkpoints = Checkpoints::held().await;
    let answering = Answering::new().await;
    answering.overtaken(&checkpoints).await.goes_on().await;
    for nth in 0..50 {
        let asks = asks(&format!("next {nth}"));
        answers("a message", answering.chat.commit(asks)).await;
    }
}

#[tokio::test]
async fn the_log_of_a_chat_begins_again_after_lines_overtook_its_checkpoint() {
    let checkpoints = Checkpoints::held().await;
    let answering = Answering::new().await;
    let second = answering.moves_the_rest(&checkpoints).await;
    second.goes_on().await;
    answering.line().await;
    let size = answering.wal_size();
    for _ in 0..40 {
        answering.line().await;
    }
    let third = checkpoints.next().now_or_never();
    assert!(third.is_none(), "a line began another checkpoint");
    assert_eq!(answering.wal_size(), size, "the log did not begin again");
}

#[tokio::test]
async fn reading_a_chat_that_wrote_much_asks_nothing_of_the_disk() {
    let checkpoints = Checkpoints::held().await;
    let folder = tempfile::tempdir().unwrap();
    let said = Arc::new(StdMutex::new(Vec::new()));
    let says = said.clone();
    let logf: Logf = Arc::new(move |line| says.lock().unwrap().push(line));
    let log = here(|fs| Log::open(fs, folder.path().to_str().unwrap(), logf)).unwrap();
    let chat = log.chat("c");
    chat.commit(asks("first")).await.unwrap();
    let file = folder.path().join("chat-sessions/c.db");
    let keeps_the_log = Connection::open(&file).unwrap();
    let reads = "BEGIN; SELECT count(*) FROM sqlite_schema";
    keeps_the_log.execute_batch(reads).unwrap();
    let much = Assistant {
        text: "more ".repeat(5 << 20),
        ..Assistant::default()
    };
    let much = Add {
        id: "answer".into(),
        data: Data::Assistant(much),
    };
    let much = Batch {
        entries: vec![Change::Add(much)],
        ..Batch::default()
    };
    chat.commit(much).await.unwrap();
    checkpoints.next().await.goes_on().await;

    fs::rename(&file, folder.path().join("moved.db")).unwrap();
    fs::create_dir(&file).unwrap();
    for _ in 0..200 {
        chat.head().await.unwrap();
    }
    log.close().await;
    let said = said.lock().unwrap();
    assert!(said.is_empty(), "a read wrote to the file: {said:?}");
}
