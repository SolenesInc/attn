//! A daemon is killed while a chat waits to go to another harness, so its program still runs when that harness takes the
//! chat, in a launch that has run out of time.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use attn_ptyhost::harnesshost::{Host, Watch, journal_path};
use attn_rt::CancelCtx;
use rusqlite::Connection;
use serde_json::json;

use super::{STUCK, Stage};

/// The program that was left, as its harness host has it.
struct Left {
    host: Arc<Host>,
    agent: String,
    watch: Watch,
    journal: File,
}

impl Left {
    async fn of(stage: &Stage) -> Left {
        let db = Connection::open(format!("{}/chatlog.db", stage.root)).unwrap();
        let mark: String = db
            .query_row("SELECT journal_host FROM chat", [], |row| row.get(0))
            .unwrap();
        let (incarnation, agent) = mark.split_once('/').unwrap();
        let host = stage.hosts().find(incarnation).await.unwrap();
        let watch = host.watch(&CancelCtx::background(), agent).await.unwrap();
        let journal = File::open(journal_path(&host.agent_dir(agent))).unwrap();
        Left {
            host,
            agent: agent.into(),
            watch,
            journal,
        }
    }

    /// Waits until the host has written the program's end, its last line, and the folder is gone.
    async fn folder_goes(mut self) {
        let folder = self.host.agent_dir(&self.agent);
        let mut said = String::new();
        loop {
            self.journal.read_to_string(&mut said).unwrap();
            if said.contains("\nx ") && !Path::new(&folder).exists() {
                return;
            }
            tokio::select! {
                () = self.watch.lost() => panic!("the harness host went away before the folder did"),
                woken = tokio::time::timeout(STUCK, self.watch.woken()) => {
                    woken.unwrap_or_else(|_| panic!("the folder of the program that ended is still there: {said}"));
                }
            }
        }
    }
}

pub async fn play(stage: &mut Stage) {
    stage.again(None).await;
    let harness = stage.harness.clone();
    stage
        .tell(
            json!({"do": "deliver", "harness": harness, "input": "input-1", "text": "Say hello."}),
        )
        .await;
    while !stage.runs() {
        next(stage, "the program never started").await;
    }
    let to = json!({"harness": "opencode"});
    stage
        .tell(json!({"do": "leave", "harness": harness, "to": to}))
        .await;
    let (mut daemon, _) = stage.daemon.take().unwrap();
    daemon.kill().await.unwrap();
    while !stage.gone {
        next(stage, "the daemon never ended").await;
    }
    assert!(stage.runs(), "the program ended before its chat was taken");
    let left = Left::of(stage).await;
    stage.spawn().await;
    let launch =
        json!({"do": "launch", "harness": "opencode", "reason": "start", "out_of_time": true});
    stage.tell(launch).await;
    while stage.programs[0].alive {
        next(stage, "the program that was left still runs").await;
    }
    left.folder_goes().await;
}

async fn next(stage: &mut Stage, else_says: &str) {
    let event = tokio::time::timeout(STUCK, stage.events.recv()).await;
    let event = event.unwrap_or_else(|_| panic!("{else_says}: {:?}", stage.log));
    stage.take(event.unwrap()).await;
}
