//! Puts a new build in the place of the installed one and starts it, while the daemon that asked for it is down. The old
//! build comes back when the new one does not start.

use std::io::ErrorKind;
use std::process::Stdio;

use attn::go::flag::{Flag, FlagDefault, FlagError, FlagSet};
use attn_foundation::config;
use attn_git::disk::remove_all;
use attn_links::outpostbuild::HOST_BINARY;
use attn_links::selfupdate::{
    BUNDLE_NAME, Failure, Kind, exchange_paths, install_staged, write_failure, write_restart_marker,
};
use attn_machine::run::start_error;
use attn_rt::golang::filepath;
use attn_rt::golang::text::os_error;
use attn_rt::process::std_command;
use attn_rt::{CancelCtx, pausepoint};

use super::instance::AppAt;
use super::outpost_install::{remove_if_there, rename, replace_keeping_previous};
use super::{block_on, disk, errprint, errprintln, tool_output};
use crate::{isolation, pausepoints};

const LOOSE_BINARIES: [&str; 3] = [HOST_BINARY, "attnd", "attn"];

struct Apply {
    run: String,
    kind: String,
    /// Where the new build is.
    dir: String,
    /// What the new build takes the place of.
    root: String,
    instance: String,
    data_dir: String,
    staged: bool,
}

pub fn run(args: &[String]) {
    let apply = parse(args);
    let refused =
        disk(|fs| config::validate_session_home(fs)).and_then(|()| apply.refuse_users_install());
    if let Err(err) = refused {
        errprintln!("{err}");
        std::process::exit(1);
    }
    let applied = apply.execute();
    pausepoint::at_blocking(pausepoints::UPDATE_APPLY_FINISHED);
    if let Err(err) = applied {
        errprintln!("{err}");
        std::process::exit(1);
    }
}

fn parse(args: &[String]) -> Apply {
    let text = |name| Flag {
        name,
        default: FlagDefault::String(""),
        usage: "",
    };
    let mut flags = FlagSet::new(
        "_update-apply",
        &[
            text("run"),
            text("kind"),
            text("dir"),
            text("root"),
            text("instance"),
            Flag {
                name: "staged",
                default: FlagDefault::Bool(false),
                usage: "",
            },
            Flag {
                usage: "ignored: an older daemon still passes the installed app shell",
                ..text("app")
            },
        ],
    );
    if let Err(err) = flags.parse(args) {
        errprint!("{}", flags.output());
        std::process::exit(if err == FlagError::Help { 0 } else { 2 });
    }
    let value = |name| flags.string(name).to_string();
    Apply {
        run: value("run"),
        kind: value("kind"),
        dir: value("dir"),
        root: value("root"),
        instance: value("instance"),
        data_dir: config::data_dir(),
        staged: flags.bool("staged"),
    }
}

impl Apply {
    fn refuse_users_install(&self) -> Result<(), String> {
        let folders = [
            config::data_dir_for_instance(&self.instance),
            self.root.clone(),
            self.dir.clone(),
        ];
        let programs = [
            // make install-staged installs here, whatever the root is.
            config::app_path_for_instance(&self.instance),
            self.root.clone(),
            self.dir.clone(),
        ];
        disk(|fs| {
            isolation::refuse_real_folders(fs, &folders)?;
            isolation::refuse_installed_programs(fs, &programs)
        })?;
        self.app().refuse_users()
    }

    fn app(&self) -> AppAt {
        AppAt::new(&self.instance, &self.root)
    }

    fn execute(&self) -> Result<(), String> {
        let reason = "attn is restarting to apply an update";
        disk(|fs| write_restart_marker(fs, &self.data_dir, reason))
            .map_err(|err| self.fail(format!("could not write the restart marker: {err}")))?;
        let app_was_running = !self.staged || self.app().is_running();
        let mut build = InstalledBuild::of(self);
        build.keep_old().map_err(|err| self.fail(err))?;
        if let Err(err) = build.replace() {
            return self.roll_back(&build, app_was_running, &err);
        }
        if let Err((ended, output)) = start_daemon(&build.daemon()) {
            return self.roll_back(&build, app_was_running, &format!("{ended}: {output}"));
        }
        if let Err(err) = build.discard_old() {
            errprintln!("could not remove the old install: {err}");
        }
        self.relaunch_app(app_was_running);
        Ok(())
    }

