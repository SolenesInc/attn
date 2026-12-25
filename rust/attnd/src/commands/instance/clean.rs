//! Ending what an instance runs, and removing what it left.

use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;

use attn_foundation::{config, keychain, unixsock};
use attn_git::disk::{make_dirs, remove_all};
use attn_links::outpostssh;
use attn_machine::daemonctl;
use attn_machine::procreap::{self, process_alive};
use attn_modules::plugins;
use attn_network::desktopentry;
use attn_ptyhost::{harnesshost, ptyhost, ptyworker};
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{filepath, quote};
use attn_rt::{CancelCtx, clock};

use super::app;
use super::{Instance, exists, fatal, print_help, unknown_flag};
use crate::commands::{block_on, disk, is_help_arg, outprintln, run_tool};

const KEEP_APP_FLAG: &str = "--keep-app";

#[derive(Debug, PartialEq)]
struct Plan {
    name: String,
    keep_app: bool,
}

pub fn run(args: &[String]) {
    if args.iter().any(|arg| is_help_arg(arg)) {
        return print_help();
    }
    let cleaned = plan(args).and_then(|plan| {
        let instance = Instance::named(&plan.name);
        instance.refuse_real()?;
        app::refuse_users_app(&instance)?;
        refuse_shared_places(&instance)?;
        refuse_copy(&instance.data_dir)?;
        clean(&instance, plan.keep_app)
    });
    cleaned.unwrap_or_else(|err| fatal(&err));
}

fn plan(args: &[String]) -> Result<Plan, String> {
    let (mut name, mut force, mut keep_app) = ("", false, false);
    for arg in args {
        match arg.as_str() {
            "--force" | "-f" => force = true,
            KEEP_APP_FLAG => keep_app = true,
            flag if flag.starts_with('-') => return Err(unknown_flag("clean", flag)),
            second if !name.is_empty() => {
                return Err(format!(
                    "clean takes a single instance name, got {} and {}",
                    quote(name),
                    quote(second)
                ));
            }
            first => name = first,
        }
    }
    if name.is_empty() {
        return Err("clean requires an instance name (e.g. `attn instance clean agent7`)".into());
    }
    let name = config::normalize_instance_name(name)?;
    if name.is_empty() && !force {
        return Err(format!(
            "refusing to clean the default (production) instance without --force; this removes {}, {} and {}",
            config::data_dir_for_instance(""),
            config::app_path_for_instance(""),
            config::app_local_data_dir_for_instance("")
        ));
    }
    Ok(Plan { name, keep_app })
}

/// Refuses while a clean would reach what the user's own instance of this name keeps outside every HOME.
fn refuse_shared_places(instance: &Instance) -> Result<(), String> {
    if instance.is_own_build() {
        return Ok(());
    }
    let label = &instance.label;
    let user = format!("/tmp/attn-{}", unsafe { libc::getuid() });
    let root = outpostssh::control_root();
    let resolved = |path: &str| {
        disk(|fs| config::canonical_runtime_path(fs, path)).map_err(|err| err.to_string())
    };
    if resolved(&root)? == resolved(&user)? {
        return Err(format!(
            "refusing to run: this would end the ssh connections of the user's own instance {label} in {root}, unless ATTN_HARNESS_DATA_DIR and ATTN_HARNESS_CONTROL_ROOT name other folders, and this program is not released"
        ));
    }
    let shares_keychain = config::env(config::TEST_KEYCHAIN_ENV).is_empty();
    if cfg!(target_os = "macos") && !instance.name.is_empty() && shares_keychain {
        return Err(format!(
            "refusing to run: {} is not set, so this would remove the browser key of the user's own instance {label} from the keychain, and this program is not released",
            config::TEST_KEYCHAIN_ENV
        ));
    }
    Ok(())
}

/// Refuses a folder that was copied from one whose daemon or terminals still run: its records name the processes of the
/// original.
pub fn refuse_copy(data_dir: &str) -> Result<(), String> {
    let refused = |pid: i32| {
        Err(format!(
            "refusing to run: {data_dir} is a copy, and this would end process {pid} of the folder it was copied from, and this program is not released"
        ))
    };
    let (daemon, workers) = disk(|fs| {
        let pid_path = filepath::join(&[data_dir, "attn.pid"]);
        let said = fs.read_to_string(&pid_path).unwrap_or_default();
        let daemon: Option<i32> = said.trim().parse().ok().filter(|pid| *pid > 0);
        let daemon =
            daemon.filter(|pid| process_alive(fs, *pid) && !daemonctl::is_held(fs, &pid_path));
        let workers = ptyworker::record_paths(fs, data_dir).into_iter();
        let workers = workers.filter_map(|path| {
            let pid = ptyworker::read_registry(fs, &path).ok()?.worker_pid;
            process_alive(fs, pid).then(|| (pid, ptyworker::started_registry_path(&path)))
        });
        (daemon, workers.collect::<Vec<_>>())
    });
    if let Some(pid) = daemon
        && block_on(ptyworker::process_has_arg(pid, "daemon"))
    {
        return refused(pid);
    }
    for (pid, registry_path) in workers {
        if !block_on(ptyworker::process_has_arg(pid, &registry_path)) {
            return refused(pid);
        }
    }
    Ok(())
}

