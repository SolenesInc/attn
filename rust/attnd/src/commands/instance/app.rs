//! Stopping the app of an instance, by the pid that it wrote.

use std::os::unix::process::parent_id;
use std::process::Stdio;
use std::time::{Duration, Instant};

use attn_foundation::config;
use attn_git::disk::{read_text, remove_file_if_any};
use attn_machine::run::start_error;
use attn_machine::supervise::exit_of;
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{duration_string, filepath, quote};
use attn_rt::process::std_command;

use super::{Instance, exists, fatal, print_help, unknown_flag};
use crate::commands::{disk, is_help_arg, outprintln, run_tool};
use crate::isolation;

const QUIT_WAIT: Duration = Duration::from_secs(15);
const SIGTERM_WAIT: Duration = Duration::from_secs(5);
const SIGKILL_WAIT: Duration = Duration::from_secs(2);
const POLL_INTERVAL: Duration = Duration::from_millis(50);

const MAC: bool = cfg!(target_os = "macos");

pub fn run_stop(args: &[String]) {
    if args.iter().any(|arg| is_help_arg(arg)) {
        return print_help();
    }
    let stopped = instance_to_stop(&config::instance(), args).and_then(|name| {
        let instance = Instance::named(&name);
        instance.refuse_real()?;
        refuse_users_app(&instance)?;
        stop(&instance)
    });
    match stopped {
        Ok(how) => outprintln!("  app      {how}"),
        Err(err) => fatal(&err),
    }
}

fn instance_to_stop(active: &str, args: &[String]) -> Result<String, String> {
    let (mut name, mut force) = (active, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--force" | "-f" => force = true,
            "--instance" => name = args.next().ok_or("--instance requires a value")?,
            _ => return Err(unknown_flag("stop-app", arg)),
        }
    }
    let name = config::normalize_instance_name(name)?;
    if name.is_empty() && !force {
        return Err(format!(
            "refusing to quit the default (production) instance's app, {}; pass --instance <name> to quit another instance's app, or --force to quit this one",
            config::app_path_for_instance("")
        ));
    }
    Ok(name)
}

/// macOS quits an app by its bundle identifier and opens one by its links. An app in a scratch HOME shares both with the
/// user's own.
pub fn refuse_users_app(instance: &Instance) -> Result<(), String> {
    if !MAC || instance.is_own_build() {
        return Ok(());
    }
    let home = isolation::account_home().unwrap_or_default();
    let app = format!("{}.app", instance.app_name);
    let places = [
        filepath::join(&[&home, "Applications", &app]),
        filepath::join(&["/Applications", &app]),
    ];
    match places.iter().find(|app| exists(app)) {
        Some(app) => Err(format!(
            "refusing to run: macOS would reach {app}, the user's own app, and this program is not released"
        )),
        None => Ok(()),
    }
}

pub fn pid_path(instance: &Instance) -> String {
    filepath::join(&[&instance.data_dir, "app.pid"])
}

/// What was done, in words for the user. A process that cannot be shown to be the app is never signalled.
pub fn stop(instance: &Instance) -> Result<String, String> {
    let pid_path = pid_path(instance);
    let text = match disk(|fs| read_text(fs, &pid_path)) {
        Ok(text) => text,
        Err(err) if err.not_found() => return stop_without_pid_file(instance, &pid_path),
        Err(err) => return Err(format!("could not read {pid_path}: {err}")),
    };
    let text = text.trim();
    let pid = text.parse().ok().filter(|pid: &i32| *pid > 0);
    let pid =
        pid.ok_or_else(|| format!("{pid_path} holds {}, not a pid; left alone", quote(text)))?;
    if [std::process::id(), parent_id()].contains(&pid.unsigned_abs()) {
        return Err(format!(
            "refusing to signal pid {pid}: it is this command's own process tree"
        ));
    }
    let app = AppProcess {
        instance,
        pid,
        pid_path: &pid_path,
    };
    match app.ownership() {
        Ownership::Gone => app.released(format!(
            "not running (pid {pid} is gone; removed stale {pid_path})"
        )),
        Ownership::Unidentified(why) => Err(app.unidentified("before the quit request", &why)),
        Ownership::Foreign(executable) => Err(format!(
            "pid {pid} is {executable}, not {}; left running",
            instance.app_executable
        )),
        Ownership::Ours => app.quit(),
    }
}

/// The app of an instance where an update finds it, which need not be where the instance's app goes.
pub struct AppAt(Instance);

impl AppAt {
    pub fn new(instance: &str, root: &str) -> AppAt {
        AppAt(Instance {
            app_path: root.into(),
            app_executable: disk(|fs| config::app_executable_in_tree(fs, root)),
            ..Instance::named(instance)
        })
    }