    /// Leaves the cause for the daemon that starts next, and gives it back.
    fn fail(&self, cause: String) -> String {
        let failure = Failure {
            run: self.run.clone(),
            cause,
        };
        if let Err(err) = disk(|fs| write_failure(fs, &self.data_dir, &failure)) {
            errprintln!("could not record the failure: {err}");
        }
        failure.cause
    }

    fn roll_back(
        &self,
        build: &InstalledBuild<'_>,
        app_was_running: bool,
        cause: &str,
    ) -> Result<(), String> {
        let failure = self.fail(format!(
            "the new build did not start, so attn went back to the old one: {cause}"
        ));
        build.restore_old().map_err(|err| {
            self.fail(format!(
                "{failure}; restoring the old install also failed: {err}"
            ))
        })?;
        start_daemon(&build.daemon()).map_err(|(_, output)| {
            self.fail(format!(
                "{failure}; the old build then did not start either: {output}. Restore a database backup with attn db restore"
            ))
        })?;
        self.relaunch_app(app_was_running);
        Err(failure)
    }

    fn relaunch_app(&self, app_was_running: bool) {
        let app = disk(|fs| config::app_executable_in_tree(fs, &self.root));
        if !app_was_running || disk(|fs| fs.metadata(&app)).is_err() {
            return;
        }
        let (name, args): (&str, &[&str]) = match (cfg!(target_os = "macos"), &self.instance[..]) {
            (false, _) => ("setsid", &[&app]),
            (true, "") => ("open", &[&self.root]),
            (true, _) => ("open", &["-g", "--env", "MAC_APP_QUIET=1", &self.root]),
        };
        let mut open = std_command(name);
        open.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Err(err) = open.spawn() {
            errprintln!("could not reopen the app: {}", start_error(name, &err));
        }
    }
}

/// An error is how the command ended, and what it printed.
fn start_daemon(daemon: &str) -> Result<(), (String, String)> {
    let ran = tool_output(daemon, &["daemon", "ensure"]);
    ran.ended
        .map_err(|ended| (ended, ran.output.trim().to_string()))
}

