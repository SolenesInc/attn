//! The chat of an attnx whose loop fails at the same place each time. The chat gives the agent up, and the next message
//! starts one or takes the same one up again.

use std::fs::OpenOptions;
use std::io::Write;
use std::time::Duration;

use attn_harness::harness::CHAT_RETRY_TIMER;
use attn_ptyhost::harnesshost::journal_path;
use rusqlite::Connection;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

use super::attnx::{Attnx, offers};
use super::{STUCK, Stage};

/// One less than the restart limit, which counts the first cut-off too.
const RETRIES: usize = 4;

struct Play<'a> {
    stage: &'a mut Stage,
    attnx: Attnx,
    inputs: usize,
}

impl Play<'_> {
    /// A chat in the middle of a run, with a message that waits for the end of it.
    async fn begun(stage: &mut Stage) -> Play<'_> {
        stage.change_world(&json!({
            "secrets": {"attnx.openai_key": "sk-openai", "attnx.anthropic_key": "sk-anthropic"},
            "binaries": {
                "models --all": {"output": offers().to_string()},
                "account": {"output": r#"{"chatgpt":null}"#},
            },
        }));
        stage.again(None).await;
        let launch = json!({"do": "launch", "harness": "attnx", "reason": "start", "model": "openai/gpt-6.1-terra"});
        stage.tell(launch).await;
        let mut play = Play {
            stage,
            attnx: Attnx::default(),
            inputs: 0,
        };
        play.deliver(false).await;
        play.until("the run never began", |play| play.rows("user") == 1)
            .await;
        play.deliver(true).await;
        play
    }

    async fn deliver(&mut self, after_turn: bool) {
        self.inputs += 1;
        let input = format!("input-{}", self.inputs);
        let deliver = json!({"do": "deliver", "harness": "attnx", "input": input, "text": "go on", "afterTurn": after_turn});
        self.stage.tell(deliver).await;
    }

    async fn until(&mut self, else_says: &str, is_there: impl Fn(&Play) -> bool) {
        loop {
            for line in self.stage.new_reads() {
                assert!(self.attnx.hears(&line), "attnx ended at {line}");
            }
            self.flush().await;
            if is_there(self) {
                return;
            }
            let event = tokio::time::timeout(STUCK, self.stage.events.recv()).await;
            let event = event.unwrap_or_else(|_| panic!("{else_says}: {:?}", self.stage.log));
            self.stage.take(event.unwrap()).await;
        }
    }

    async fn flush(&mut self) {
        let lines = self.attnx.said_since();
        if lines.is_empty() {
            return;
        }
        let said = format!("{}\n", json!({"write": lines}));
        let program = self.stage.running().expect("no attnx runs");
        program.says.write_all(said.as_bytes()).await.unwrap();
    }

    fn db(&self) -> Connection {
        let db = Connection::open(format!("{}/chatlog.db", self.stage.root)).unwrap();
        db.busy_timeout(STUCK).unwrap();
        db
    }

    async fn journal(&mut self) -> String {
        let mark: String = (self.db())
            .query_row("SELECT journal_host FROM chat", [], |row| row.get(0))
            .unwrap();
        let (host, agent) = mark.split_once('/').unwrap();
        let host = self.stage.hosts().find(host).await.unwrap();
        journal_path(&host.agent_dir(agent))
    }

    async fn is_told_that_the_run_failed(&mut self, why: &str) {
        self.until("the run was never reported as failed", |play| {
            let mut said = play.stage.step.said.iter();
            said.any(|said| said.contains("\"turn\"") && said.contains(why))
        })
        .await;
    }

    fn rows(&self, kind: &str) -> i64 {
        let count = "SELECT count(*) FROM entry WHERE kind = ?";
        self.db()
            .query_row(count, [kind], |row| row.get(0))
            .unwrap()
    }

    fn last_end(&self) -> Value {
        let newest =
            "SELECT CAST(data AS TEXT) FROM entry WHERE kind = 'end' ORDER BY seq DESC LIMIT 1";
        let end: String = self.db().query_row(newest, [], |row| row.get(0)).unwrap();
        serde_json::from_str(&end).unwrap()
    }

    fn stored(&self) -> i64 {
        let count = "SELECT count(*) FROM input WHERE state = 'stored'";
        self.db().query_row(count, [], |row| row.get(0)).unwrap()
    }

    fn cut_offs(&self) -> usize {
        let is_cut_off = |line: &&String| line.contains(": agent ");
        self.stage.log.iter().filter(is_cut_off).count()
    }

    async fn retries(&mut self) {
        for nth in 1..=RETRIES {
            self.until("the chat never waits to try again", |play| {
                play.stage.awaits_retry() && play.cut_offs() == nth
            })
            .await;
            self.stage.pass(Duration::from_secs(1)).await;
        }
    }

    async fn rests(&mut self) {
        let cut_offs = self.cut_offs();
        self.stage.pass(Duration::from_mins(1)).await;
        self.stage.tell(json!({"do": "at"})).await;
        assert_eq!(self.cut_offs(), cut_offs, "the chat tried again by itself");
        assert_eq!(self.stage.started(), 1, "the chat started another attnx");
        let armed = self.stage.armed.values();
        let armed: Vec<&String> = armed
            .filter(|timer| timer.starts_with(CHAT_RETRY_TIMER))
            .collect();
        assert!(armed.is_empty(), "the chat waits to try again: {armed:?}");
    }

    async fn ends_as_failed(&mut self, why: &str) {
        self.retries().await;
        self.until("the run never ended", |play| {
            play.rows("end") == 1 && play.stage.ends == 0 && !play.stage.runs()
        })
        .await;
        let end = self.last_end();
        assert_eq!(end["outcome"], "failed", "{end}");
        let message = end["message"].as_str().unwrap();
        assert!(message.contains(why), "{message:?} does not say {why:?}");
        assert_eq!(
            self.stored(),
            1,
            "the message that waited is not there any more"
        );
        self.rests().await;
        self.deliver(false).await;
        self.goes_on_with_the_messages_that_waited().await;
    }

    async fn goes_on_with_the_messages_that_waited(&mut self) {
        self.until("the next message started no attnx", |play| {
            play.stage.started() == 2 && play.stage.programs[1].seen > 0
        })
        .await;
        self.until("a stored message never went to attnx", |play| {
            let reads = play.stage.programs[1].reads.concat();
            reads.contains("input-2") && reads.contains("input-3")
        })
        .await;
        let reads = self.stage.programs[1].reads.concat();
        assert!(
            !reads.contains("input-1"),
            "attnx got the failed message again: {reads}"
        );
        assert_eq!(self.rows("end"), 1, "the failed run went on");
    }
}

