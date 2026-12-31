//! The chat of an attnx that attn fails: a step, the storage, the host or the daemon. The run ends as failed or goes on, and
//! the next message starts an attnx or takes the same one up again.

use std::fs::{OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use attn_harness::harness::Turn;
use attn_ptyhost::harnesshost::journal_path;
use rusqlite::Connection;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::task::JoinHandle;

use super::attnx::{Attnx, offers};
use super::daemon::INSTANCE;
use super::{Program, STUCK, Stage, link_kept, recorded};

async fn journal_of(stage: &Stage) -> String {
    let mark: String = (stage.db())
        .query_row("SELECT journal_host FROM chat", [], |row| row.get(0))
        .unwrap();
    let (host, agent) = mark.split_once('/').unwrap();
    let host = stage.hosts().find(host).await.unwrap();
    journal_path(&host.agent_dir(agent))
}

pub fn rows_of(stage: &Stage, kind: &str) -> i64 {
    let count = "SELECT count(*) FROM entry WHERE kind = ?";
    (stage.db())
        .query_row(count, [kind], |row| row.get(0))
        .unwrap()
}

fn cut_offs_of(stage: &Stage) -> usize {
    let is_cut_off = |line: &&String| line.contains(": agent ");
    stage.log.iter().filter(is_cut_off).count()
}

struct Play<'a> {
    stage: &'a mut Stage,
    attnx: Attnx,
    inputs: usize,
}

impl Play<'_> {
    async fn launched(stage: &mut Stage) -> Play<'_> {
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
        Play {
            stage,
            attnx: Attnx::default(),
            inputs: 0,
        }
    }

    /// A chat in the middle of a run, with a message that waits for the end of it.
    async fn begun(stage: &mut Stage) -> Play<'_> {
        let mut play = Play::launched(stage).await;
        play.deliver(false).await;
        play.until("the run never began", |play| play.rows("user") == 1)
            .await;
        play.deliver(true).await;
        play
    }

    /// The same chat at rest: the daemon reads nothing until the attnx writes again.
    async fn begun_and_at_rest(stage: &mut Stage) -> Play<'_> {
        stage.sees_rests = true;
        let mut play = Play::begun(stage).await;
        play.until("the message never waited", |play| {
            play.attnx.works() && play.stored() == 1
        })
        .await;
        let position = play.stage.position();
        assert!(play.stage.rests(position).await, "the daemon ended");
        play
    }

    /// The same, whose journal holds a line that nobody can read.
    async fn begun_on_a_journal_that_breaks(stage: &mut Stage) -> Play<'_> {
        let play = Play::begun_and_at_rest(stage).await;
        let journal = play.journal().await;
        play.breaks_the_journal(&journal);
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
        self.stage.db()
    }

    async fn journal(&self) -> String {
        journal_of(self.stage).await
    }

    async fn is_told_that_the_run_failed(&mut self, why: &str) {
        self.until("the run was never reported as failed", |play| {
            let mut said = play.stage.step.said.iter();
            said.any(|said| said.contains("\"turn\"") && said.contains(why))
        })
        .await;
    }

    async fn is_told_the_failure(&mut self, kind: &str) {
        let kind = format!("\"{kind}\"]");
        self.until("the daemon never heard why the run failed", |play| {
            let mut said = play.stage.step.said.iter();
            said.any(|said| said.starts_with("[\"turn\"") && said.ends_with(&kind))
        })
        .await;
    }

    fn rows(&self, kind: &str) -> i64 {
        rows_of(self.stage, kind)
    }

    fn stored(&self) -> i64 {
        let count = "SELECT count(*) FROM input WHERE state = 'stored'";
        self.db().query_row(count, [], |row| row.get(0)).unwrap()
    }

    fn cut_offs(&self) -> usize {
        cut_offs_of(self.stage)
    }

    async fn rests(&mut self) {
        let cut_offs = self.cut_offs();
        self.stage.pass(Duration::from_mins(1)).await;
        self.stage.tell(json!({"do": "at"})).await;
        assert_eq!(self.cut_offs(), cut_offs, "the chat tried again by itself");
        assert_eq!(self.stage.started(), 1, "the chat started another attnx");
    }

    async fn takes_the_next_message_after(&mut self, why: &str) {
        self.ends_as_failed(why).await;
        are_back(self, &["go on"]).await;
        self.deliver(false).await;
        self.goes_on_with_the_next_message_alone().await;
    }

    async fn continues(&mut self) {
        let go_on = json!({"do": "continue", "harness": "attnx"});
        self.stage.tell(go_on).await;
    }

    async fn ends_as_failed(&mut self, why: &str) {
        self.until("the run never ended", |play| {
            play.rows("end") == 1 && play.stage.ends == 0 && !play.stage.runs()
        })
        .await;
        assert_eq!(self.cut_offs(), 1, "the chat tried again by itself");
        let end = self.stage.newest("end");
        assert_eq!(end["outcome"], "failed", "{end}");
        assert_eq!(end["failure"]["kind"], "attn_failed", "{end}");
        assert_eq!(end["failure"]["model"], "openai/gpt-6.1-terra", "{end}");
        let details = end["failure"]["details"].as_str().unwrap();
        assert!(details.contains(why), "{details:?} does not say {why:?}");
        self.is_told_the_failure("attn_failed").await;
        assert_eq!(
            self.stored(),
            0,
            "the person's message stayed stored instead of coming back"
        );
        self.rests().await;
    }

    async fn goes_on_with_the_next_message_alone(&mut self) {
        self.until("the next message started no attnx", |play| {
            play.stage.started() == 2 && play.stage.programs[1].seen > 0
        })
        .await;
        self.until("the next message never went to attnx", |play| {
            let reads = play.stage.programs[1].reads.concat();
            reads.contains("input-3")
        })
        .await;
        let reads = self.stage.programs[1].reads.concat();
        assert!(
            !reads.contains("input-1"),
            "attnx got the failed message again: {reads}"
        );
        assert!(
            !reads.contains("input-2"),
            "attnx got the returned message without it being sent again: {reads}"
        );
        assert_eq!(self.rows("end"), 1, "the failed run went on");
    }
}

pub async fn next(stage: &mut Stage, else_says: &str) {
    let event = tokio::time::timeout(STUCK, stage.events.recv()).await;
    let event = event.unwrap_or_else(|_| panic!("{else_says}: {:?}", stage.log));
    stage.take(event.unwrap()).await;
}

/// The second agent opens no session, so what the chat ran last is still the first one's model.
pub async fn before_the_agent_of_another_model_opened_its_session(stage: &mut Stage) {
    let harness = stage.harness.clone();
    recorded::play(stage, &recorded::acp("opencode"), None).await;
    stage.exit(0, "").await;
    let (ends, programs, cut_offs) = (rows_of(stage, "end"), stage.started(), cut_offs_of(stage));
    let model = json!({"do": "model", "harness": harness, "model": "opencode/flint-40b-free"});
    stage.tell(model).await;
    let deliver =
        json!({"do": "deliver", "harness": harness, "input": "input-next", "text": "go on"});
    stage.tell(deliver).await;
    while stage.started() == programs {
        next(stage, "the next message started no agent").await;
    }
    let journal = OpenOptions::new()
        .append(true)
        .open(journal_of(stage).await);
    journal
        .unwrap()
        .write_all(b"no line of a journal\n")
        .unwrap();
    let said = format!("{}\n", json!({"write": "{}\n"}));
    let program = stage.running().expect("no agent runs");
    program.says.write_all(said.as_bytes()).await.unwrap();
    while rows_of(stage, "end") == ends || cut_offs_of(stage) == cut_offs {
        next(stage, "the run never ended").await;
    }
    assert_eq!(cut_offs_of(stage), cut_offs + 1);
    let end = stage.newest("end");
    assert_eq!(end["failure"]["kind"], "attn_failed", "{end}");
    assert_eq!(end["failure"]["model"], Value::Null, "{end}");
}

pub async fn on_a_journal_it_cannot_read(stage: &mut Stage) {
    let mut play = Play::begun_on_a_journal_that_breaks(stage).await;
    play.attnx.says_text("on it");
    play.takes_the_next_message_after("bad journal line").await;
}