/// What is installed, in the shape that each kind of install has.
enum InstalledBuild<'a> {
    /// The app that make install puts together.
    Tree { apply: &'a Apply, previous: String },
    /// The bundle of a release.
    Bundle { apply: &'a Apply, exchanged: bool },
    /// The programs of a release, in a folder that also holds others.
    Loose { apply: &'a Apply },
}

impl InstalledBuild<'_> {
    fn of(apply: &Apply) -> InstalledBuild<'_> {
        if apply.kind == Kind::ReleaseApp.as_str() {
            return InstalledBuild::Bundle {
                apply,
                exchanged: false,
            };
        }
        if apply.kind == Kind::ReleaseBinary.as_str() {
            return InstalledBuild::Loose { apply };
        }
        let name = format!(".{}.previous", filepath::base(&apply.root));
        InstalledBuild::Tree {
            apply,
            previous: filepath::join(&[&filepath::dir(&apply.root), &name]),
        }
    }

    fn daemon(&self) -> String {
        match self {
            InstalledBuild::Tree { apply, .. } => config::app_daemon_binary_in_tree(&apply.root),
            InstalledBuild::Bundle { apply, .. } => {
                filepath::join(&[&apply.root, "Contents", "MacOS", "attnd"])
            }
            InstalledBuild::Loose { apply } => filepath::join(&[&apply.root, "attnd"]),
        }
    }

    fn keep_old(&self) -> Result<(), String> {
        match self {
            InstalledBuild::Bundle { .. } => Ok(()),
            InstalledBuild::Tree { apply, previous } => {
                remove_tree(previous)
                    .map_err(|err| format!("could not clear {previous}: {err}"))?;
                copy(&["-a", &apply.root, previous])
                    .map_err(|err| format!("could not keep the old install: {err}"))
            }
            InstalledBuild::Loose { apply } => {
                for name in LOOSE_BINARIES {
                    disk(|fs| remove_if_there(fs, &previous_of(apply, name)))
                        .map_err(|err| format!("could not clear the old copy of {name}: {err}"))?;
                }
                Ok(())
            }
        }
    }

    fn replace(&mut self) -> Result<(), String> {
        match self {
            InstalledBuild::Tree { apply, .. } => {
                let background = CancelCtx::background();
                block_on(install_staged(&background, &apply.dir, &apply.instance))
            }
            InstalledBuild::Bundle { apply, exchanged } => {
                apply
                    .app()
                    .stop()
                    .map_err(|err| format!("could not quit the app: {err}"))?;
                exchange_bundles(apply)
                    .map_err(|err| format!("could not swap in the new app: {err}"))?;
                *exchanged = true;
                Ok(())
            }
            InstalledBuild::Loose { apply } => {
                let replaced = replace_loose_binaries(apply);
                for name in LOOSE_BINARIES {
                    let _ = disk(|fs| remove_if_there(fs, &new_of(apply, name)));
                }
                replaced
            }
        }
    }

    fn restore_old(&self) -> Result<(), String> {
        match self {
            InstalledBuild::Tree { apply, previous } => {
                remove_tree(&apply.root)?;
                disk(|fs| rename(fs, previous, &apply.root))
            }
            InstalledBuild::Bundle {
                exchanged: false, ..
            } => Ok(()),
            InstalledBuild::Bundle { apply, .. } => exchange_bundles(apply),
            InstalledBuild::Loose { apply } => {
                for name in LOOSE_BINARIES {
                    let previous = previous_of(apply, name);
                    // A program that was not replaced has no earlier copy.
                    match disk(|fs| fs.symlink_metadata(&previous)) {
                        Err(err) if err.kind() == ErrorKind::NotFound => {}
                        _ => disk(|fs| rename(fs, &previous, &installed(apply, name)))?,
                    }
                }
                Ok(())
            }
        }
    }

    fn discard_old(&self) -> Result<(), String> {
        match self {
            InstalledBuild::Tree { previous, .. } => remove_tree(previous),
            InstalledBuild::Bundle { apply, .. } => remove_tree(&apply.dir),
            InstalledBuild::Loose { apply } => {
                for name in LOOSE_BINARIES {
                    disk(|fs| remove_if_there(fs, &previous_of(apply, name)))
                        .map_err(|err| err.to_string())?;
                }
                remove_tree(&apply.dir)
            }
        }
    }
}

fn exchange_bundles(apply: &Apply) -> Result<(), String> {
    let staged = filepath::join(&[&apply.dir, BUNDLE_NAME]);
    disk(|fs| exchange_paths(fs, &staged, &apply.root)).map_err(|err| os_error(&err))
}

fn installed(apply: &Apply, name: &str) -> String {
    filepath::join(&[&apply.root, name])
}

fn previous_of(apply: &Apply, name: &str) -> String {
    installed(apply, name) + ".previous"
}

fn new_of(apply: &Apply, name: &str) -> String {
    installed(apply, name) + ".new"
}

/// All are copied beside the old ones before the first is replaced.
fn replace_loose_binaries(apply: &Apply) -> Result<(), String> {
    for name in LOOSE_BINARIES {
        copy(&[&filepath::join(&[&apply.dir, name]), &new_of(apply, name)])
            .map_err(|err| format!("could not copy {name} into {}: {err}", apply.root))?;
    }
    for name in LOOSE_BINARIES {
        disk(|fs| replace_keeping_previous(fs, &new_of(apply, name), &installed(apply, name)))?;
    }
    Ok(())
}

fn copy(args: &[&str]) -> Result<(), String> {
    let ran = tool_output("cp", args);
    ran.ended
        .map_err(|ended| format!("{ended}: {}", ran.output.trim()))
}

fn remove_tree(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Ok(());
    }
    disk(|fs| remove_all(fs, path)).map_err(|err| err.to_string())
}