pub async fn on_a_journal_it_cannot_read(stage: &mut Stage) {
    let mut play = Play::begun(stage).await;
    let journal = OpenOptions::new().append(true).open(play.journal().await);
    journal
        .unwrap()
        .write_all(b"no line of a journal\n")
        .unwrap();
    play.attnx.says_text("on it");
    play.ends_as_failed("bad journal line").await;
}

pub async fn on_a_batch_that_the_log_refuses(stage: &mut Stage) {
    let mut play = Play::begun(stage).await;
    let first = play.attnx.says_text("first");
    play.attnx.says_text("second");
    play.attnx.repeats(&first);
    play.ends_as_failed("contradicts the log").await;
}

pub async fn on_a_log_that_cannot_be_written(stage: &mut Stage) {
    let mut play = Play::begun(stage).await;
    let fails = "CREATE TRIGGER fails BEFORE UPDATE ON chat BEGIN SELECT abs(-9223372036854775807 - 1); END";
    play.db().execute_batch(fails).unwrap();
    play.attnx.says_text("on it");
    play.is_told_that_the_run_failed("integer overflow").await;
    assert_eq!(play.cut_offs(), 1);
    play.rests().await;
    assert!(play.stage.runs(), "the attnx that the chat let go ended");
    assert_eq!((play.rows("assistant"), play.rows("end")), (0, 0));
    play.db().execute_batch("DROP TRIGGER fails").unwrap();
    play.deliver(true).await;
    play.until("the next message did not take the attnx up again", |play| {
        play.rows("assistant") == 1
    })
    .await;
    assert_eq!(play.stage.started(), 1, "the chat got a second attnx");
    assert_eq!(play.stored(), 2);
}

pub async fn on_an_agent_it_cannot_see_the_end_of(stage: &mut Stage) {
    let mut play = Play::begun(stage).await;
    let journal = play.journal().await;
    let mut written = OpenOptions::new().append(true).open(&journal).unwrap();
    written.write_all(b"no line of a journal\n").unwrap();
    let kept = format!("{journal}.kept");
    std::fs::rename(&journal, &kept).unwrap();
    std::fs::create_dir(&journal).unwrap();
    std::fs::write(format!("{journal}/entry"), "").unwrap();
    play.attnx.says_text("on it");
    play.retries().await;
    play.is_told_that_the_run_failed("Is a directory").await;
    assert_eq!(
        play.rows("end"),
        0,
        "the log ended the run of an attnx that can run still"
    );
    std::fs::remove_dir_all(&journal).unwrap();
    std::fs::rename(&kept, &journal).unwrap();
    play.deliver(false).await;
    play.goes_on_with_the_messages_that_waited().await;
}