/// A person continues the chat instead of writing to it, while an attn message waited behind the failure.
pub async fn on_a_journal_it_cannot_read_until_told_to_continue(stage: &mut Stage) {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    play.deliver(false).await;
    play.until("the run never began", |play| play.rows("user") == 1)
        .await;
    sends(
        &mut play,
        "from attn",
        json!({"voice": "attn", "from": {"kind": "session", "name": "Ada"}, "afterTurn": true}),
    )
    .await;
    play.until("the attn message never waited", |play| {
        play.attnx.works() && play.stored() == 1
    })
    .await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    let journal = play.journal().await;
    play.breaks_the_journal(&journal);
    play.attnx.says_text("on it");
    play.until("the run never ended", |play| {
        play.rows("end") == 1 && play.stage.ends == 0 && !play.stage.runs()
    })
    .await;
    play.is_told_the_failure("attn_failed").await;
    assert_eq!(play.stored(), 1, "the attn message should stay stored");
    let goes_on = json!({"do": "continue", "harness": "attnx"});
    play.stage.tell(goes_on).await;
    let reads = |play: &Play<'_>, what: &str| {
        let programs = play.stage.programs.get(1);
        programs.is_some_and(|program| program.reads.concat().contains(what))
    };
    play.until("the chat never went on", |play| {
        play.attnx.works() && reads(play, "continue/") && reads(play, "from attn")
    })
    .await;
    play.attnx.end("answered");
    play.until("the continued run never ended", |play| {
        play.stored() == 0 && play.rows("end") == 2
    })
    .await;
    assert_eq!(play.stage.started(), 2);
}

pub async fn on_a_log_that_cannot_be_written_until_the_person_retries(stage: &mut Stage) {
    let mut play = Play::begun(stage).await;
    play.stage.on_store(
        "CREATE TRIGGER fails BEFORE INSERT ON document_contents
         BEGIN SELECT abs(-9223372036854775807 - 1); END",
    );
    play.attnx.says_text("on it");
    play.is_told_the_failure("storage_failed").await;
    play.stage.on_store("DROP TRIGGER fails");
    play.continues().await;
    play.until("the retry did not take the attnx up again", |play| {
        play.rows("assistant") == 1
    })
    .await;
    assert_eq!(play.stage.started(), 1, "the chat got a second attnx");
}

pub async fn on_a_batch_that_the_log_refuses(stage: &mut Stage) {
    let mut play = Play::begun(stage).await;
    let first = play.attnx.says_text("first");
    play.attnx.says_text("second");
    play.attnx.repeats(&first);
    play.takes_the_next_message_after("contradicts the log")
        .await;
}

pub async fn on_a_log_that_cannot_be_written(stage: &mut Stage) {
    stage.sees_rests = true;
    let mut play = Play::begun(stage).await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    play.stage.on_store(
        "CREATE TRIGGER fails BEFORE INSERT ON document_contents
         BEGIN SELECT abs(-9223372036854775807 - 1); END",
    );
    play.attnx.says_text("on it");
    play.is_told_that_the_run_failed("integer overflow").await;
    play.is_told_the_failure("storage_failed").await;
    assert_eq!(play.cut_offs(), 1);
    play.rests().await;
    assert!(play.stage.runs(), "the attnx that the chat let go ended");
    assert_eq!((play.rows("assistant"), play.rows("end")), (0, 0));
    play.stage.on_store("DROP TRIGGER fails");
    play.deliver(true).await;
    play.until("the next message did not take the attnx up again", |play| {
        play.rows("assistant") == 1
    })
    .await;
    assert_eq!(play.stage.started(), 1, "the chat got a second attnx");
    assert_eq!(play.stored(), 2);
}

/// More daemons than the restart limit.
const RESTARTS: usize = 6;

pub async fn on_daemons_that_stop_while_its_agent_works(stage: &mut Stage) {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    play.deliver(false).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    for _ in 0..RESTARTS {
        let position = play.stage.position();
        assert!(play.stage.rests(position).await, "the daemon ended");
        play.stage.again(None).await;
    }
    play.attnx.says_text("on it");
    play.attnx.end("answered");
    play.until("no daemon went on with the run", |play| {
        play.rows("end") == 1
    })
    .await;
    let end = play.stage.newest("end");
    assert_eq!(end["outcome"], "answered", "{end}");
    assert_eq!(play.stage.started(), 1, "the chat got a second attnx");
}

/// Answers what the daemon asks on the connection as a host does that cannot do it.
async fn refuse(connection: UnixStream) {
    let (asks, mut answers) = connection.into_split();
    let mut asks = BufReader::new(asks).lines();
    while let Ok(Some(asked)) = asks.next_line().await {
        let asked: Value = serde_json::from_str(&asked).unwrap();
        let why = json!({"code": "io_error", "message": "the agent cannot be stopped"});
        let refused = json!({"type": "res", "id": asked["id"], "ok": false, "error": why});
        if answers
            .write_all(format!("{refused}\n").as_bytes())
            .await
            .is_err()
        {
            break;
        }
    }
}

/// Stands in for the host that has the play's agent and refuses all that the daemon asks, until it is dropped.
pub(super) struct RefusingHost {
    socket: String,
    serves: JoinHandle<()>,
}

impl RefusingHost {
    pub(super) fn instead_of(socket: String) -> RefusingHost {
        std::fs::rename(&socket, format!("{socket}.away")).unwrap();
        let host = UnixListener::bind(&socket).unwrap();
        let serves = tokio::spawn(async move {
            while let Ok((connection, _)) = host.accept().await {
                tokio::spawn(refuse(connection));
            }
        });
        RefusingHost { socket, serves }
    }
}

impl Drop for RefusingHost {
    fn drop(&mut self) {
        self.serves.abort();
        std::fs::rename(format!("{}.away", self.socket), &self.socket).unwrap();
    }
}

