//! A daemon is killed while a chat waits to go to another harness, so its program still runs when that harness takes the
//! chat, in a launch that has run out of time.

use serde_json::json;

use super::{STUCK, Stage};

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
    stage.spawn().await;
    let launch =
        json!({"do": "launch", "harness": "opencode", "reason": "start", "out_of_time": true});
    stage.tell(launch).await;
    while stage.programs[0].alive {
        next(stage, "the program that was left still runs").await;
    }
}

async fn next(stage: &mut Stage, else_says: &str) {
    let event = tokio::time::timeout(STUCK, stage.events.recv()).await;
    let event = event.unwrap_or_else(|_| panic!("{else_says}: {:?}", stage.log));
    stage.take(event.unwrap()).await;
}