    pub fn refuse_users(&self) -> Result<(), String> {
        refuse_users_app(&self.0)
    }

    pub fn stop(&self) -> Result<String, String> {
        stop(&self.0)
    }

    /// Also true for a process that cannot be told from the app.
    pub fn is_running(&self) -> bool {
        let pid_path = pid_path(&self.0);
        let text = disk(|fs| read_text(fs, &pid_path)).unwrap_or_default();
        let pid = text.trim().parse().ok().filter(|pid: &i32| *pid > 0);
        pid.is_some_and(|pid| {
            let app = AppProcess {
                instance: &self.0,
                pid,
                pid_path: &pid_path,
            };
            matches!(
                app.ownership(),
                Ownership::Ours | Ownership::Unidentified(_)
            )
        })
    }
}

enum Ownership {
    Gone,
    Ours,
    Foreign(String),
    Unidentified(String),
}

struct AppProcess<'a> {
    instance: &'a Instance,
    pid: i32,
    pid_path: &'a str,
}

impl AppProcess<'_> {
    fn ownership(&self) -> Ownership {
        if is_gone(self.pid) {
            return Ownership::Gone;
        }
        match executable_of(self.pid) {
            Err(_) if is_gone(self.pid) => Ownership::Gone,
            Err(why) => Ownership::Unidentified(why),
            Ok(executable) if same_executable(&executable, &self.instance.app_executable) => {
                Ownership::Ours
            }
            Ok(executable) => Ownership::Foreign(executable),
        }
    }

    fn quit(&self) -> Result<String, String> {
        let pid = self.pid;
        if MAC {
            request_quit(&self.instance.bundle_id);
            if self.gone_within(QUIT_WAIT) {
                return self.released(format!("quit pid {pid}"));
            }
        }
        if self.left_its_pid("after the quit request")? {
            return self.released(format!("quit pid {pid} (it is another process now)"));
        }
        if let Err(err) = kill(pid, libc::SIGTERM) {
            if err.raw_os_error() == Some(libc::ESRCH) {
                return self.released(format!("not running (stale {})", self.pid_path));
            }
            return Err(format!("SIGTERM pid {pid} failed: {}", os_error(&err)));
        }
        if self.gone_within(SIGTERM_WAIT) {
            return self.released(format!("stopped pid {pid}"));
        }
        if self.left_its_pid("after SIGTERM")? {
            return self.released(format!("stopped pid {pid} (it is another process now)"));
        }
        let _ = kill(pid, libc::SIGKILL);
        if self.gone_within(SIGKILL_WAIT) {
            return self.released(format!("force-killed pid {pid} (did not exit on SIGTERM)"));
        }
        Err(format!(
            "pid {pid} survived SIGKILL; check it with `ps -p {pid}`"
        ))
    }

    fn left_its_pid(&self, stage: &str) -> Result<bool, String> {
        match self.ownership() {
            Ownership::Gone | Ownership::Foreign(_) => Ok(true),
            Ownership::Ours => Ok(false),
            Ownership::Unidentified(why) => Err(self.unidentified(stage, &why)),
        }
    }

    fn unidentified(&self, stage: &str, why: &str) -> String {
        let pid = self.pid;
        format!(
            "pid {pid} from {} is alive and could not be identified {stage} ({why}); left running — check it with `ps -p {pid}`",
            self.pid_path
        )
    }

    fn gone_within(&self, limit: Duration) -> bool {
        wait_until(limit, || is_gone(self.pid))
    }

    /// Removes the pid file of the process that is gone, unless a new app has written its own by now.
    fn released(&self, how: String) -> Result<String, String> {
        let (pid, path) = (self.pid, self.pid_path);
        let text = match disk(|fs| read_text(fs, path)) {
            Ok(text) => text,
            Err(err) if err.not_found() => return Ok(how),
            Err(err) => {
                return Err(format!(
                    "could not re-read {path} after stopping pid {pid}: {err}"
                ));
            }
        };
        let text = text.trim();
        if text != pid.to_string() {
            return Err(format!(
                "{path} names pid {text} now, not the {pid} that was just stopped: the app was relaunched; left alone"
            ));
        }
        disk(|fs| remove_file_if_any(fs, path)).map_err(|err| format!("remove {path}: {err}"))?;
        Ok(how)
    }
}