/// The host record of the host that has the play's agent.
fn host_record_of(stage: &Stage) -> String {
    let hosts = format!("{}/data/harness-hosts/{INSTANCE}/hosts", stage.root);
    let mut records = std::fs::read_dir(hosts).unwrap().flatten();
    let record = records
        .find(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
        .expect("no host record");
    record.path().to_string_lossy().into_owned()
}

/// The socket of the host that has the play's agent.
pub(super) fn socket_of(stage: &Stage) -> String {
    let record = std::fs::read(host_record_of(stage)).unwrap();
    let record: Value = serde_json::from_slice(&record).unwrap();
    record["socket_path"].as_str().unwrap().into()
}

pub async fn on_a_host_that_refuses_to_stop_its_agent(stage: &mut Stage) {
    let mut play = Play::launched(stage).await;
    play.deliver(false).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    play.attnx.says_text("on it");
    play.attnx.end("answered");
    play.until("the run never ended", |play| play.rows("end") == 1)
        .await;
    let refuses = RefusingHost::instead_of(socket_of(play.stage));
    play.stage.change_world(&json!({"tools": false}));
    let world = play.stage.world.clone();
    let put = json!({"do": "put", "harness": "attnx", "world": world});
    play.stage.tell(put).await;
    play.stage
        .tell(json!({"do": "sync", "harness": "attnx"}))
        .await;
    play.until("nothing stopped the attnx", |play| {
        let mut log = play.stage.log.iter();
        log.any(|line| line.contains("stop agent"))
    })
    .await;
    drop(refuses);
    play.deliver(false).await;
    play.until("the next message never went to an attnx", |play| {
        let mut programs = play.stage.programs.iter();
        programs.any(|program| program.reads.concat().contains("input-2"))
    })
    .await;
}

pub async fn on_an_agent_it_cannot_see_the_end_of(stage: &mut Stage) {
    let mut play = Play::begun_and_at_rest(stage).await;
    let journal = play.journal().await;
    let kept = format!("{journal}.kept");
    std::fs::hard_link(&journal, &kept).unwrap();
    let folder = format!("{journal}.folder");
    symlink(&play.stage.root, &folder).unwrap();
    std::fs::rename(&folder, &journal).unwrap();
    play.attnx.says_text("on it");
    play.until("the run never ended", |play| play.rows("end") == 1)
        .await;
    let end = play.stage.newest("end");
    assert!(end.to_string().contains("Is a directory"), "{end}");
    play.until("nobody was told that the attnx may run on", |play| {
        let mut log = play.stage.log.iter();
        log.any(|line| line.contains("stop agent"))
    })
    .await;
    play.breaks_the_journal(&kept);
    std::fs::rename(&kept, &journal).unwrap();
    are_back(&mut play, &["go on"]).await;
    play.deliver(false).await;
    play.goes_on_with_the_next_message_alone().await;
}

/// The daemon dies after it noted that another agent follows this one, and before the host heard of that.
pub async fn on_a_daemon_that_dies_before_it_ends_its_agent(stage: &mut Stage) {
    let mut play = Play::launched(stage).await;
    play.deliver(false).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    play.attnx.end("answered");
    play.until("the run never ended", |play| play.rows("end") == 1)
        .await;
    let refuses = RefusingHost::instead_of(socket_of(play.stage));
    let reload = json!({"do": "launch", "harness": "attnx", "reason": "reload"});
    play.stage.tell(reload).await;
    play.until("nothing stopped the attnx", |play| {
        let mut log = play.stage.log.iter();
        log.any(|line| line.contains("stop agent"))
    })
    .await;
    play.stage.kill().await;
    drop(refuses);
    play.stage.again(None).await;
    play.until("no attnx followed the one that ended", |play| {
        play.stage.started() == 2
    })
    .await;
}

fn is_refused_a_stop(play: &Play) -> bool {
    let mut log = play.stage.log.iter();
    log.any(|line| line.contains("stop agent"))
}

/// Round trips to the daemon, in which a stop that waits for nothing gets to the host.
const ROUND_TRIPS: usize = 50;

impl Play<'_> {
    /// A daemon that found a stop for its agent in the log is in its first step, which has something to store. The host refuses
    /// what it is asked from here on.
    async fn owes_a_stop(stage: &mut Stage) -> (Play<'_>, RefusingHost) {
        stage.sees_rests = true;
        let mut play = Play::launched(stage).await;
        play.deliver(false).await;
        play.until("the run never began", |play| play.attnx.works())
            .await;
        let refuses = RefusingHost::instead_of(socket_of(play.stage));
        let reload = json!({"do": "launch", "harness": "attnx", "reason": "reload"});
        play.stage.tell(reload).await;
        play.until("nothing stopped the attnx", is_refused_a_stop)
            .await;
        let position = play.stage.position();
        assert!(play.stage.rests(position).await, "the daemon ended");
        play.stage.holds_steps = true;
        play.attnx.says_text("on it");
        play.takes_a_step().await;
        play.stage.kill().await;
        drop(refuses);
        play.takes_its_first_step().await
    }

    async fn takes_its_first_step(mut self) -> (Self, RefusingHost) {
        self.stage.held_steps.clear();
        self.stage.log.clear();
        self.stage.holds_steps = true;
        self.stage.again(None).await;
        self.takes_a_step().await;
        let refuses = RefusingHost::instead_of(socket_of(self.stage));
        (self, refuses)
    }

    async fn takes_a_step(&mut self) {
        self.until("the daemon took no step", |play| {
            !play.stage.held_steps.is_empty()
        })
        .await;
    }

    async fn is_not_stopped_yet(&mut self) {
        for _ in 0..ROUND_TRIPS {
            self.stage.tell(json!({"do": "at"})).await;
        }
        let is_stopped = is_refused_a_stop(self) || !self.stage.runs();
        assert!(!is_stopped, "the stop came before the first step");
    }

    /// Lets the first step go and holds the next one, as when the attnx never stops to write.
    async fn is_stopped_after_its_first_step(&mut self) {
        self.is_not_stopped_yet().await;
        let mut first = self.stage.held_steps.remove(0);
        first.write_all(b"go\n").await.unwrap();
        self.takes_a_step().await;
        self.until("the stop waits for more than a step", is_refused_a_stop)
            .await;
        self.stage.lets_steps_go().await;
    }
}

pub async fn on_a_daemon_that_owes_its_agent_a_stop(stage: &mut Stage) {
    let (mut play, _refuses) = Play::owes_a_stop(stage).await;
    play.is_stopped_after_its_first_step().await;
}

pub async fn on_a_message_before_the_first_step(stage: &mut Stage) {
    let (mut play, _refuses) = Play::owes_a_stop(stage).await;
    play.deliver(false).await;
    play.is_stopped_after_its_first_step().await;
}

pub async fn on_a_reload_before_the_first_step(stage: &mut Stage) {
    let (mut play, _refuses) = Play::owes_a_stop(stage).await;
    let reload = json!({"do": "launch", "harness": "attnx", "reason": "reload"});
    play.stage.tell(reload).await;
    play.is_stopped_after_its_first_step().await;
}

pub async fn on_a_close_before_the_first_step(stage: &mut Stage) {
    let (mut play, _refuses) = Play::owes_a_stop(stage).await;
    let close = json!({"do": "end", "harness": "attnx"});
    play.stage.tell(close).await;
    play.is_stopped_after_its_first_step().await;
}

/// The run ended and its agent is to be replaced for the message that waited, which the next daemon takes up by itself.
pub async fn on_a_message_that_waited_for_the_agent_after_the_one_owed_a_stop(stage: &mut Stage) {
    stage.sees_rests = true;
    let mut play = Play::begun(stage).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    play.stage.kill().await;
    play.stage.change_world(&json!({"tools": false}));
    play.attnx.end("answered");
    play.flush().await;
    while play.rows("end") == 0 {
        play.dies_at("chat-batch-committed").await;
    }
    assert_eq!(play.stored(), 1);
    let (mut play, _refuses) = play.takes_its_first_step().await;
    play.is_not_stopped_yet().await;
    play.stage.lets_steps_go().await;
    play.until("nothing stopped the attnx", is_refused_a_stop)
        .await;
}

/// As often in a row the kernel lets a crash cut a task off.
const RESTART_LIMIT: usize = 5;

/// What the newest report of a turn says of it.
fn turns(stage: &Stage) -> impl DoubleEndedIterator<Item = u64> {
    let said = stage.step.said.iter();
    let said = said.filter_map(|said| serde_json::from_str::<Value>(said).ok());
    said.filter(|said| said[0] == "turn")
        .filter_map(|said| said[3].as_u64())
}

fn last_turn(stage: &Stage) -> Option<u64> {
    turns(stage).next_back()
}

/// The kind of the failure that the newest report of a turn carries, or None before one was told.
fn last_failure(stage: &Stage) -> Option<Value> {
    let said = stage.step.said.iter().rev();
    let mut said = said.filter_map(|said| serde_json::from_str::<Value>(said).ok());
    Some(said.find(|said| said[0] == "turn")?[13].clone())
}

const FAILED: Option<u64> = Some(Turn::Failed as u64);
const ENDED: Option<u64> = Some(Turn::Ended as u64);
/// How long the chat gives an agent to end once it was told to.
const END_TRIPWIRE: Duration = Duration::from_mins(2);
const RUNNING: Option<u64> = Some(Turn::Running as u64);

impl Play<'_> {
    /// Starts a daemon that dies at the point, and waits for that.
    async fn dies_at(&mut self, point: &str) {
        self.stage.env = vec![("ATTN_CRASH_AT", point.into())];
        self.stage.again(None).await;
        while !self.stage.gone {
            next(self.stage, "the daemon never died").await;
        }
        self.stage.env.clear();
    }

    /// Starts a daemon that finds the chat shown in that state.
    async fn is_found(&mut self, state: &str) {
        self.stage.change_world(&json!({"state": state}));
        self.stage.step.said.clear();
        self.stage.again(None).await;
    }

    fn has_no_agent(&self) -> bool {
        let ended = "SELECT journal_ended = journal_host FROM chat";
        (self.db()).query_row(ended, [], |row| row.get(0)).unwrap()
    }

    /// The run ends that way, or with its agent.
    async fn ends(&mut self, how: &str) {
        match how {
            "exits" => self.exits().await,
            how => self.attnx.end(how),
        }
    }

    async fn exits(&mut self) {
        let program = self.stage.running().expect("no attnx runs");
        program.says.write_all(b"{\"exit\":0}\n").await.unwrap();
    }

    fn breaks_the_journal(&self, path: &str) {
        let journal = OpenOptions::new().append(true).open(path);
        let mut journal = journal.unwrap();
        journal.write_all(b"no line of a journal\n").unwrap();
    }
}

pub async fn on_daemons_that_die_in_a_step(stage: &mut Stage) {
    die_in_a_step(stage, "working").await;
}

pub async fn on_daemons_that_die_in_the_first_step_after_a_launch(stage: &mut Stage) {
    die_in_a_step(stage, "launching").await;
}

async fn die_in_a_step(stage: &mut Stage, shown: &str) {
    stage.sees_rests = true;
    let mut play = Play::begun(stage).await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    play.stage.kill().await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    play.attnx.says_text("on it");
    play.flush().await;
    for _ in 0..RESTART_LIMIT {
        play.dies_at("chat-batch-committing").await;
    }
    play.is_found(shown).await;
    play.until("the chat is not shown as failed", |play| {
        last_turn(play.stage) == FAILED
    })
    .await;
    play.until("the attnx of the failed run goes on", |play| {
        !play.stage.runs()
    })
    .await;
    assert_eq!((play.rows("end"), play.stored()), (1, 0));
    are_back(&mut play, &["go on"]).await;
    play.deliver(false).await;
    play.goes_on_with_the_next_message_alone().await;
}

