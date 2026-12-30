//! That each task of a chat is done by the harness that asked for it.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::sync::Arc;

use attn_harness::Error;
use attn_harness::chatlog::{
    Add, AgentWork, Assistant, Batch, Change, Data, Log, Mark, Next, TASK_ASKED, TaskStep,
};
use attn_rt::files::here;
use attn_rt::pausepoint;
use futures_util::future::BoxFuture;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Semaphore;

fn at(offset: i64) -> Mark {
    Mark {
        host: "host/agent".into(),
        offset,
    }
}

/// A step that says that it began and ends when the test lets it.
struct Gate {
    began: Semaphore,
    ends: Semaphore,
}

impl Gate {
    fn new() -> Arc<Gate> {
        Arc::new(Gate {
            began: Semaphore::new(0),
            ends: Semaphore::new(0),
        })
    }

    async fn passes(&self) {
        self.began.add_permits(1);
        self.ends.acquire().await.unwrap().forget();
    }

    async fn has_begun(&self) {
        self.began.acquire().await.unwrap().forget();
    }

    fn ends(&self) {
        self.ends.add_permits(1);
    }
}

/// The harness that the chat leaves. It only switches.
struct Leaves(Arc<Gate>);

/// The harness that the chat goes to. It only reads what its agent wrote.
struct Reads(Arc<Gate>);

impl AgentWork for Leaves {
    fn drain(self: Arc<Self>, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { Err("the harness that the chat left read the other's agent".into()) })
    }

    fn start(self: Arc<Self>, _: String, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing starts an agent") })
    }

    fn stop(self: Arc<Self>, _: String) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing stops an agent") })
    }

    fn go_back(self: Arc<Self>, _: String, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing goes back") })
    }

    fn switch(self: Arc<Self>, _: String, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async move {
            self.0.passes().await;
            Ok(())
        })
    }
}

impl AgentWork for Reads {
    fn drain(self: Arc<Self>, step: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async move {
            self.0.passes().await;
            if step.from.offset == 0 {
                let line = Batch {
                    entries: vec![Change::Append {
                        id: "answer".into(),
                        text: "line".into(),
                    }],
                    journal: Some(at(10)),
                    ..Batch::default()
                };
                step.commit(line, Next::GoOn(10)).await?;
            }
            Ok(())
        })
    }

    fn start(self: Arc<Self>, _: String, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing starts an agent") })
    }

    fn stop(self: Arc<Self>, _: String) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing stops an agent") })
    }

    fn go_back(self: Arc<Self>, _: String, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing goes back") })
    }

    fn switch(self: Arc<Self>, _: String, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("the chat is there") })
    }
}

async fn paused(points: &UnixListener) -> BufReader<UnixStream> {
    let (paused, _) = points.accept().await.unwrap();
    let mut paused = BufReader::new(paused);
    paused.read_line(&mut String::new()).await.unwrap();
    paused
}

async fn goes_on(mut paused: BufReader<UnixStream>) {
    paused.write_all(b"go\n").await.unwrap();
}

#[tokio::test]
async fn a_harness_reads_its_own_agent_also_when_a_switch_ends_as_it_asks_to() {
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("pause.sock");
    let points = UnixListener::bind(&socket).unwrap();
    unsafe {
        std::env::set_var(pausepoint::ENV_POINTS, format!("{TASK_ASKED}*"));
        std::env::set_var(pausepoint::ENV_SOCKET, socket);
    }
    let log = here(|fs| Log::open(fs, folder.path().to_str().unwrap(), Arc::new(|_| {}))).unwrap();
    let chat = log.chat("c");
    let answer = Add {
        id: "answer".into(),
        data: Data::Assistant(Assistant::default()),
    };
    let began = Batch {
        entries: vec![Change::Add(answer)],
        journal: Some(at(0)),
        ..Batch::default()
    };
    chat.commit(began).await.unwrap();

    let (switching, reading) = (Gate::new(), Gate::new());
    let switch = || {
        let (chat, work) = (log.chat("c"), Arc::new(Leaves(switching.clone())));
        tokio::spawn(async move { chat.switch("codex", "claude", work).await })
    };
    let first = switch();
    goes_on(paused(&points).await).await;
    switching.has_begun().await;

    let (reader, work) = (log.chat("c"), Arc::new(Reads(reading.clone())));
    let read = tokio::spawn(async move { reader.drain(at(0), work).await });
    let asks_to_read = paused(&points).await;
    switching.ends();
    first.await.unwrap().unwrap();

    let second = switch();
    goes_on(asks_to_read).await;
    goes_on(paused(&points).await).await;
    switching.has_begun().await;
    for _ in 0..2 {
        reading.ends();
    }
    read.await.unwrap().unwrap();
    switching.ends();
    second.await.unwrap().unwrap();
}
