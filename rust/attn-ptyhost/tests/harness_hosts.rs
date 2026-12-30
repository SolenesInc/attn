#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod world;

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use attn_machine::procreap::ReapOutcome;
use attn_ptyhost::harnesshost::{
    Agent, Builds, Config, Error, Exit, Finish, Host, Hosts, journal_path, read_exit,
    reap_data_dir, running_host_pids,
};
use attn_ptyhost::ptyhost::{Artifact, KeptArtifact};
use attn_rt::files::here;
use attn_rt::{CancelCtx, Lifetime};
use attn_test_programs::write_program;
use tempfile::TempDir;
use world::{pty_host, soon};

/// Ends the hosts of a data folder when its pipe closes: as a failed test drops it, or as the test's process dies.
struct Watcher(Child);

const END_HOSTS: &str = r#"read -r _
for entry in "$1"/harness-hosts/*/hosts/*.json; do
  pid=$(sed -n 's/.*"host_pid": *\([0-9][0-9]*\).*/\1/p' "$entry" 2>/dev/null)
  [ -n "$pid" ] && ps -ww -o args= -p "$pid" | grep -qF -- "$entry" || continue
  for agent in $(pgrep -P "$pid"); do kill -KILL "-$agent"; done
  kill "$pid"
done"#;

impl Watcher {
    fn new(data_root: &str) -> Watcher {
        let mut watch = Command::new("sh");
        watch.args(["-c", END_HOSTS, "sh", data_root]);
        let watch = watch.current_dir("/").process_group(0);
        Watcher(watch.stdin(Stdio::piped()).spawn().unwrap())
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

fn shipped() -> Builds {
    build(pty_host())
}

fn build(program: &str) -> Builds {
    let artifact = Artifact {
        id: "test".into(),
        path: program.into(),
    };
    Arc::new(move || {
        let (artifact, kept) = (artifact.clone(), Box::new(()));
        Box::pin(async { Ok(KeptArtifact { artifact, kept }) })
    })
}

struct World {
    _watcher: Watcher,
    dir: TempDir,
    cfg: Config,
    hosts: Hosts,
    ctx: CancelCtx,
}

impl World {
    fn new() -> World {
        let dir = tempfile::Builder::new()
            .prefix("hh")
            .tempdir_in("/tmp")
            .unwrap();
        let cfg = Config {
            data_root: dir.path().join("data").to_str().unwrap().into(),
            daemon_instance_id: "test".into(),
        };
        fs::create_dir_all(&cfg.data_root).unwrap();
        World {
            _watcher: Watcher::new(&cfg.data_root),
            hosts: Hosts::new(cfg.clone(), shipped(), Lifetime::new()),
            dir,
            cfg,
            ctx: CancelCtx::background(),
        }
    }

    fn agent(&self, id: &str, argv: &[&str]) -> Agent {
        Agent {
            id: id.into(),
            argv: argv.iter().map(|arg| arg.to_string()).collect(),
            env: vec![format!("PATH={}", std::env::var("PATH").unwrap())],
            cwd: self.cfg.data_root.clone(),
        }
    }

    async fn start(&self, id: &str, argv: &[&str]) -> Arc<Host> {
        let agent = self.agent(id, argv);
        let started = soon("an agent to start", self.hosts.start(&self.ctx, &agent)).await;
        started.unwrap().0
    }

    async fn write(&self, host: &Arc<Host>, agent: &str, seq: i64, line: &str) -> bool {
        let written = host.write(&self.ctx, agent, seq, line);
        soon("a write", written).await.unwrap()
    }

    fn fifo(&self, name: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        let name = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        path
    }

    async fn end(self) {
        self.hosts.close().await;
        for reaped in soon("the reaping", reap_data_dir(&self.cfg.data_root)).await {
            let ended = [ReapOutcome::Terminated, ReapOutcome::AlreadyGone];
            assert!(ended.contains(&reaped.outcome), "{reaped:?}");
        }
    }
}

/// Lines of the journal of one kind, without their times.
fn journal(host: &Host, agent: &str, kind: &str) -> Vec<String> {
    let journal = fs::read_to_string(journal_path(&host.agent_dir(agent))).unwrap();
    let lines = journal.lines().filter_map(|line| {
        let (found, rest) = line.split_once(' ')?;
        let text = rest.split_once(' ').map_or("", |(_, text)| text);
        (found == kind).then(|| text.to_string())
    });
    lines.collect()
}

async fn journaled(host: &Arc<Host>, agent: &str, kind: &str, text: &str) {
    let ctx = CancelCtx::background();
    let watch = host.watch(&ctx, agent).await.unwrap();
    while !journal(host, agent, kind)
        .iter()
        .any(|line| line.starts_with(text))
    {
        tokio::select! {
            () = soon("the journal to change", watch.woken()) => {}
            () = watch.lost() => panic!("the watch on the host was lost"),
        }
    }
}

/// Opens the pipe that a process of an agent holds, and returns what tells when every holder has ended.
async fn held(fifo: PathBuf) -> impl Future<Output = String> {
    let opened = tokio::task::spawn_blocking(move || {
        let mut from = BufReader::new(fs::File::open(fifo).unwrap());
        from.read_line(&mut String::new()).unwrap();
        from
    });
    let mut from = soon("a process to open its pipe", opened).await.unwrap();
    async {
        let ended = tokio::task::spawn_blocking(move || {
            let mut said = String::new();
            from.read_to_string(&mut said).unwrap();
            said
        });
        soon("the process to end", ended).await.unwrap()
    }
}

const WITH_CHILD: &str = r#"sh -c 'echo held; exec sleep 3600' >"$1" & exec cat"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_numbered_line_reaches_the_agent_once() {
    let w = World::new();
    let host = w.start("echo", &["cat"]).await;
    assert!(w.write(&host, "echo", 1, "first").await);
    assert!(!w.write(&host, "echo", 1, "first").await);
    assert!(w.write(&host, "echo", 2, "second <&>").await);
    journaled(&host, "echo", "<", "second").await;
    assert_eq!(journal(&host, "echo", ">"), ["1 first", "2 second <&>"]);
    assert_eq!(journal(&host, "echo", "<"), ["first", "second <&>"]);

    let again = w.start("echo", &["cat"]).await;
    assert!(Arc::ptr_eq(&host, &again));
    w.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_an_agent_wrote_before_a_read_of_its_output_is_in_the_journal_after_it() {
    let w = World::new();
    let script = r#"while read -r _; do cat "$2"; echo told >"$1"; done"#;
    let (fifo, lines) = (w.fifo("told"), w.dir.path().join("lines"));
    let half_of_what_a_pipe_holds = 32_000;
    fs::write(&lines, "\n".repeat(half_of_what_a_pipe_holds)).unwrap();
    let paths = [&fifo, &lines].map(|path| path.to_str().unwrap());
    let host = w
        .start("talks", &["sh", "-c", script, "sh", paths[0], paths[1]])
        .await;
    for said in 1..=10 {
        assert!(w.write(&host, "talks", said, "go").await);
        let from = fifo.clone();
        let told = tokio::task::spawn_blocking(move || fs::read_to_string(from).unwrap());
        assert_eq!(soon("the agent to tell", told).await.unwrap(), "told\n");
        let read = host.read_output(&w.ctx, "talks");
        soon("the read", read).await.unwrap();
        let journaled = journal(&host, "talks", "<").len();
        assert_eq!(journaled, said as usize * half_of_what_a_pipe_holds);
    }
    host.stop(&w.ctx, "talks").await.unwrap();
    journaled(&host, "talks", "x", "").await;
    assert_eq!(host.read_output(&w.ctx, "talks").await, Ok(()));
    w.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_that_start_together_share_one_host() {
    let w = World::new();
    let (a, b) = tokio::join!(w.start("a", &["cat"]), w.start("b", &["cat"]));
    assert_eq!(a.pid(), b.pid());
    let running = running_host_pids(&w.cfg.data_root).await;
    assert_eq!(running, Ok(vec![a.pid()]));
    w.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_failed_to_start_can_start_again() {
    let w = World::new();
    let missing = w.agent("retry", &["/nowhere/missing"]);
    let refused = w.hosts.start(&w.ctx, &missing).await.err().unwrap();
    assert!(matches!(refused, Error::Refused(_)), "{refused}");
    let host = w.start("retry", &["cat"]).await;
    w.write(&host, "retry", 1, "again").await;
    journaled(&host, "retry", "<", "again").await;
    w.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_outlives_the_daemon_that_started_it() {
    let w = World::new();
    let host = w.start("echo", &["cat"]).await;
    w.write(&host, "echo", 1, "before").await;
    journaled(&host, "echo", "<", "before").await;
    let watch = host.watch(&w.ctx, "echo").await.unwrap();
    w.hosts.close().await;
    soon("the watch to end", watch.lost()).await;

    let restarted = Hosts::new(w.cfg.clone(), shipped(), Lifetime::new());
    let found = restarted.find(host.incarnation()).await.unwrap();
    assert!(!w.write(&found, "echo", 1, "before").await);
    assert!(w.write(&found, "echo", 2, "after").await);
    journaled(&found, "echo", "<", "after").await;
    assert_eq!(journal(&found, "echo", "<"), ["before", "after"]);
    w.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_of_the_daemon_waits_for_no_host() {
    let mut w = World::new();
    let life = Lifetime::new();
    w.hosts = Hosts::new(w.cfg.clone(), shipped(), life.clone());
    let host = w.start("echo", &["cat"]).await;
    let watch = host.watch(&w.ctx, "echo").await.unwrap();
    life.end();
    soon("the lifetime to end", life.wait(|_| {})).await;
    soon("the watch to end", watch.lost()).await;
    assert!(host.alive().await);
    assert!(host.watch(&w.ctx, "echo").await.is_err());
    w.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_agent_takes_its_commands_with_it_and_leaves_its_exit() {
    let w = World::new();
    let fifo = w.fifo("child");
    let argv = ["sh", "-c", WITH_CHILD, "sh", fifo.to_str().unwrap()];
    let host = w.start("busy", &argv).await;
    let child = held(fifo).await;
    host.stop(&w.ctx, "busy").await.unwrap();
    child.await;
    journaled(&host, "busy", "x", "").await;
    here(|fs| read_exit(fs, &host.agent_dir("busy"))).unwrap();
    let late = host.write(&w.ctx, "busy", 1, "late").await.unwrap_err();
    assert!(late.is_agent_not_found(), "{late}");
    w.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_write_to_an_agent_that_is_stopped_says_so() {
    let w = World::new();
    let script = "dd bs=1 count=1 >/dev/null 2>&1 && echo stuck && exec sleep 3600";
    let host = w.start("deaf", &["sh", "-c", script]).await;
    let more_than_a_pipe_holds = "x".repeat(1 << 20);
    let writing = host.write(&w.ctx, "deaf", 1, &more_than_a_pipe_holds);
    let stopping = async {
        journaled(&host, "deaf", "<", "stuck").await;
        host.stop(&w.ctx, "deaf").await.unwrap();
    };
    let (written, ()) = soon("the stop", async { tokio::join!(writing, stopping) }).await;
    let refused = written.unwrap_err();
    assert!(refused.is_agent_stopping(), "{refused}");
    w.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finish_gives_the_agent_its_time_and_then_ends_it() {
    let w = World::new();
    let script = "trap 'echo term' TERM; echo ready; cat >/dev/null; echo stdin-end
        while :; do sleep 1 & wait $!; done";
    let host = w.start("stubborn", &["sh", "-c", script]).await;
    journaled(&host, "stubborn", "<", "ready").await;
    let how = Finish {
        grace: Duration::from_millis(300),
        kill: Duration::from_millis(300),
    };
    let asked = std::time::Instant::now();
    host.finish(&w.ctx, "stubborn", how).await.unwrap();
    journaled(&host, "stubborn", "x", "137").await;
    assert!(asked.elapsed() >= how.grace + how.kill);
    let said = journal(&host, "stubborn", "<");
    assert_eq!(said, ["ready", "stdin-end", "term"]);
    let exit = here(|fs| read_exit(fs, &host.agent_dir("stubborn"))).unwrap();
    assert_eq!(
        exit,
        Exit {
            code: 137,
            ..exit.clone()
        }
    );
    w.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reaped_host_is_gone_with_its_agents_and_their_journals_stay() {
    let w = World::new();
    let fifo = w.fifo("child");
    let argv = ["sh", "-c", WITH_CHILD, "sh", fifo.to_str().unwrap()];
    let host = w.start("busy", &argv).await;
    let child = held(fifo).await;
    let reaped = soon("the reaping", reap_data_dir(&w.cfg.data_root)).await;
    assert_eq!(reaped.len(), 1);
    assert_eq!(
        (reaped[0].outcome, reaped[0].pid),
        (ReapOutcome::Terminated, host.pid())
    );
    child.await;
    assert_eq!(running_host_pids(&w.cfg.data_root).await, Ok(vec![]));
    let late = host.write(&w.ctx, "busy", 1, "late").await;
    assert_eq!(late, Err(Error::Gone));

    let restarted = Hosts::new(w.cfg.clone(), shipped(), Lifetime::new());
    let found = restarted.find(host.incarnation()).await.unwrap();
    let watched = found.watch(&w.ctx, "busy").await;
    assert_eq!(watched.err(), Some(Error::Gone));
    assert!(fs::exists(journal_path(&found.agent_dir("busy"))).unwrap());

    let next = w.start("next", &["cat"]).await;
    assert_ne!(next.pid(), host.pid());
    w.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_is_killed_while_it_is_asked_is_gone() {
    let w = World::new();
    let host = w.start("busy", &["cat"]).await;
    assert_eq!(unsafe { libc::kill(host.pid(), libc::SIGSTOP) }, 0);
    let asked = {
        let (host, ctx) = (host.clone(), w.ctx.clone());
        tokio::spawn(async move { host.watch(&ctx, "busy").await.err() })
    };
    let answer = host.write(&w.ctx, "busy", 1, "late");
    let killed = async { assert_eq!(unsafe { libc::kill(host.pid(), libc::SIGKILL) }, 0) };
    let (answer, ()) = tokio::join!(answer, killed);
    assert_eq!(answer, Err(Error::Gone));
    assert_eq!(asked.await.unwrap(), Some(Error::Gone));
    w.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_ends_before_it_is_ready_says_how_and_where_its_log_is() {
    let mut w = World::new();
    let program = w.dir.path().join("host");
    write_program(&program, "#!/bin/sh\necho no luck\nexit 3\n", 0o700);
    let broken = build(program.to_str().unwrap());
    w.hosts = Hosts::new(w.cfg.clone(), broken, Lifetime::new());
    let agent = w.agent("a", &["cat"]);
    let failed = w.hosts.start(&w.ctx, &agent).await.err().unwrap();
    let log = format!("{}/harness-hosts/test/log/host.log", w.cfg.data_root);
    let why = "harness host exited before it was ready (exit status 3)";
    assert_eq!(failed.to_string(), format!("{why}; see {log}"));
    assert_eq!(fs::read_to_string(log).unwrap(), "no luck\n");
}