pub async fn on_a_daemon_that_dies_before_it_tells_of_the_end(stage: &mut Stage) {
    let mut play = Play::launched(stage).await;
    play.deliver(false).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    play.stage.kill().await;
    play.attnx.says_text("on it");
    play.attnx.end("answered");
    play.flush().await;
    play.exits().await;
    while !play.has_no_agent() {
        play.dies_at("chat-batch-committed").await;
    }
    play.is_found("working").await;
    play.until("the chat is shown as at work", |play| {
        last_turn(play.stage) == ENDED
    })
    .await;
    assert_eq!(play.rows("end"), 1);
}

pub async fn on_a_journal_whose_agent_has_ended(stage: &mut Stage) {
    let mut play = Play::begun(stage).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    let journal = play.journal().await;
    play.stage.kill().await;
    play.breaks_the_journal(&journal);
    play.exits().await;
    play.is_found("working").await;
    play.until("the chat is shown as at work", |play| {
        last_turn(play.stage) == FAILED
    })
    .await;
    assert_eq!((play.rows("end"), play.stored()), (1, 0));
    are_back(&mut play, &["go on"]).await;
}

/// The step that a daemon left fails while the next daemon already watches its agent, which has ended.
pub async fn on_a_step_that_a_daemon_left_of_an_agent_that_ended(stage: &mut Stage) {
    let mut play = Play::begun(stage).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    let journal = play.journal().await;
    play.stage.kill().await;
    play.attnx.says_text("on it");
    play.flush().await;
    play.dies_at("chat-batch-committing").await;
    play.breaks_the_journal(&journal);
    play.exits().await;
    play.is_found("launching").await;
    let folder = Path::new(&journal).parent().unwrap();
    play.until("the folder of the attnx was left", |play| {
        last_turn(play.stage) == FAILED && !folder.exists()
    })
    .await;
    assert_eq!((play.rows("end"), play.stored()), (1, 0));
    are_back(&mut play, &["go on"]).await;
}

pub async fn on_a_model_that_fails(stage: &mut Stage) {
    stage.sees_rests = true;
    let mut play = Play::begun(stage).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    play.attnx.end("limit");
    play.until("the run never ended", |play| play.rows("end") == 1)
        .await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    play.rests().await;
    assert_eq!(play.stored(), 0, "the person's message stayed stored");
    are_back(&mut play, &["go on"]).await;
    play.deliver(false).await;
    play.until("the next message never went to attnx", |play| {
        let programs = play.stage.programs.iter();
        let reads: Vec<String> = programs.map(|program| program.reads.concat()).collect();
        let reads = reads.concat();
        reads.contains("input-3")
    })
    .await;
    let reads: String = play
        .stage
        .programs
        .iter()
        .map(|program| program.reads.concat())
        .collect();
    assert!(
        !reads.contains("input-2"),
        "returned message went out: {reads}"
    );
}

pub async fn on_a_daemon_that_dies_before_it_tells_that_the_model_failed(stage: &mut Stage) {
    let mut play = Play::launched(stage).await;
    play.deliver(false).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    play.stage.kill().await;
    play.attnx.end("limit");
    play.flush().await;
    while play.rows("end") == 0 {
        play.dies_at("chat-batch-committed").await;
    }
    play.is_found("working").await;
    play.until("the chat is not shown as failed", |play| {
        last_failure(play.stage).is_some_and(|kind| kind == "rate_limited")
    })
    .await;
    assert_eq!(last_turn(play.stage), FAILED);
}

/// The next daemon finds the chat at rest with its attnx, in that world.
async fn is_found_at_rest(play: &mut Play<'_>, ended: &str, world: Value) {
    play.deliver(false).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    play.attnx.end(ended);
    play.until("the run never ended", |play| play.rows("end") == 1)
        .await;
    play.stage.kill().await;
    play.stage.change_world(&world);
    play.is_found("idle").await;
}

pub async fn on_a_daemon_that_never_told_of_the_failure(stage: &mut Stage) {
    let mut play = Play::launched(stage).await;
    is_found_at_rest(&mut play, "limit", json!({})).await;
    play.until("the chat is not shown as failed", |play| {
        last_failure(play.stage).is_some_and(|kind| kind == "rate_limited")
    })
    .await;
}

pub async fn on_a_daemon_that_never_told_that_the_chat_went_on(stage: &mut Stage) {
    let mut play = Play::launched(stage).await;
    is_found_at_rest(&mut play, "answered", json!({"failure": "not_started"})).await;
    play.until("the chat stays shown as failed", |play| {
        last_failure(play.stage).is_some_and(|kind| kind.is_null())
    })
    .await;
    assert_eq!(last_turn(play.stage), ENDED);
}

pub async fn on_a_launch_that_no_connection_serves(stage: &mut Stage) {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    let world = json!({"failure": "rate_limited", "secrets": {"attnx.openai_key": ""}});
    is_found_at_rest(&mut play, "limit", world).await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    play.stage.change_world(&json!({"tools": false}));
    let world = play.stage.world.clone();
    let launch = json!({"do": "launch", "harness": "attnx", "reason": "resume", "world": world});
    play.stage.tell(launch).await;
    play.until("the launch was never told of", |play| {
        last_failure(play.stage).is_some()
    })
    .await;
    let told = last_failure(play.stage).unwrap();
    assert_eq!(told, "rate_limited", "{:?}", play.stage.step.said);
}

/// A chat that rests, whose host has refused to stop its agent, and refuses all else until it is dropped.
async fn refused_a_stop(play: &mut Play<'_>) -> RefusingHost {
    play.deliver(false).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    play.attnx.says_text("on it");
    play.attnx.end("answered");
    play.until("the run never ended", |play| play.rows("end") == 1)
        .await;
    let refuses = RefusingHost::instead_of(socket_of(play.stage));
    play.stage.change_world(&json!({"tools": false}));
    let world = play.stage.world.clone();
    let put = json!({"do": "put", "harness": "attnx", "world": world});
    play.stage.tell(put).await;
    play.stage
        .tell(json!({"do": "sync", "harness": "attnx"}))
        .await;
    play.until("nothing stopped the attnx", |play| {
        let mut log = play.stage.log.iter();
        log.any(|line| line.contains("stop agent"))
    })
    .await;
    refuses
}

pub async fn on_a_host_that_goes_on_refusing_to_stop_its_agent(stage: &mut Stage) {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    let refuses = refused_a_stop(&mut play).await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    play.stage.holds_steps = true;
    play.deliver(false).await;
    play.until("the message never failed during a step", |play| {
        let is_told = play.rows("end") == 2 && last_turn(play.stage) == FAILED;
        is_told && !play.stage.held_steps.is_empty()
    })
    .await;
    play.stage.lets_steps_go().await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    assert_eq!(last_turn(play.stage), FAILED, "{:?}", play.stage.step.said);
    drop(refuses);
    play.deliver(false).await;
    play.until("the next message never went to an attnx", |play| {
        let mut programs = play.stage.programs.iter();
        programs.any(|program| program.reads.concat().contains("input-3"))
    })
    .await;
}

/// Has the play answer in the host's place, and waits until the daemon asks it to stop the agent as told. Gives
/// the connection to refuse that on, the host's socket and where that is meanwhile.
async fn holds_a_stop(play: &mut Play<'_>, told: Value) -> (UnixStream, String, String) {
    let socket = socket_of(play.stage);
    let away = format!("{socket}.away");
    std::fs::rename(&socket, &away).unwrap();
    let host = UnixListener::bind(&socket).unwrap();
    play.stage.tell(told).await;
    let stop = loop {
        tokio::select! {
            asked = host.accept() => break asked.unwrap().0,
            event = play.stage.events.recv() => play.stage.take(event.unwrap()).await,
        };
    };
    (stop, socket, away)
}

