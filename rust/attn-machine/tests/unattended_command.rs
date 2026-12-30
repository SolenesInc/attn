#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

#[expect(
    dead_code,
    reason = "shared test world includes helpers used by other integration tests"
)]
mod world;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

use attn_machine::unattended_command::{
    CommandEnd, GRACE_TIMER, LIMIT_TIMER, OUTPUT_KEPT, UnattendedCommand, read_output,
    run_unattended,
};
use attn_rt::Clock;
use attn_rt::files::here;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;
use world::{soon, step_clock};

const HOUR: Duration = Duration::from_secs(60 * 60);

struct Place {
    dir: TempDir,
}

impl Place {
    fn new() -> Place {
        let dir = tempfile::tempdir().unwrap();
        Place { dir }
    }

    fn output(&self) -> PathBuf {
        self.dir.path().join("output").join("run")
    }

    fn command(&self, run: &str) -> UnattendedCommand {
        UnattendedCommand {
            dir: self.dir.path().to_str().unwrap().into(),
            env: None,
            run: run.into(),
            limit: HOUR,
            output: self.output(),
        }
    }

    async fn run(&self, run: &str) -> CommandEnd {
        let (clock, stop) = (Clock::default(), CancellationToken::new());
        let ended = run_unattended(&clock, &stop, self.command(run));
        soon("the command", ended).await.unwrap()
    }

    fn printed(&self) -> String {
        let read = here(|fs| read_output(fs, &self.output(), 2 * OUTPUT_KEPT));
        read.unwrap().unwrap_or_default()
    }

    /// Waits until the command printed the line, and answers with what follows it on that line.
    async fn said(&self, line: &str) -> String {
        let said = async {
            loop {
                let printed = self.printed();
                let mut lines = printed.split_inclusive('\n');
                let found = lines.find_map(|said| said.strip_prefix(line)?.strip_suffix('\n'));
                if let Some(rest) = found {
                    return rest.to_string();
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        soon("a line of the command", said).await
    }
}

async fn gone(pid: &str) {
    let pid: i32 = pid.trim().parse().unwrap();
    let ended = async {
        while unsafe { libc::kill(pid, 0) } == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    soon("the process to end", ended).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_ends_with_its_exit_code_at_the_first_line_that_fails() {
    for (run, end, printed) in [
        ("echo one\necho two >&2\necho three", 0, "one\ntwo\nthree\n"),
        ("echo one\n(exit 7)\necho never", 7, "one\n"),
        ("printf '\\033[31mred\\033[0m 1%%\\r100%%\\n'", 0, "100%\n"),
    ] {
        let place = Place::new();
        assert_eq!(place.run(run).await, CommandEnd::Exited(end), "{run}");
        assert_eq!(place.printed(), printed, "{run}");
        let mode = std::fs::metadata(place.output()).unwrap().permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_asks_somebody_fails_instead_of_waiting() {
    for run in ["read answer", "read answer < /dev/tty", "cat > /dev/tty"] {
        let place = Place::new();
        let ended = place.run(run).await;
        assert!(matches!(ended, CommandEnd::Exited(1..)), "{run}: {ended:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_command_left_behind_ends_with_it() {
    let place = Place::new();
    let ended = place.run("sleep 1000 &\necho left $!").await;
    assert_eq!(ended, CommandEnd::Exited(0));
    gone(&place.said("left ").await).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_output_keeps_its_end() {
    let place = Place::new();
    place.run("seq 1 200000\necho the end").await;
    let printed = place.printed();
    assert!(printed.starts_with("[attn left out the earlier output]\n"));
    assert!(printed.ends_with("\n199999\n200000\nthe end\n"));
    let size = std::fs::metadata(place.output()).unwrap().len() as usize;
    assert!(
        (OUTPUT_KEPT / 2..=2 * OUTPUT_KEPT).contains(&size),
        "{size}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_past_its_limit_ends_with_all_it_started() {
    let mut steps = step_clock().await;
    let place = Place::new();
    let (clock, stop) = (steps.clock(), CancellationToken::new());
    let run =
        "(trap '' TERM; echo stubborn $(sh -c 'echo $PPID'); while :; do sleep 1; done) &\nwait";
    let mut running = Box::pin(run_unattended(&clock, &stop, place.command(run)));
    let stubborn = tokio::select! {
        ended = &mut running => panic!("it ended by itself: {ended:?}"),
        pid = place.said("stubborn ") => pid,
    };
    let stepped = async {
        steps.armed(LIMIT_TIMER).await;
        steps.advance(HOUR).await;
        steps.armed(GRACE_TIMER).await;
        steps.advance(Duration::from_secs(5)).await;
    };
    let (ended, ()) = tokio::join!(soon("the command", running), stepped);
    assert_eq!(ended.unwrap(), CommandEnd::TimedOut);
    gone(&stubborn).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_command_may_clean_up() {
    let place = Place::new();
    let (clock, stop) = (Clock::default(), CancellationToken::new());
    let run = "sh -c 'trap \"sleep 0.2; echo cleaned; exit\" TERM; echo ready; while :; do sleep 0.05; done'";
    let running = run_unattended(&clock, &stop, place.command(run));
    let stopping = async {
        place.said("ready").await;
        stop.cancel();
    };
    let (ended, ()) = tokio::join!(soon("the command", running), stopping);
    assert_eq!(ended.unwrap(), CommandEnd::Stopped);
    assert!(place.printed().ends_with("\ncleaned\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_ends_with_the_process_that_ran_it() {
    let place = Place::new();
    let (clock, stop) = (Clock::default(), CancellationToken::new());
    let command = place.command("sleep 1000 &\necho child $!\nwait");
    let running = Box::pin(run_unattended(&clock, &stop, command));
    let child = tokio::select! {
        ended = running => panic!("it ended by itself: {ended:?}"),
        pid = place.said("child ") => pid,
    };
    gone(&child).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_will_not_stop_ends_also_when_the_process_that_stops_it_goes() {
    let mut steps = step_clock().await;
    let place = Place::new();
    let (clock, stop) = (steps.clock(), CancellationToken::new());
    let run = "trap '' TERM\n(while :; do sleep 1; done) &\necho stubborn $!\nwait";
    let running = Box::pin(run_unattended(&clock, &stop, place.command(run)));
    let stubborn = tokio::select! {
        ended = running => panic!("it ended by itself: {ended:?}"),
        pid = async {
            let pid = place.said("stubborn ").await;
            stop.cancel();
            steps.armed(GRACE_TIMER).await;
            pid
        } => pid,
    };
    gone(&stubborn).await;
}