fn clean(instance: &Instance, keep_app: bool) -> Result<(), String> {
    stop_and_remove(instance, keep_app)?;
    if !keep_app {
        return Ok(());
    }
    let (name, port) = (&instance.name, &instance.ws_port);
    if disk(|fs| config::keep_ws_port_for_instance(fs, name, port))? {
        outprintln!("  port     kept {port} for the kept app");
    }
    Ok(())
}

fn stop_and_remove(instance: &Instance, keep_app: bool) -> Result<(), String> {
    let data_dir = &instance.data_dir;
    outprintln!(">>> Cleaning instance {}", instance.label);

    let app = app::stop(instance).map_err(|err| {
        format!(
            "app not stopped: {err}; nothing was removed, since a live app rewrites {} as fast as it is deleted. Quit it and re-run; --force does not cover a live app",
            instance.app_local_data
        )
    })?;
    outprintln!("  app      {app}");
    let _no_app_starts = hold_app_lock(instance)?;
    refuse_relaunched_app(instance)?;

    outprintln!("  daemon   {}", stop_daemon(data_dir));
    let background = CancelCtx::background();
    block_on(outpostssh::exit_instance_masters(
        &background,
        &instance.label,
    ))
    .map_err(|err| err.to_string())?;
    stop_terminals(data_dir)?;
    let reaped = block_on(plugins::reap_runtime_processes(&clock::process(), data_dir));
    report_processes("plugins", "plugin", &reaped);
    refuse_relaunched_app(instance)?;

    if !keep_app {
        remove_app(instance)?;
    }
    let local_data = &instance.app_local_data;
    match exists(local_data) {
        true => {
            remove("app local data dir", local_data)?;
            outprintln!("  app data removed {local_data}");
        }
        false => outprintln!("  app data none ({local_data})"),
    }
    if let Err(err) = block_on(keychain::forget_instance_browser(&instance.name)) {
        outprintln!("  keychain ! the browser's key was left behind: {err}");
    }
    for sockets in unixsock::socket_dirs(data_dir) {
        if exists(&sockets) {
            remove("socket dir", &sockets)?;
            outprintln!("  sockets  removed {sockets}");
        }
    }
    match exists(data_dir) {
        true => {
            remove("data dir", data_dir)?;
            outprintln!("  data     removed {data_dir}");
        }
        false => outprintln!("  data     none ({data_dir})"),
    }
    if let Some(notebook) = instance.notebook.as_ref().filter(|path| exists(path)) {
        remove("Notebook", notebook)?;
        outprintln!("  notebook removed {notebook}");
    }
    outprintln!("Cleaned instance {}.", instance.label);
    Ok(())
}

fn remove(what: &str, path: &str) -> Result<(), String> {
    disk(|fs| remove_all(fs, path)).map_err(|err| format!("remove {what} {path}: {err}"))
}

/// Ends every terminal and agent under the data folder. An error means that one may still run.
pub fn stop_terminals(data_dir: &str) -> Result<(), String> {
    let workers = block_on(ptyworker::reap_data_dir(data_dir));
    report_workers(&workers);
    for worker in &workers {
        use ptyworker::ReapOutcome::{AlreadyGone, Removed};
        if !matches!(worker.outcome, Removed | AlreadyGone) {
            return Err(format!(
                "PTY worker for session {} (pid {}) was not stopped ({}): {}; instance data was preserved",
                worker.session_id,
                worker.worker_pid,
                worker.outcome.as_str(),
                or_nil(&worker.err)
            ));
        }
    }
    let hosts = block_on(ptyhost::reap_data_dir(data_dir));
    report_processes("pty hosts", "generation", &hosts);
    refuse_running("shared PTY host", &hosts)?;

    let hosts = block_on(harnesshost::reap_data_dir(data_dir));
    report_processes("harness hosts", "incarnation", &hosts);
    refuse_running("harness host", &hosts)?;
    let (pids, err) = match block_on(harnesshost::running_host_pids(data_dir)) {
        Ok(pids) => (pids, None),
        Err(err) => (Vec::new(), Some(err)),
    };
    if err.is_some() || !pids.is_empty() {
        return Err(format!(
            "harness hosts still run from {data_dir} with no registry to stop them through (pids {}, {}): their agents would be orphaned; instance data was preserved. Check each PID's command, stop it by PID, and re-run",
            list_of(&pids),
            or_nil(&err)
        ));
    }

    let pids = block_on(ptyhost::running_host_pids(data_dir)).map_err(|err| {
        format!(
            "could not check for shared PTY hosts still running from {data_dir}: {err}; instance data was preserved"
        )
    })?;
    if !pids.is_empty() {
        return Err(format!(
            "{} shared PTY host(s) still run from {data_dir} with no registry to stop them through (pids {}): their terminals and agents would be orphaned; instance data was preserved. Check each PID's command, stop it by PID, and re-run",
            pids.len(),
            list_of(&pids)
        ));
    }
    Ok(())
}