/// The agent ends by itself while the host is asked to stop it and a message waits for the next one. Then the host refuses.
pub async fn on_a_host_that_refuses_to_stop_an_agent_that_ended(stage: &mut Stage) {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    play.deliver(false).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    play.attnx.says_text("on it");
    play.attnx.end("answered");
    play.until("the run never ended", |play| play.rows("end") == 1)
        .await;
    play.stage.change_world(&json!({"tools": false}));
    let world = play.stage.world.clone();
    let put = json!({"do": "put", "harness": "attnx", "world": world});
    play.stage.tell(put).await;
    let sync = json!({"do": "sync", "harness": "attnx"});
    let (stop, socket, away) = holds_a_stop(&mut play, sync).await;
    std::fs::rename(&away, &socket).unwrap();
    play.deliver(false).await;
    play.until("the message never waited", |play| play.stored() == 1)
        .await;
    play.exits().await;
    play.until("nobody saw the attnx end", |play| play.has_no_agent())
        .await;
    refuse(stop).await;
    play.until("no other attnx began to work", |play| play.attnx.works())
        .await;
    let failed = turns(play.stage).any(|turn| Some(turn) == FAILED);
    assert!(!failed, "{:?}", play.stage.step.said);
    assert_eq!(play.rows("end"), 1);
}

fn refused_stops(stage: &Stage) -> usize {
    let refused = |line: &&String| line.contains("stop agent");
    stage.log.iter().filter(refused).count()
}

/// The host refuses to stop the agent in the middle of a run that a message waits behind. Gives the host's socket and where it
/// is meanwhile. With ends, the run ends that way first, in a step that is not yet told of.
async fn waits_beside_a_run(play: &mut Play<'_>, ends: Option<&str>) -> (String, String) {
    says(play, "the first", false).await;
    waits_beside_what_goes_on(play, ends).await
}

async fn waits_beside_what_goes_on(play: &mut Play<'_>, ends: Option<&str>) -> (String, String) {
    play.until("the run never began", |play| play.attnx.works())
        .await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    let ended = play.rows("end");
    let resume = json!({"do": "launch", "harness": "attnx", "reason": "resume"});
    let (stop, socket, away) = holds_a_stop(play, resume).await;
    says(play, "the second", false).await;
    play.until("the message never waited", |play| play.stored() == 1)
        .await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    if let Some(ended) = ends {
        play.stage.holds_steps = true;
        play.ends(ended).await;
        play.until("no step saw the end", |play| {
            !play.stage.held_steps.is_empty()
        })
        .await;
    }
    std::fs::remove_file(&socket).unwrap();
    refuse(stop).await;
    play.until("the host never refused", |play| {
        refused_stops(play.stage) > 0
    })
    .await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    assert_eq!((play.stored(), play.rows("end")), (1, ended));
    assert_eq!(last_turn(play.stage), RUNNING, "{:?}", play.stage.step.said);
    (socket, away)
}

/// How often the agents read the message.
fn times_sent(play: &Play<'_>, text: &str) -> usize {
    let texts = texts_of(&play.stage.programs);
    texts.iter().filter(|sent| *sent == text).count()
}

async fn sends_what_waited(play: &mut Play<'_>) {
    play.until("the message that waited never went out", |play| {
        times_sent(play, "the second") > 0 && play.attnx.works()
    })
    .await;
    play.attnx.end("answered");
    play.until("the message never ended", |play| {
        play.stored() == 0 && last_turn(play.stage) == ENDED
    })
    .await;
    assert_eq!(times_sent(play, "the second"), 1);
}

/// A reload asks for a stop beside a run, and no message waits.
/// Nothing waits for the agent, which does not go on with its run either.
pub async fn on_a_host_that_refuses_a_stop_of_a_silent_agent(stage: &mut Stage) {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    play.deliver(false).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    let _refuses = RefusingHost::instead_of(socket_of(play.stage));
    let reload = json!({"do": "launch", "harness": "attnx", "reason": "reload"});
    play.stage.tell(reload).await;
    play.until("the host never refused", |play| {
        refused_stops(play.stage) > 0
    })
    .await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    assert_eq!((play.stored(), play.rows("end")), (0, 0));
    assert_eq!(last_turn(play.stage), RUNNING, "{:?}", play.stage.step.said);
    play.stage.pass(END_TRIPWIRE).await;
    play.until("the run never ended", |play| {
        last_failure(play.stage) == Some("agent_silent".into())
    })
    .await;
    assert_eq!(play.rows("end"), 1);
}

pub async fn on_a_host_that_refuses_a_stop_beside_the_run(stage: &mut Stage) {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    play.deliver(false).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    let refuses = RefusingHost::instead_of(socket_of(play.stage));
    let reload = json!({"do": "launch", "harness": "attnx", "reason": "reload"});
    play.stage.tell(reload).await;
    play.until("the host never refused", |play| {
        refused_stops(play.stage) > 0
    })
    .await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    assert_eq!(last_turn(play.stage), RUNNING, "{:?}", play.stage.step.said);
    drop(refuses);
    play.attnx.end("answered");
    play.until("the run never ended", |play| last_turn(play.stage) == ENDED)
        .await;
    let failed = turns(play.stage).any(|turn| Some(turn) == FAILED);
    assert!(!failed, "{:?}", play.stage.step.said);
    assert_eq!(play.rows("end"), 1);
}

async fn on_a_host_that_refuses_a_stop_before_the_run(stage: &mut Stage, ended: &str) {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    let (socket, away) = waits_beside_a_run(&mut play, None).await;
    std::fs::rename(&away, &socket).unwrap();
    play.ends(ended).await;
    if ended == "modelError" {
        play.until("the run never failed", |play| {
            last_turn(play.stage) == FAILED
        })
        .await;
        assert_eq!(times_sent(&play, "the second"), 0);
        assert_eq!(play.stored(), 0);
        return gives_back(&mut play, &["the second"]).await;
    }
    sends_what_waited(&mut play).await;
}

/// The person continues the chat: the agent goes on with the run that failed, and then gets what waited behind it.
async fn goes_on_before_what_waited(play: &mut Play<'_>) {
    let before = texts_of(&play.stage.programs).len();
    let goes_on = |play: &Play<'_>| {
        let sent = texts_of(&play.stage.programs).split_off(before);
        sent.first()
            .is_some_and(|text| text.starts_with("Your last turn failed"))
    };
    play.continues().await;
    play.until("the chat never went on", |play| {
        play.attnx.works() && texts_of(&play.stage.programs).len() > before
    })
    .await;
    assert!(goes_on(play), "{:?}", texts_of(&play.stage.programs));
    if texts_of(&play.stage.programs)
        .iter()
        .any(|sent| sent.contains("the second"))
    {
        play.attnx.end("answered");
        play.until("the message never ended", |play| {
            play.stored() == 0 && last_turn(play.stage) == ENDED
        })
        .await;
        let count = texts_of(&play.stage.programs)
            .iter()
            .filter(|sent| sent.contains("the second"))
            .count();
        assert_eq!(count, 1);
        return;
    }
    play.attnx.end("answered");
    sends_what_waited(play).await;
}

/// The run fails for a reason of its own, and the host refuses again.
pub async fn on_a_host_that_refuses_a_stop_before_and_after_the_run_fails(stage: &mut Stage) {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    let (socket, away) = waits_beside_a_run(&mut play, None).await;
    std::fs::rename(&away, &socket).unwrap();
    let refused = refused_stops(play.stage);
    let refuses = RefusingHost::instead_of(socket);
    play.ends("modelError").await;
    play.until("the host never refused again", |play| {
        play.rows("end") == 1 && refused_stops(play.stage) > refused
    })
    .await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    assert_eq!((play.stored(), play.rows("end")), (0, 1));
    assert_eq!(last_failure(play.stage), Some("unknown".into()));
    drop(refuses);
    gives_back(&mut play, &["the second"]).await;
}

/// The agent compacts the chat because the person asked, and a message waits for it.
async fn waits_beside_a_compaction(stage: &mut Stage, has_compacted: bool) {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    play.deliver(false).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    play.attnx.end("answered");
    play.until("the run never ended", |play| last_turn(play.stage) == ENDED)
        .await;
    play.inputs += 1;
    let compact =
        json!({"do": "compact", "harness": "attnx", "input": format!("input-{}", play.inputs)});
    play.stage.tell(compact).await;
    if has_compacted {
        play.until("the compaction never began", |play| play.attnx.works())
            .await;
        play.attnx.compacted();
    }
    let (socket, away) = waits_beside_what_goes_on(&mut play, None).await;
    std::fs::rename(&away, &socket).unwrap();
    play.attnx.end(match has_compacted {
        true => "compacted",
        false => "nothingToCompact",
    });
    sends_what_waited(&mut play).await;
}

pub async fn on_a_host_that_refuses_a_stop_beside_a_compaction(stage: &mut Stage) {
    waits_beside_a_compaction(stage, false).await;
}

