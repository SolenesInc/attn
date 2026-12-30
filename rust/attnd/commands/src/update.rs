//! `attnd update`: shows the update of this attn, starts one from a staged tree, or asks the user for one.

use std::io::{self, Write};
use std::time::{Duration, Instant};

use attn::go::flag::{Flag, FlagDefault, FlagSet};
use attn_links::selfupdate::display::{
    FollowView, Style, detect_follow_mode, status_text, stdout_columns,
};
use attn_links::selfupdate::{STEP_TIMEOUT_ENV, step_timeout_from_env};
use attn_protocol::{StageFleetMessage, UpdateRun};
use attn_rt::golang;
use attn_rt::golang::text::os_error;
use attn_rt::golang::{duration_string, filepath};

use crate::client::Client;
use crate::identity::current_session;
use crate::print_json;
use attnd_base::commands::output::write_stdout;
use attnd_base::{errprintln, outprint, outprintln};

pub const USAGE: &str = "usage: attn update status [--json]
       attn update request [--reason <text>] [--profile <name|id>]
       attn update start --staged <dir> [--without <outpost>]...
       attn update stage-fleet --build <json> --from-machine <id> --from-name <name> [--without <outpost>]...

status shows how attn was installed, the current build, what is available, and
the current update run. On an outpost, the home answers.

start installs the staged tree in <dir>, a checkout after make build-app, the
way the app's Update does: it stages every outpost but those named with
--without, then restarts attn on the new build and switches the outposts. On a
machine that dials its home, it stages the home and the home's outposts
instead, switches the home's binaries, and then restarts attn here; the home
restarts on the build at this machine's next dial and switches its outposts.
make install runs it. It prints the run's rows as they change, and exits 0
when the run is done, 1 when it failed, and 3 when this attn runs no such
update: no daemon answers, the daemon is an older build, the staged daemon is
the build it already runs (only the app changed), or this is a release
install. Then nothing changed, and make install installs the tree itself.

stage-fleet is what start runs at the home over ssh on a machine that dials
its home: the home stages the build on its outposts and switches them once it
restarts on that build. It prints JSON: the home's run, or the outpost
platforms whose binaries the home lacks, which the machine sends before it
asks again.

request asks the user to update attn. The user decides in the app; the asking
session gets an inbox notice when the update finishes. The request belongs to
the session's profile; outside a session with more than one profile, name one
with --profile.";

const NO_STAGED_UPDATE_EXIT: i32 = 3;

/// A status read is one socket round trip, and a row changes every few seconds at most.
const FOLLOW_INTERVAL: Duration = Duration::from_millis(250);

pub fn run(args: &[String]) {
    let Some((command, rest)) = args.split_first() else {
        refuse_usage();
    };
    match command.as_str() {
        "request" => request(rest),
        "start" => start(rest),
        "stage-fleet" => stage_fleet(rest),
        "status" => status(rest),
        _ => refuse_usage(),
    }
}

fn refuse_usage() -> ! {
    errprintln!("{USAGE}");
    std::process::exit(2)
}

fn fail(command: &str, why: impl std::fmt::Display) -> ! {
    errprintln!("attn update {command}: {why}");
    std::process::exit(1)
}

const fn text(name: &str) -> Flag<'_> {
    Flag {
        name,
        default: FlagDefault::String(""),
        usage: "",
    }
}

const WITHOUT: Flag<'_> = Flag {
    name: "without",
    default: FlagDefault::Repeated,
    usage: "",
};

fn parsed<'a>(flags: &[Flag<'a>], args: &[String]) -> FlagSet<'a> {
    let mut flags = FlagSet::new("", flags);
    if flags.parse(args).is_err() || !flags.args().is_empty() {
        refuse_usage();
    }
    flags
}

fn outposts_without(flags: &FlagSet<'_>) -> Vec<String> {
    let named = flags.repeated("without").iter();
    let named: Vec<String> = named.map(|name| name.trim().to_string()).collect();
    if named.iter().any(String::is_empty) {
        refuse_usage();
    }
    named
}

fn status(args: &[String]) {
    let json = Flag {
        name: "json",
        default: FlagDefault::Bool(false),
        usage: "",
    };
    let flags = parsed(&[json], args);
    let status = Client::new()
        .update_status()
        .unwrap_or_else(|err| fail("status", err));
    if flags.bool("json") {
        return print_json(&status);
    }
    outprint!("{}", status_text(&status, Style::detect_stdout()));
}