fn refuse_running(what: &str, reaped: &[procreap::ReapResult]) -> Result<(), String> {
    use procreap::ReapOutcome::{AlreadyGone, Terminated};
    let running =
        |result: &&procreap::ReapResult| !matches!(result.outcome, Terminated | AlreadyGone);
    match reaped.iter().find(running) {
        None => Ok(()),
        Some(result) => Err(format!(
            "{what} {} was not stopped ({}): {}; instance data was preserved",
            result.id,
            result.outcome.as_str(),
            or_nil(&result.err)
        )),
    }
}

fn or_nil(err: &Option<String>) -> &str {
    err.as_deref().unwrap_or("<nil>")
}

fn list_of(pids: &[i32]) -> String {
    let pids: Vec<String> = pids.iter().map(ToString::to_string).collect();
    format!("[{}]", pids.join(" "))
}

/// The processes that hold the terminals of a data folder and are alive.
pub fn running_terminal_runtimes(data_dir: &str) -> Vec<i32> {
    disk(|fs| {
        let hosts = ptyhost::host_registry_paths(fs, data_dir).into_iter();
        let hosts = hosts.filter_map(|path| {
            let entry = ptyhost::read_host_registry(fs, &path).ok()?;
            Some(entry.host_pid)
        });
        let workers = ptyworker::registry_paths(fs, data_dir).into_iter();
        let workers =
            workers.filter_map(|path| Some(ptyworker::read_registry(fs, &path).ok()?.worker_pid));
        let pids = hosts.chain(workers);
        pids.filter(|pid| process_alive(fs, *pid)).collect()
    })
}

fn remove_app(instance: &Instance) -> Result<(), String> {
    let app = &instance.app_path;
    if exists(app) {
        forget_in_launch_services(app);
        remove("app bundle", app)?;
        outprintln!("  app      removed {app}");
    } else {
        outprintln!("  app      not installed ({app})");
    }
    if let Some(entry) = &instance.desktop_entry {
        match block_on(desktopentry::remove(&instance.app_name)) {
            Err(err) => outprintln!("  scheme   {err}"),
            Ok(true) => outprintln!("  scheme   removed {entry}"),
            Ok(false) => outprintln!("  scheme   not registered ({entry})"),
        }
    }
    Ok(())
}

const LSREGISTER: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

fn forget_in_launch_services(app: &str) {
    if cfg!(target_os = "macos") && exists(LSREGISTER) {
        let _ = run_tool(LSREGISTER, &["-u", app]);
    }
}

fn refuse_relaunched_app(instance: &Instance) -> Result<(), String> {
    let pid_path = app::pid_path(instance);
    if !exists(&pid_path) {
        return Ok(());
    }
    Err(format!(
        "{pid_path} reappeared after the app was stopped: it has been relaunched; nothing was removed"
    ))
}

/// Keeps every app of the instance from starting until the file is dropped.
fn hold_app_lock(instance: &Instance) -> Result<File, String> {
    let path = &instance.app_lock;
    let dir = filepath::dir(path);
    disk(|fs| make_dirs(fs, &dir, 0o700))
        .map_err(|err| format!("create app lock dir {dir}: {err}"))?;
    let mut how = OpenOptions::new();
    how.read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600);
    let file = disk(|fs| fs.open(&how, path)).map_err(|err| {
        format!(
            "open app lock {path}: {}",
            PathError::new("open", path, err)
        )
    })?;
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let err = std::io::Error::last_os_error();
        return Err(format!(
            "{path} is held ({}): a {} app instance is running and holds it for as long as it lives; nothing was removed. Quit every one and re-run",
            os_error(&err),
            instance.label
        ));
    }
    Ok(file)
}