/// The agent has compacted the chat, and its turn has not ended yet.
pub async fn on_a_host_that_refuses_a_stop_after_a_compaction(stage: &mut Stage) {
    waits_beside_a_compaction(stage, true).await;
}

/// The run fails before the agent hears of the second message, which was sent that way and waits.
async fn fails_as_a_message_waits<'a>(stage: &'a mut Stage, how: Value) -> Play<'a> {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    says(&mut play, "the first", false).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    play.stage.holds_steps = true;
    play.ends("modelError").await;
    play.until("no step saw the end", |play| {
        !play.stage.held_steps.is_empty()
    })
    .await;
    sends(&mut play, "the second", how).await;
    play.until("the message never waited", |play| play.stored() == 1)
        .await;
    play.stage.lets_steps_go().await;
    play.stage.holds_steps = false;
    play.until("the run never failed", |play| {
        last_turn(play.stage) == FAILED
    })
    .await;
    play
}

pub async fn on_a_run_that_fails_before_a_message_interrupts_it(stage: &mut Stage) {
    let mut play = fails_as_a_message_waits(
        stage,
        json!({"turn": "interrupt", "voice": "attn", "from": {"kind": "session", "name": "Ada"}}),
    )
    .await;
    goes_on_before_what_waited(&mut play).await;
}

/// The person compacts the chat that failed, which an attn message waits behind.
async fn compacts_before_what_waits(stage: &mut Stage, how: Value) {
    let mut play = fails_as_a_message_waits(stage, how).await;
    play.inputs += 1;
    let compact =
        json!({"do": "compact", "harness": "attnx", "input": format!("input-{}", play.inputs)});
    play.stage.tell(compact).await;
    play.until("nothing went to the agent", |play| play.attnx.works())
        .await;
    assert_eq!((times_sent(&play, "the second"), play.stored()), (0, 1));
    play.attnx.compacted();
    play.attnx.end("compacted");
    sends_what_waited(&mut play).await;
}

pub async fn on_a_run_that_fails_and_a_compaction(stage: &mut Stage) {
    let mut play = fails_as_a_message_waits(stage, json!({"afterTurn": true})).await;
    are_back(&mut play, &["the second"]).await;
    assert_eq!(play.stored(), 0);
    play.inputs += 1;
    let compact =
        json!({"do": "compact", "harness": "attnx", "input": format!("input-{}", play.inputs)});
    play.stage.tell(compact).await;
    play.until("nothing went to the agent", |play| play.attnx.works())
        .await;
    play.attnx.compacted();
    play.attnx.end("compacted");
    play.until("compaction never ended", |play| {
        !play.attnx.works() && play.stage.newest("notice")["event"] == "compacted"
    })
    .await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    assert_eq!(times_sent(&play, "the second"), 0);
}

pub async fn on_a_run_that_fails_before_an_interrupt_and_a_compaction(stage: &mut Stage) {
    compacts_before_what_waits(
        stage,
        json!({"turn": "interrupt", "voice": "attn", "from": {"kind": "session", "name": "Ada"}}),
    )
    .await;
}

/// The person takes the chat that failed to another harness, and attn restarts before they continue it.
pub async fn on_a_run_that_fails_and_a_switch_and_a_restart(stage: &mut Stage) {
    let mut play = fails_as_a_message_waits(
        stage,
        json!({"afterTurn": true, "voice": "attn", "from": {"kind": "session", "name": "Ada"}}),
    )
    .await;
    let started = play.stage.started();
    let to = json!({"harness": "opencode"});
    play.stage
        .tell(json!({"do": "leave", "harness": "attnx", "to": to}))
        .await;
    play.until("the chat never left", |play| {
        play.stage
            .step
            .said
            .iter()
            .any(|said| said.contains("left"))
    })
    .await;
    play.stage.change_world(&json!({"agent": "opencode"}));
    let takes = json!({"do": "model", "harness": "opencode"});
    play.stage.tell(takes).await;
    play.stage.harness = "opencode".into();
    play.stage.kill().await;
    play.is_found("idle").await;
    play.until("the chat is not shown as failed", |play| {
        last_turn(play.stage) == FAILED
    })
    .await;
    assert_eq!((play.stored(), play.stage.started()), (1, started));
    let goes_on = json!({"do": "continue", "harness": "opencode"});
    play.stage.tell(goes_on).await;
    play.until("Retry started no agent", |play| {
        play.stage.started() > started
    })
    .await;
    let last = "SELECT id FROM input WHERE state = 'stored' ORDER BY seq DESC LIMIT 1";
    let last: String = play.db().query_row(last, [], |row| row.get(0)).unwrap();
    assert_eq!((play.stored(), &last[..]), (2, "input-2"));
}

pub async fn on_a_host_that_refuses_a_stop_before_the_run_ends(stage: &mut Stage) {
    on_a_host_that_refuses_a_stop_before_the_run(stage, "answered").await;
}

pub async fn on_a_host_that_refuses_a_stop_before_the_run_fails(stage: &mut Stage) {
    on_a_host_that_refuses_a_stop_before_the_run(stage, "modelError").await;
}

pub async fn on_a_host_that_refuses_a_stop_before_the_agent_exits(stage: &mut Stage) {
    on_a_host_that_refuses_a_stop_before_the_run(stage, "exits").await;
}

/// The person stops the run that the message waits behind.
pub async fn on_a_host_that_refuses_a_stop_before_the_person_stops(stage: &mut Stage) {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    let (socket, away) = waits_beside_a_run(&mut play, None).await;
    std::fs::rename(&away, &socket).unwrap();
    let stop = json!({"do": "interrupt", "harness": "attnx", "request": "stop-1"});
    play.stage.tell(stop).await;
    play.until("the run was never stopped", |play| play.rows("end") == 1)
        .await;
    let end = play.stage.newest("end");
    assert_eq!(end["outcome"], "interrupted", "{end}");
    assert!(play.stage.newest("notice")["withdrawn"].is_null());
    assert_eq!(play.stored(), 0);
    are_back(&mut play, &["the second"]).await;
    says(&mut play, "the third", false).await;
    play.until("the next message never went out", |play| {
        times_sent(play, "the third") > 0 && play.attnx.works()
    })
    .await;
    assert_eq!(times_sent(&play, "the second"), 0);
}

/// The run ends in a step that saw the message wait, while the host refuses.
pub async fn on_a_host_that_refuses_a_stop_as_the_run_ends(stage: &mut Stage) {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    let (socket, away) = waits_beside_a_run(&mut play, Some("answered")).await;
    std::fs::rename(&away, &socket).unwrap();
    play.stage.lets_steps_go().await;
    play.stage.holds_steps = false;
    sends_what_waited(&mut play).await;
}

/// The host refuses again once the run has ended.
async fn fails_on_a_host_that_refuses_a_stop_before_and_after_the_run(
    stage: &mut Stage,
    restarts: bool,
) {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    let (socket, away) = waits_beside_a_run(&mut play, None).await;
    let host = UnixListener::bind(&socket).unwrap();
    play.attnx.end("answered");
    play.flush().await;
    loop {
        tokio::select! {
            asked = host.accept() => break refuse(asked.unwrap().0).await,
            event = play.stage.events.recv() => play.stage.take(event.unwrap()).await,
        };
    }
    play.until("the message never failed", |play| {
        play.stored() == 0 && last_turn(play.stage) == FAILED
    })
    .await;
    play.stage.pass(Duration::from_mins(1)).await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    let asked = tokio::time::timeout(Duration::ZERO, host.accept()).await;
    assert!(asked.is_err(), "the host was asked a third time");
    assert_eq!(play.rows("end"), 2);
    std::fs::rename(&away, &socket).unwrap();
    if restarts {
        are_back(&mut play, &["the second"]).await;
        is_found_failed_again(&mut play).await;
        gives_back(&mut play, &[]).await;
        return;
    }
    gives_back(&mut play, &["the second"]).await;
}

pub async fn on_a_host_that_refuses_a_stop_before_and_after_the_run(stage: &mut Stage) {
    fails_on_a_host_that_refuses_a_stop_before_and_after_the_run(stage, false).await;
}

pub async fn on_a_host_that_refuses_a_stop_before_and_after_the_run_and_a_restart(
    stage: &mut Stage,
) {
    fails_on_a_host_that_refuses_a_stop_before_and_after_the_run(stage, true).await;
}

/// The next daemon asks the host again, which now ends the agent and its run.
pub async fn on_a_daemon_that_dies_as_a_message_waits_beside_a_run(stage: &mut Stage) {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    let (socket, away) = waits_beside_a_run(&mut play, None).await;
    play.stage.kill().await;
    std::fs::rename(&away, &socket).unwrap();
    play.is_found("working").await;
    sends_what_waited(&mut play).await;
}

