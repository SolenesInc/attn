//! Opens the app of an instance.

use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::process::Stdio;

use attn_foundation::config;
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{filepath, url};
use attn_rt::process::std_command;

use super::analytics::exit;
use super::instance::AppAt;
use super::{disk, errprintln, instance_suffix, run_tool};
use crate::isolation;

/// `args` are all words after the program's name.
pub fn open_app(args: &[String]) {
    let cwd = filepath::working_dir().unwrap_or_else(|err| {
        errprintln!("error getting cwd: getwd: {}", os_error(&err));
        exit(1);
    });
    let named = args.iter().position(|arg| arg == "-s");
    let label = named.and_then(|at| args.get(at + 1)).map(String::as_str);
    let label = label
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| filepath::base(&cwd));
    let link = format!(
        "{}://spawn?cwd={}&label={}",
        config::deep_link_scheme(),
        url::query_escape(&cwd),
        url::query_escape(label)
    );
    if let Err(err) = launch_deep_link(&link) {
        errprintln!("error opening app: {err}");
        exit(1);
    }
}

fn launch_deep_link(link: &str) -> Result<(), String> {
    let instance = config::instance();
    let data_dir = config::data_dir_for_instance(&instance);
    disk(|fs| isolation::refuse_real_folders(fs, &[data_dir]))?;
    if cfg!(target_os = "macos") {
        AppAt::new(&instance, "").refuse_users()?;
        return run_tool("open", &[link]).map(drop);
    }
    launch_instance_app(&instance, &[link])
}

pub fn launch_instance_app(instance: &str, args: &[&str]) -> Result<(), String> {
    let executable = disk(|fs| config::app_executable_for_instance(fs, instance));
    if disk(|fs| fs.metadata(&executable)).is_err() {
        return Err(format!(
            "no app installed for instance {} at {executable} (run make install{})",
            config::instance_label(),
            instance_suffix(instance)
        ));
    }
    let data_dir = config::data_dir_for_instance(instance);
    disk(|fs| fs.create_dir_all(&data_dir, 0o755)).map_err(|err| {
        format!(
            "create {data_dir}: {}",
            PathError::new("mkdir", &data_dir, err)
        )
    })?;
    let path = filepath::join(&[&data_dir, "app.log"]);
    let mut how = OpenOptions::new();
    how.create(true).append(true).mode(0o644);
    let log = disk(|fs| fs.open(&how, &path))
        .map_err(|err| format!("open {path}: {}", PathError::new("open", &path, err)))?;
    let to_log = || {
        log.try_clone()
            .map(Stdio::from)
            .map_err(|err| os_error(&err))
    };
    let mut command = std_command(&executable);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(to_log()?)
        .stderr(to_log()?);
    unsafe {
        command.pre_exec(|| match libc::setsid() {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
    let started = command.spawn();
    started
        .map(drop)
        .map_err(|err| format!("fork/exec {executable}: {}", os_error(&err)))
}