/// What became of the daemon, in words for the user.
fn stop_daemon(data_dir: &str) -> String {
    let pid_path = filepath::join(&[data_dir, "attn.pid"]);
    match block_on(daemonctl::stop(&pid_path, "instance_stop")) {
        Err(err) if err.contains("own process tree") => format!("skipped ({err})"),
        Err(err) => err,
        Ok(result) if !result.stopped => result.note,
        Ok(result) if result.forced => {
            format!("force-killed pid {} (did not exit on SIGTERM)", result.pid)
        }
        Ok(_) => "stopped".into(),
    }
}

/// Such as "2 removed, 1 failed", in the order given.
fn summary<O: Copy + PartialEq>(
    outcomes: impl Iterator<Item = O> + Clone,
    order: &[O],
    name: fn(O) -> &'static str,
) -> String {
    let counted = order.iter().map(|outcome| {
        let same = outcomes.clone().filter(|other| other == outcome);
        (same.count(), name(*outcome))
    });
    let counted = counted.filter(|(count, _)| *count > 0);
    let parts: Vec<String> = counted
        .map(|(count, name)| format!("{count} {name}"))
        .collect();
    parts.join(", ")
}

fn report_workers(results: &[ptyworker::ReapResult]) {
    use ptyworker::ReapOutcome;
    if results.is_empty() {
        return outprintln!("  workers  none registered");
    }
    let order = [
        ReapOutcome::Removed,
        ReapOutcome::Failed,
        ReapOutcome::AlreadyGone,
        ReapOutcome::Unidentified,
    ];
    let outcomes = results.iter().map(|result| result.outcome);
    outprintln!(
        "  workers  {} registered ({})",
        results.len(),
        summary(outcomes, &order, ReapOutcome::as_str)
    );
    for result in results {
        let (session, pid, err) = (&result.session_id, result.worker_pid, or_nil(&result.err));
        match result.outcome {
            ReapOutcome::Failed => outprintln!(
                "           ! session {session}: worker pid {pid} removal failed ({err}); left running"
            ),
            ReapOutcome::Unidentified => outprintln!(
                "           ! session {session}: pid {pid} could not be confirmed as its worker ({err}); left running — check it with `ps -p {pid}` and kill it yourself if it is stale"
            ),
            ReapOutcome::Removed | ReapOutcome::AlreadyGone => {}
        }
    }
}

fn report_processes(label: &str, noun: &str, results: &[procreap::ReapResult]) {
    use procreap::ReapOutcome;
    if results.is_empty() {
        return outprintln!("  {label:<8} none registered");
    }
    let order = [
        ReapOutcome::Terminated,
        ReapOutcome::Killed,
        ReapOutcome::AlreadyGone,
        ReapOutcome::Unidentified,
        ReapOutcome::Survived,
        ReapOutcome::Unreadable,
    ];
    let outcomes = results.iter().map(|result| result.outcome);
    outprintln!(
        "  {label:<8} {} registered ({})",
        results.len(),
        summary(outcomes, &order, ReapOutcome::as_str)
    );
    for result in results {
        let (id, pid, err) = (&result.id, result.pid, or_nil(&result.err));
        match result.outcome {
            ReapOutcome::Unidentified => outprintln!(
                "           ! {noun} {id}: pid {pid} could not be confirmed as its process ({err}); left running — check it with `ps -p {pid}` and kill it yourself if it is stale"
            ),
            ReapOutcome::Survived => {
                outprintln!("           ! {noun} {id}: pid {pid} survived SIGKILL ({err})");
            }
            ReapOutcome::Unreadable => outprintln!(
                "           ! record {id} could not be read ({err}); whatever it described was not reaped — check `ps` for stray {noun} processes"
            ),
            ReapOutcome::Terminated | ReapOutcome::Killed | ReapOutcome::AlreadyGone => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Plan, plan};

    #[test]
    fn a_clean_names_one_instance_and_the_default_one_only_by_force() {
        let cases: [(&[&str], Option<(&str, bool)>); 12] = [
            (&["agent7"], Some(("agent7", false))),
            (&["Agent7"], Some(("agent7", false))),
            (&["dev"], Some(("dev", false))),
            (&["agent7", "--force"], Some(("agent7", false))),
            (&["-f", "agent7"], Some(("agent7", false))),
            (&["agent7", "--keep-app"], Some(("agent7", true))),
            (&[], None),
            (&["default"], None),
            (&["default", "--force"], Some(("", false))),
            (&["--nope", "agent7"], None),
            (&["a", "b"], None),
            (&["bad name"], None),
        ];
        for (args, want) in cases {
            let words: Vec<String> = args.iter().map(ToString::to_string).collect();
            let want = want.map(|(name, keep_app)| Plan {
                name: name.into(),
                keep_app,
            });
            assert_eq!(plan(&words).ok(), want, "{args:?}");
        }
    }
}