/// Has the next daemon wait for a host that never comes up. Gives the pipe that has a reader once it does.
fn holds_the_host(stage: &mut Stage, daemon: usize) -> String {
    let pipe = format!("{}/starting-{daemon}", stage.root);
    let made = Command::new("mkfifo").arg(&pipe).status().unwrap();
    assert!(made.success());
    stage.host = format!("{}/held-host-{daemon}", stage.root);
    let script = format!("#!/bin/sh\nread never < '{pipe}'\n");
    link_kept(stage.host.as_ref(), &script);
    pipe
}

async fn says(play: &mut Play<'_>, text: &str, after_turn: bool) {
    sends(play, text, json!({"afterTurn": after_turn})).await;
}

async fn sends(play: &mut Play<'_>, text: &str, how: Value) {
    play.inputs += 1;
    let input = format!("input-{}", play.inputs);
    let mut deliver = json!({"do": "deliver", "harness": "attnx", "input": input, "text": text});
    let how = how.as_object().unwrap().clone();
    deliver.as_object_mut().unwrap().extend(how);
    play.stage.send(deliver).await;
}

/// The text of each message that those programs read, in the order that they read it.
fn texts_of(programs: &[Program]) -> Vec<String> {
    let reads: String = (programs.iter())
        .map(|program| program.reads.concat())
        .collect();
    let texts = reads.split("\"text\":\"").skip(1);
    texts
        .map(|rest| rest.split('"').next().unwrap().to_string())
        .collect()
}

/// The next daemon tells of the chat at rest what the last one told.
async fn is_found_failed_again(play: &mut Play<'_>) {
    let failure = last_failure(play.stage).expect("the chat stands on no failure");
    play.stage.kill().await;
    play.is_found("idle").await;
    play.until("the chat is not shown as failed", |play| {
        last_turn(play.stage) == FAILED
    })
    .await;
    assert_eq!(last_failure(play.stage), Some(failure));
}

/// The words that the daemon gave back to the person, in that order.
fn given_back(stage: &Stage) -> Vec<String> {
    let said = stage.step.said.iter();
    let said = said.map(|said| serde_json::from_str::<Value>(said).unwrap_or_default());
    let unread = said.filter(|said| said[0] == "unread");
    let messages = unread.flat_map(|said| said[2].as_array().unwrap().clone());
    messages
        .map(|message| message["text"].as_str().unwrap().into())
        .collect()
}

async fn are_back(play: &mut Play<'_>, texts: &[&str]) {
    play.until("a message never came back", |play| {
        given_back(play.stage).len() >= texts.len()
    })
    .await;
    assert_eq!(given_back(play.stage), texts);
    play.stage.tell(json!({"do": "at"})).await;
}

/// The person has those messages back in that order, once each, and only what they send next goes out.
async fn gives_back(play: &mut Play<'_>, texts: &[&str]) {
    are_back(play, texts).await;
    let (before, ends) = (texts_of(&play.stage.programs).len(), play.rows("end"));
    says(play, "the next", false).await;
    play.until("the next message never went out", |play| {
        play.attnx.works() && texts_of(&play.stage.programs).len() > before
    })
    .await;
    play.attnx.end("answered");
    play.until("the next message never ended", |play| {
        play.rows("end") == ends + 1
    })
    .await;
    assert_eq!(texts_of(&play.stage.programs)[before..], ["the next"]);
    assert_eq!(given_back(play.stage), texts);
    assert_eq!(play.stored(), 0);
}

/// The agent ends before it reads the first message, and others wait, each with how it was sent.
async fn fails_unread<'a>(stage: &'a mut Stage, waiting: &[(&str, Value)]) -> Play<'a> {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    says(&mut play, "the first", false).await;
    while play.rows("end") < 1 || last_turn(play.stage) != FAILED {
        for line in play.stage.new_reads() {
            if line["type"] != "submit" {
                play.attnx.hears(&line);
                continue;
            }
            if play.inputs == 1 {
                for (text, how) in waiting {
                    sends(&mut play, text, how.clone()).await;
                }
                while play.stored() < waiting.len() as i64 {
                    next(play.stage, "the messages never waited").await;
                }
            }
            play.exits().await;
        }
        play.flush().await;
        next(play.stage, "the messages never failed").await;
    }
    play
}

async fn fails_on_an_agent_that_ends_before_it_reads(stage: &mut Stage, restarts: bool) {
    let after_turn = json!({"afterTurn": true});
    let waiting = [
        ("the second", after_turn.clone()),
        ("the third", after_turn),
    ];
    let mut play = fails_unread(stage, &waiting).await;
    if restarts {
        are_back(&mut play, &["the first", "the second", "the third"]).await;
        is_found_failed_again(&mut play).await;
        gives_back(&mut play, &[]).await;
        return;
    }
    gives_back(&mut play, &["the first", "the second", "the third"]).await;
}

/// The inbox gets a ring back that no agent read, and rings again by itself.
pub async fn on_an_agent_that_ends_before_it_reads_with_a_ring(stage: &mut Stage) {
    let from = json!({"kind": "session", "name": "Ada"});
    let ring = json!({"address": "other", "profile_id": "p", "stamp": "s-1", "notified": true});
    let how = json!({"voice": "attn", "afterTurn": true, "from": from, "ring": ring});
    let mut play = fails_unread(stage, &[("a ring", how)]).await;
    gives_back(&mut play, &["the first"]).await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    let sent = texts_of(&play.stage.programs);
    assert!(!sent.contains(&"a ring".to_string()), "{sent:?}");
}

pub async fn on_an_agent_that_ends_before_it_reads(stage: &mut Stage) {
    fails_on_an_agent_that_ends_before_it_reads(stage, false).await;
}

pub async fn on_an_agent_that_ends_before_it_reads_and_a_restart(stage: &mut Stage) {
    fails_on_an_agent_that_ends_before_it_reads(stage, true).await;
}

/// The run fails with two messages that wait, and then no agent starts for them and the next one.
async fn fails_on_a_start_that_three_messages_wait_for(stage: &mut Stage, restarts: bool) {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    play.deliver(false).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    for text in ["the first", "the second"] {
        says(&mut play, text, true).await;
    }
    play.until("the messages never waited", |play| play.stored() == 2)
        .await;
    play.attnx.end("modelError");
    play.until("the run never ended", |play| play.rows("end") == 1)
        .await;
    play.until("the attnx never ended", |play| play.has_no_agent())
        .await;
    assert_eq!(play.stored(), 0);
    are_back(&mut play, &["the first", "the second"]).await;
    let socket = socket_of(play.stage);
    let away = format!("{socket}.away");
    std::fs::rename(&socket, &away).unwrap();
    let sockets = Path::new(&socket).parent().unwrap();
    std::fs::set_permissions(sockets, Permissions::from_mode(0o500)).unwrap();
    says(&mut play, "the third", false).await;
    play.until("the start never failed", |play| {
        play.rows("end") == 2 && last_failure(play.stage).is_some_and(|kind| kind == "not_started")
    })
    .await;
    assert_eq!(last_turn(play.stage), FAILED);
    std::fs::set_permissions(sockets, Permissions::from_mode(0o700)).unwrap();
    std::fs::rename(&away, &socket).unwrap();
    if restarts {
        are_back(&mut play, &["the first", "the second", "the third"]).await;
        is_found_failed_again(&mut play).await;
        gives_back(&mut play, &[]).await;
        return;
    }
    gives_back(&mut play, &["the first", "the second", "the third"]).await;
}

pub async fn on_a_start_that_three_messages_wait_for(stage: &mut Stage) {
    fails_on_a_start_that_three_messages_wait_for(stage, false).await;
}

pub async fn on_a_start_that_three_messages_wait_for_and_a_restart(stage: &mut Stage) {
    fails_on_a_start_that_three_messages_wait_for(stage, true).await;
}

/// Two messages fail one after the other, each with a start of its own.
pub async fn on_two_starts_that_a_message_waits_for_each(stage: &mut Stage) {
    let host = stage.host.clone();
    stage.host = format!("{}/host", stage.root);
    link_kept(stage.host.as_ref(), "#!/bin/sh\nexit 1\n");
    let mut play = Play::launched(stage).await;
    for (failed, text) in ["the first", "the second"].into_iter().enumerate() {
        says(&mut play, text, false).await;
        play.until("the start never failed", |play| {
            play.rows("end") as usize == failed + 1 && last_turn(play.stage) == FAILED
        })
        .await;
    }
    std::fs::remove_file(&play.stage.host).unwrap();
    std::os::unix::fs::symlink(&host, &play.stage.host).unwrap();
    gives_back(&mut play, &["the first", "the second"]).await;
}

