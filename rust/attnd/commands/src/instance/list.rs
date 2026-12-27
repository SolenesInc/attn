use std::collections::{BTreeSet, HashSet};
use std::time::Duration;

use attn_foundation::config;
use attn_machine::procreap::process_alive;
use attn_ptyhost::ptyhost::{host_registry_paths, read_host_registry};
use attn_ptyhost::ptyworker::{read_registry, registry_paths};
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::{equal_fold, to_lower};
use serde::Serialize;

use crate::client::socket_live;
use crate::instance::origin::Origin;
use crate::instance::{fatal, print_help, unknown_flag};
use crate::print_json;
use attnd_base::commands::disk;
use attnd_base::commands::instance::{Instance, exists};
use attnd_base::outprintln;

const SOCKET_ANSWERS_WITHIN: Duration = Duration::from_millis(500);

const MAC: bool = cfg!(target_os = "macos");

#[derive(Serialize)]
struct Listed {
    instances: Vec<Entry>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    instance: String,
    label: String,
    data_dir: String,
    app_path: String,
    app_local_data_dir: String,
    ws_port: String,
    active: bool,
    has_data: bool,
    has_app: bool,
    has_app_local_data: bool,
    daemon_running: bool,
    live_workers: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    origin: Option<Origin>,
}

impl Entry {
    pub fn of(instance: Instance, active: &str) -> Entry {
        Entry {
            active: instance.name == active,
            has_data: exists(&instance.data_dir),
            has_app: exists(&instance.app_path),
            has_app_local_data: exists(&instance.app_local_data),
            daemon_running: socket_live(&instance.socket, SOCKET_ANSWERS_WITHIN),
            live_workers: disk(|fs| count_live_workers(fs, &instance.data_dir)),
            origin: disk(|fs| Origin::read(fs, &instance.data_dir)),
            instance: instance.name,
            label: instance.label,
            data_dir: instance.data_dir,
            app_path: instance.app_path,
            app_local_data_dir: instance.app_local_data,
            ws_port: instance.ws_port,
        }
    }
}

fn count_live_workers(fs: &Fs, data_dir: &str) -> usize {
    let workers = registry_paths(fs, data_dir).into_iter();
    let workers = workers.filter_map(|path| Some(read_registry(fs, &path).ok()?.worker_pid));
    let hosts = host_registry_paths(fs, data_dir).into_iter();
    let hosts = hosts.filter_map(|path| Some(read_host_registry(fs, &path).ok()?.host_pid));
    let live: HashSet<i32> = workers
        .chain(hosts)
        .filter(|pid| process_alive(fs, *pid))
        .collect();
    live.len()
}

pub fn run(args: &[String]) {
    let mut as_json = false;
    for arg in args {
        match arg.as_str() {
            "--json" => as_json = true,
            "-h" | "--help" => return print_help(),
            _ => fatal(&format!(
                "{} for `attn instance list`",
                unknown_flag("list", arg)
            )),
        }
    }
    let Some(home) = config::user_home_dir() else {
        fatal("cannot resolve home directory: $HOME is not defined");
    };
    let names = disk(|fs| known_instances(fs, &home));
    let instances = names.iter().map(|name| Instance::named(name));
    let active = config::instance();
    if as_json {
        let instances = instances.map(|instance| Entry::of(instance, &active));
        return print_json(&Listed {
            instances: instances.collect(),
        });
    }

    print_row(["", "INSTANCE", "PORT", "DATA", "APPDATA", "APP", "ORIGIN"]);
    for instance in instances {
        let or_dash = |path: &str, yes| if exists(path) { yes } else { "—" };
        let origin = disk(|fs| Origin::read(fs, &instance.data_dir));
        let worktree = origin
            .as_ref()
            .map(|origin| filepath::base(&origin.worktree));
        print_row([
            if instance.name == active { "* " } else { "  " },
            &instance.label,
            &instance.ws_port,
            or_dash(&instance.data_dir, "yes"),
            or_dash(&instance.app_local_data, "yes"),
            or_dash(&instance.app_path, "installed"),
            worktree.unwrap_or("—"),
        ]);
    }
    outprintln!("\n* = active (ATTN_INSTANCE)");
}

fn print_row([marker, name, port, data, app_data, app, origin]: [&str; 7]) {
    outprintln!("{marker:<3} {name:<16} {port:<7} {data:<9} {app_data:<9} {app:<11} {origin}");
}

/// The default instance, and each one that left a data folder, an app or an app's data.
fn known_instances(fs: &Fs, home: &str) -> BTreeSet<String> {
    let mut known = BTreeSet::from([String::new()]);
    for (name, is_dir) in entries_of(fs, home) {
        if let Some(instance) = name.strip_prefix(".attn-")
            && is_dir
            && config::validate_instance_name(instance).is_ok()
        {
            known.insert(to_lower(instance));
        }
    }
    known.extend(installed_app_instances(fs, home));
    known.extend(app_local_data_instances(fs));
    known
}

/// The names in a folder, each with whether it is a folder itself. None when it cannot be read.
fn entries_of(fs: &Fs, dir: &str) -> Vec<(String, bool)> {
    let entries = fs.read_dir(dir).unwrap_or_default().into_iter();
    let entries = entries.map(|entry| {
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        (entry.file_name().to_string_lossy().into_owned(), is_dir)
    });
    entries.collect()
}

fn installed_app_instances(fs: &Fs, home: &str) -> Vec<String> {
    let root = match MAC {
        true => filepath::join(&[home, "Applications"]),
        false => filepath::dir(&config::app_path_for_instance("")),
    };
    let installed = entries_of(fs, &root).into_iter().filter_map(|(name, _)| {
        let app = if MAC {
            name.strip_suffix(".app")?
        } else {
            let tree = filepath::join(&[&root, &name]);
            let executable = config::app_executable_in_tree(fs, &tree);
            fs.metadata(executable).ok()?;
            &name
        };
        if equal_fold(app, &config::app_name_for_instance("")) {
            return Some(String::new());
        }
        let instance = to_lower(app).strip_prefix("attn-")?.to_string();
        config::validate_instance_name(&instance).ok()?;
        Some(instance)
    });
    installed.collect()
}

fn app_local_data_instances(fs: &Fs) -> Vec<String> {
    let root = filepath::dir(&config::app_local_data_dir_for_instance(""));
    let bundle = config::bundle_identifier_for_instance("");
    let left = entries_of(fs, &root)
        .into_iter()
        .filter_map(|(name, is_dir)| {
            let rest = name.strip_prefix(&bundle).filter(|_| is_dir)?;
            if rest.is_empty() {
                return Some(String::new());
            }
            let instance = rest.strip_prefix('.')?;
            config::validate_instance_name(instance).ok()?;
            Some(to_lower(instance))
        });
    left.collect()
}