fn start(args: &[String]) {
    let flags = parsed(&[text("staged"), WITHOUT], args);
    let without = outposts_without(&flags);
    let staged = flags.string("staged");
    if staged.is_empty() {
        refuse_usage();
    }
    let dir = match filepath::is_abs(staged) {
        true => filepath::clean(staged),
        false => {
            let here = filepath::working_dir().unwrap_or_else(|err| {
                errprintln!("attn update start: getwd: {}", os_error(&err));
                std::process::exit(2)
            });
            filepath::join(&[&here, staged])
        }
    };
    let client = Client::new();
    let run = client
        .start_staged_update(&dir, &without)
        .unwrap_or_else(|err| {
            errprintln!("attn update start: attn here runs no staged update: {err}");
            std::process::exit(NO_STAGED_UPDATE_EXIT)
        });
    std::process::exit(follow(&client, run))
}

struct StdoutWriter;

impl Write for StdoutWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        write_stdout(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Prints the rows of a run as they change, until it ends. Returns what the process exits with.
fn follow(client: &Client, mut run: UpdateRun) -> i32 {
    let (style, live_tty, verbose) = detect_follow_mode();
    let mut view = FollowView::with_width(style, live_tty, verbose, stdout_columns());
    let mut out = StdoutWriter;
    let unanswered_limit = step_timeout_from_env();
    let mut unanswered_since: Option<Instant> = None;
    loop {
        if live_tty {
            view.set_term_width(stdout_columns());
        }
        let ended = match run.phase.as_str() {
            "done" => Some(0),
            "failed" => Some(1),
            _ => None,
        };
        if let Some(code) = ended {
            let _ = view.finish(&run, code, &mut out);
            return code;
        }
        let _ = view.render(&run, &mut out);
        wait_before_next_read();
        let status = match client.update_status_of(&run.id) {
            Ok(status) => status,
            Err(err) => {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "a command is a process of its own, without the daemon's clock"
                )]
                let since = *unanswered_since.get_or_insert_with(Instant::now);
                if since.elapsed() > unanswered_limit {
                    let msg = format!(
                        "attn has not answered for {} ({STEP_TIMEOUT_ENV}): {err}. The run's log is {}",
                        duration_string(unanswered_limit),
                        run.log_path
                    );
                    let _ = view.render_error(&msg, &mut out);
                    return 1;
                }
                continue;
            }
        };
        unanswered_since = None;
        match status.run {
            Some(now) if now.id == run.id => run = now,
            _ => {
                let msg = format!(
                    "attn no longer shows this update run; its log is {}",
                    run.log_path
                );
                let _ = view.render_error(&msg, &mut out);
                return 1;
            }
        }
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "CLI command sleeps in its own process outside the daemon runtime"
)]
fn wait_before_next_read() {
    std::thread::sleep(FOLLOW_INTERVAL);
}

fn stage_fleet(args: &[String]) {
    let flags = [
        text("build"),
        text("from-machine"),
        text("from-name"),
        WITHOUT,
    ];
    let flags = parsed(&flags, args);
    let without = outposts_without(&flags);
    let [build, from_machine, from_name] =
        ["build", "from-machine", "from-name"].map(|name| flags.string(name).to_string());
    if build.is_empty() || from_machine.is_empty() || from_name.is_empty() {
        refuse_usage();
    }
    let message = StageFleetMessage {
        build,
        from_machine,
        from_name,
        without_outposts: Some(without).filter(|without| !without.is_empty()),
        ..Default::default()
    };
    let result = Client::new()
        .stage_fleet(&message)
        .unwrap_or_else(|err| fail("stage-fleet", err));
    if let Ok(json) = golang::json(&result) {
        outprintln!("{json}");
    }
}

fn request(args: &[String]) {
    let flags = parsed(&[text("reason"), text("profile")], args);
    let client = Client::new();
    let caller = current_session(&client).unwrap_or_else(|err| fail("request", err));
    let asked = client.request_update(&caller, flags.string("profile"), flags.string("reason"));
    let asked = asked.unwrap_or_else(|err| fail("request", err));
    match asked.joined_run {
        Some(run) => outprintln!(
            "An update is already running (phase {}). You will get an inbox notice when it finishes.",
            run.phase
        ),
        None => outprintln!(
            "Asked the user to update attn. You will get an inbox notice when it finishes, or if the user declines."
        ),
    }
}
