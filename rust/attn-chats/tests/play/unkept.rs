//! The chat log refuses to keep that a program started, so the chat ends the program that nothing can find again.

use attn_rt::CancelCtx;
use serde_json::json;

use super::{STUCK, Stage, daemon};

pub async fn play(stage: &mut Stage) {
    stage.again(None).await;
    stage.on_store(
        "CREATE TRIGGER refuses BEFORE INSERT ON chat WHEN NEW.journal_host != ''
         BEGIN SELECT RAISE(ABORT, 'the disk is full'); END",
        r#"CREATE TRIGGER refuses BEFORE INSERT ON document_contents
         WHEN NEW.content GLOB '*"host":"?*' OR NEW.content GLOB '*"host"[]]*'
         BEGIN SELECT RAISE(ABORT, 'the disk is full'); END"#,
    );
    let harness = stage.harness.clone();
    let deliver =
        json!({"do": "deliver", "harness": harness, "input": "input-1", "text": "Say hello."});
    stage.tell(deliver).await;

    let root = format!("{}/data/harness-hosts/{}", stage.root, daemon::INSTANCE);
    let mut hosts = std::fs::read_dir(format!("{root}/hosts")).unwrap();
    let host = hosts.next().expect("no program was started").unwrap();
    let host = host
        .path()
        .file_stem()
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let host = stage.hosts().find(&host).await.unwrap();
    for left in std::fs::read_dir(format!("{root}/agents")).unwrap() {
        let folder = left.unwrap().path();
        let agent = folder.file_name().unwrap().to_str().unwrap();
        let watch = host.watch(&CancelCtx::background(), agent).await.unwrap();
        while folder.exists() {
            tokio::time::timeout(STUCK, watch.woken())
                .await
                .expect("the folder of the program that nothing can find is still there");
        }
    }
}
