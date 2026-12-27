//! The worktree that an instance was installed from.

use std::time::SystemTime;

use attn_foundation::config;
use attn_git::disk::{make_dirs, read, remove_file_if_any, rename, write};
use attn_rt::files::Fs;
use attn_rt::golang::{filepath, quote};
use attn_rt::{gojson, golang};
use serde::Serialize;

use crate::instance::{fatal, print_help, unknown_flag};
use attnd_base::commands::disk;
use attnd_base::commands::instance::Instance;
use attnd_base::commands::instance::app::output_of;
use attnd_base::outprintln;

gojson::from_json! {
    #[derive(Clone, PartialEq, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Origin {
        pub worktree: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        pub branch: String,
        pub recorded_at: String,
    }
}

gojson::to_json!(Origin);

impl Origin {
    pub fn read(fs: &Fs, data_dir: &str) -> Option<Origin> {
        let raw = read(fs, config::instance_origin_path(data_dir)).ok()?;
        let origin: Origin = gojson::parse(&raw).ok()?;
        Some(origin).filter(|origin| !origin.worktree.trim().is_empty())
    }

    fn write(&self, fs: &Fs, data_dir: &str) -> Result<(), String> {
        make_dirs(fs, data_dir, 0o700).map_err(|err| format!("create data dir: {err}"))?;
        let record = golang::json_indent(self).map_err(|err| err.to_string())? + "\n";
        let path = config::instance_origin_path(data_dir);
        let staged = format!("{path}.tmp");
        write(fs, &staged, record.as_bytes(), 0o600).map_err(|err| err.to_string())?;
        rename(fs, &staged, &path).map_err(|err| {
            let _ = remove_file_if_any(fs, &staged);
            err.to_string()
        })
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "a command is a process of its own, without the daemon's clock"
)]
pub fn run_set(args: &[String]) {
    let mut name = "";
    let mut worktree = "";
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--worktree" => {
                worktree = args
                    .next()
                    .unwrap_or_else(|| fatal("--worktree requires a directory"));
            }
            "-h" | "--help" => return print_help(),
            flag if flag.starts_with('-') => fatal(&unknown_flag("set-origin", flag)),
            second if !name.is_empty() => fatal(&format!(
                "set-origin takes a single instance name, got {} and {}",
                quote(name),
                quote(second)
            )),
            first => name = first,
        }
    }
    if name.is_empty() {
        fatal("set-origin requires an instance name (e.g. `attn instance set-origin agent7`)");
    }
    let name = config::normalize_instance_name(name).unwrap_or_else(|err| fatal(&err));
    if name.is_empty() {
        fatal("refusing to record an origin for the default (production) instance");
    }
    let here = || {
        filepath::working_dir()
            .unwrap_or_else(|err| fatal(&format!("getwd: {}", golang::text::os_error(&err))))
    };
    let worktree = match filepath::is_abs(worktree) {
        true => filepath::clean(worktree),
        false => filepath::join(&[&here(), worktree]),
    };

    let instance = Instance::named(&name);
    let origin = Origin {
        branch: branch_at(&worktree),
        worktree,
        recorded_at: golang::rfc3339(SystemTime::now()),
    };
    if let Err(err) = disk(|fs| origin.write(fs, &instance.data_dir)) {
        fatal(&format!("record origin: {err}"));
    }
    let branch = match origin.branch.as_str() {
        "" => String::new(),
        branch => format!(" ({branch})"),
    };
    outprintln!(
        "recorded origin for instance {name}: {}{branch}",
        origin.worktree
    );
}

/// Empty when the folder is in no repository, or on no branch.
fn branch_at(dir: &str) -> String {
    let branch = output_of("git", &["-C", dir, "rev-parse", "--abbrev-ref", "HEAD"]);
    let branch = branch.unwrap_or_default().trim().to_string();
    if branch == "HEAD" {
        return String::new();
    }
    branch
}