fn kill(pid: i32, signal: i32) -> std::io::Result<()> {
    match unsafe { libc::kill(pid, signal) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

fn is_gone(pid: i32) -> bool {
    kill(pid, 0).is_err_and(|err| err.raw_os_error() == Some(libc::ESRCH))
}

fn same_executable(a: &str, b: &str) -> bool {
    let resolved =
        |path: &str| disk(|fs| filepath::eval_symlinks(fs, path)).unwrap_or_else(|_| path.into());
    a == b || resolved(a) == resolved(b)
}

/// Only for a command that runs nothing else meanwhile.
#[allow(clippy::disallowed_methods)]
fn wait_until(limit: Duration, done: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if done() {
            return true;
        }
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

fn executable_of(pid: i32) -> Result<String, String> {
    if MAC {
        let named = output_of("ps", &["-ww", "-p", &pid.to_string(), "-o", "comm="])
            .map_err(|failed| format!("ps -p {pid}: {}", failed.why))?;
        return match named.trim() {
            "" => Err(format!("ps -p {pid} named no executable")),
            path => Ok(path.into()),
        };
    }
    let link = format!("/proc/{pid}/exe");
    let executable = disk(|fs| fs.read_link(&link)).map_err(|err| {
        let err = PathError::new("readlink", &link, err);
        format!("read {link}: {err}")
    })?;
    let executable = executable.to_string_lossy();
    let path = executable.strip_suffix(" (deleted)");
    Ok(path.unwrap_or(&executable).into())
}

fn request_quit(bundle_id: &str) {
    let script = format!("tell application id {} to quit", quote(bundle_id));
    let _ = run_tool("osascript", &["-e", &script]);
}

fn stop_without_pid_file(instance: &Instance, pid_path: &str) -> Result<String, String> {
    if !MAC {
        return Ok(format!("not running (no {pid_path})"));
    }
    let (app, bundle_id) = (&instance.app_path, &instance.bundle_id);
    if !exists(app) {
        return Ok(format!("not running (not installed, no {pid_path})"));
    }
    let running = is_app_running(bundle_id).map_err(|err| {
        format!(
            "{app} wrote no {pid_path} and LaunchServices would not say whether it runs ({err}); quit it yourself and re-run"
        )
    })?;
    if !running {
        return Ok(format!("not running (no {pid_path})"));
    }
    request_quit(bundle_id);
    if !wait_until(QUIT_WAIT, || is_app_running(bundle_id) == Ok(false)) {
        return Err(format!(
            "asked {bundle_id} to quit and it was still running {} later (it wrote no {pid_path} to wait on); quit it yourself and re-run",
            duration_string(QUIT_WAIT)
        ));
    }
    Ok(format!("quit {bundle_id}"))
}

/// The error osascript gives for a bundle id LaunchServices never registered, as a bundle that was never opened is. A
/// running app is registered, so that bundle runs nowhere.
const OSASCRIPT_UNKNOWN_APPLICATION: &str = "(-1728)";

fn is_app_running(bundle_id: &str) -> Result<bool, String> {
    let script = format!("application id {} is running", quote(bundle_id));
    match output_of("osascript", &["-e", &script]) {
        Ok(said) => Ok(said.trim() == "true"),
        Err(failed) if failed.stderr.contains(OSASCRIPT_UNKNOWN_APPLICATION) => Ok(false),
        Err(failed) => Err(failed.why),
    }
}

pub struct FailedTool {
    why: String,
    stderr: String,
}

/// Go's exec.Command(...).Output().
pub fn output_of(name: &str, args: &[&str]) -> Result<String, FailedTool> {
    let failed = |why| FailedTool {
        why,
        stderr: String::new(),
    };
    let mut tool = std_command(name);
    tool.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = tool
        .spawn()
        .map_err(|err| failed(start_error(name, &err)))?;
    let output = child
        .wait_with_output()
        .map_err(|err| failed(os_error(&err)))?;
    let why = exit_of(&Ok(output.status)).error;
    if why.is_empty() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    Err(FailedTool {
        why,
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::instance_to_stop;

    #[test]
    fn the_default_instances_app_is_stopped_only_by_force() {
        let cases: [(&str, &[&str], Option<&str>); 12] = [
            ("agent7", &[], Some("agent7")),
            ("", &["--instance", "Agent7"], Some("agent7")),
            ("", &[], None),
            ("default", &[], None),
            ("agent7", &["--instance", "default"], None),
            ("agent7", &["--instance", ""], None),
            ("", &["--force"], Some("")),
            ("default", &["-f"], Some("")),
            ("agent7", &["--instance", "", "--force"], Some("")),
            ("agent7", &["--nope"], None),
            ("agent7", &["--instance"], None),
            ("", &["--instance", "bad name"], None),
        ];
        for (active, args, want) in cases {
            let words: Vec<String> = args.iter().map(ToString::to_string).collect();
            let got = instance_to_stop(active, &words).ok();
            assert_eq!(got.as_deref(), want, "{args:?} with {active:?} active");
        }
    }
}