/// No host comes up, and each daemon dies while it waits for one.
pub async fn on_daemons_that_die_as_they_start_its_agent(stage: &mut Stage) {
    stage.change_world(&json!({
        "secrets": {"attnx.openai_key": "sk-openai", "attnx.anthropic_key": "sk-anthropic"},
        "binaries": {
            "models --all": {"output": offers().to_string()},
            "account": {"output": r#"{"chatgpt":null}"#},
        },
    }));
    let host = stage.host.clone();
    let mut starting = holds_the_host(stage, 0);
    let mut play = Play {
        stage,
        attnx: Attnx::default(),
        inputs: 0,
    };
    play.stage.spawn().await;
    let model = json!({"do": "model", "harness": "attnx", "model": "openai/gpt-6.1-terra"});
    for order in [json!({"do": "start", "harness": "attnx"}), model] {
        play.stage.tell(order).await;
    }
    let deliver = json!({"do": "deliver", "harness": "attnx", "input": "input-1", "text": "go on"});
    play.stage.send(deliver).await;
    for daemon in 1..=RESTART_LIMIT {
        let opens = move || OpenOptions::new().write(true).open(starting).unwrap();
        let _held = tokio::task::spawn_blocking(opens).await.unwrap();
        play.stage.kill().await;
        starting = holds_the_host(play.stage, daemon);
        if daemon == RESTART_LIMIT {
            play.stage.host.clone_from(&host);
        }
        play.stage.spawn().await;
        for order in ["start", "recover"] {
            let order = json!({"do": order, "harness": "attnx"});
            play.stage.send(order).await;
        }
    }
    play.until("the message never failed", |play| {
        play.rows("end") == 1 && last_turn(play.stage) == FAILED
    })
    .await;
    let end = play.stage.newest("end");
    assert_eq!(end["not_started"], true, "{end}");
    assert_eq!((play.stored(), play.stage.agents().count()), (0, 0));
}

pub async fn on_a_host_record_it_cannot_read_on_stop(stage: &mut Stage) {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    says(&mut play, "the first", false).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    let reload = json!({"do": "launch", "harness": "attnx", "reason": "reload"});
    let (stop, socket, away) = holds_a_stop(&mut play, reload).await;
    says(&mut play, "the second", false).await;
    play.until("the message never waited", |play| play.stored() == 1)
        .await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    play.stage.holds_steps = true;
    play.attnx.end("answered");
    play.takes_a_step().await;
    play.stage.kill().await;
    drop(stop);
    std::fs::rename(&away, &socket).unwrap();

    let record = host_record_of(play.stage);
    let kept = std::fs::read(&record).unwrap();
    std::fs::remove_file(&record).unwrap();

    play.stage.held_steps.clear();
    play.stage.log.clear();
    play.stage.holds_steps = true;
    play.stage.again(None).await;
    play.takes_a_step().await;

    std::fs::write(&record, b"not json").unwrap();
    let mut first = play.stage.held_steps.remove(0);
    first.write_all(b"go\n").await.unwrap();
    play.takes_a_step().await;

    play.until("the stop never failed", |play| {
        refused_stops(play.stage) > 0
    })
    .await;
    play.until("the message never failed", |play| {
        play.rows("end") == 2
            && last_failure(play.stage) == Some("not_started".into())
            && last_turn(play.stage) == FAILED
            && play.stored() == 0
    })
    .await;
    are_back(&mut play, &["the second"]).await;

    play.stage.lets_steps_go().await;
    play.stage.holds_steps = false;
    std::fs::write(&record, &kept).unwrap();
}

pub async fn on_a_host_record_it_cannot_read_on_start_after_restart(stage: &mut Stage) {
    stage.sees_rests = true;
    let mut play = Play::launched(stage).await;
    says(&mut play, "the first", false).await;
    play.until("the run never began", |play| play.attnx.works())
        .await;
    play.attnx.end("answered");
    play.until("the run never ended", |play| play.rows("end") == 1)
        .await;
    let position = play.stage.position();
    assert!(play.stage.rests(position).await, "the daemon ended");
    play.stage.kill().await;

    let record = host_record_of(play.stage);
    let kept = std::fs::read(&record).unwrap();
    std::fs::write(&record, b"not json").unwrap();

    play.stage.again(None).await;
    says(&mut play, "the second", false).await;
    play.until("the start never failed", |play| {
        play.rows("end") == 2
            && last_failure(play.stage) == Some("not_started".into())
            && last_turn(play.stage) == FAILED
            && play.stored() == 0
    })
    .await;
    are_back(&mut play, &["the second"]).await;

    std::fs::write(&record, &kept).unwrap();
}

pub async fn standalone_say_after_failed_run_keeps_failure_and_allows_continue(stage: &mut Stage) {
    stage.sees_rests = true;
    stage.start().await;
    stage
        .tell(json!({"do": "launch", "harness": "codex", "reason": "start"}))
        .await;
    stage
        .tell(json!({"do": "deliver", "harness": "codex", "input": "fail-1", "text": "fail this"}))
        .await;
    while stage.running().is_none() {
        next(stage, "codex never started").await;
    }

    let reply_acp = async |stage: &mut Stage, line: Value| {
        let out = format!("{}\n", json!({"write": format!("{line}\n")}));
        stage
            .running()
            .expect("codex stopped")
            .says
            .write_all(out.as_bytes())
            .await
            .unwrap();
    };

    let mut seen = 0;
    let mut failed_prompt = false;
    while !(failed_prompt
        && rows_of(stage, "end") == 1
        && last_turn(stage) == FAILED
        && last_failure(stage) == Some("signed_out".into()))
    {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        if reads.is_empty() {
            next(stage, "waiting for codex failed prompt").await;
            continue;
        }
        seen += reads.len();
        for raw in reads {
            let Ok(msg) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            let id = msg["id"].clone();
            match msg["method"].as_str() {
                Some("initialize") => {
                    reply_acp(
                        stage,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "protocolVersion": 1,
                                "agentCapabilities": {"loadSession": true},
                                "agentInfo": {"name": "codex", "version": "1"}
                            }
                        }),
                    )
                    .await;
                }
                Some("session/new") => {
                    reply_acp(
                        stage,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {"sessionId": "codex-fail-1", "configOptions": []}
                        }),
                    )
                    .await;
                }
                Some("session/load" | "session/resume") => {
                    reply_acp(
                        stage,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {"configOptions": []}
                        }),
                    )
                    .await;
                }
                Some("session/prompt") => {
                    failed_prompt = true;
                    reply_acp(
                        stage,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": {"code": -32000, "message": "Authentication required"}
                        }),
                    )
                    .await;
                }
                _ => {}
            }
        }
    }
    let position = stage.position();
    assert!(stage.rests(position).await, "the daemon ended");

    let sent = stage
        .tell(json!({"do": "send", "harness": "codex", "text": "The retry is done."}))
        .await
        .expect("the daemon ended");
    assert_eq!(sent["gives"], json!(true), "{sent}");
    let position = stage.position();
    assert!(stage.rests(position).await, "the daemon ended");
    assert_eq!(
        last_turn(stage),
        FAILED,
        "standalone say cleared failed turn: {:?}",
        stage.step.said
    );
    assert_eq!(
        last_failure(stage),
        Some("signed_out".into()),
        "standalone say cleared failure kind: {:?}",
        stage.step.said
    );

    let continued = stage
        .tell(json!({"do": "continue", "harness": "codex"}))
        .await
        .expect("the daemon ended");
    assert!(
        continued["err"].is_null(),
        "continue after standalone say failed: {continued}"
    );
    let mut retried = false;
    while !(retried && last_turn(stage) == ENDED && last_failure(stage) == Some(Value::Null)) {
        let reads: Vec<String> = stage.running().unwrap().reads[seen..].to_vec();
        if reads.is_empty() {
            next(stage, "waiting for continued prompt").await;
            continue;
        }
        seen += reads.len();
        for raw in reads {
            let Ok(msg) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            if msg["method"].as_str() == Some("session/prompt") {
                retried = true;
                reply_acp(
                    stage,
                    json!({
                        "jsonrpc": "2.0",
                        "id": msg["id"],
                        "result": {"stopReason": "end_turn"}
                    }),
                )
                .await;
            }
        }
    }
}
