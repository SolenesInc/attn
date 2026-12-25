use attn_foundation::config;
use attn_network::desktopentry::{self, Entry};
use attn_rt::golang::filepath;

use super::{Instance, exists, fatal, instance_from_flag};
use crate::commands::{block_on, disk, instance_suffix, outprintln};
use crate::isolation;

pub fn run_register(args: &[String]) {
    let Some(name) = instance_from_flag("register-scheme", args) else {
        return;
    };
    if !cfg!(target_os = "linux") {
        fatal(
            "register-scheme is Linux-only; on darwin the installed app bundle already carries the scheme",
        );
    }
    let instance = Instance::named(&name);
    let refused = instance
        .refuse_real()
        .and_then(|()| match instance.is_own_build() {
            true => Ok(()),
            false => refuse_real_mime_list(),
        });
    refused.unwrap_or_else(|err| fatal(&err));
    let entry = Entry {
        app_name: instance.app_name.clone(),
        exec: instance.app_executable.clone(),
        scheme: instance.deep_link_scheme.clone(),
    };
    let report = block_on(desktopentry::install(&entry)).unwrap_or_else(|err| fatal(&err));

    let scheme = &instance.deep_link_scheme;
    outprintln!(">>> Registered {scheme}:// for {}", instance.label);
    outprintln!("  entry    {}", report.path);
    outprintln!("  exec     {}", instance.app_executable);
    if !exists(&instance.app_executable) {
        outprintln!(
            "           ! nothing installed there yet; run make install{}",
            instance_suffix(&instance.name)
        );
    }
    if !report.ran.is_empty() {
        outprintln!("  database {}", report.ran.join(", "));
    }
    if !report.missing_tools.is_empty() {
        outprintln!(
            "  database ! {} missing (apt install desktop-file-utils xdg-utils); the entry is written, but {scheme}:// links from other apps will not reach {} until they run",
            report.missing_tools.join(" and "),
            instance.app_name
        );
    }
}

/// xdg-mime writes the user's list of handlers there, also when HOME is a scratch one.
fn refuse_real_mime_list() -> Result<(), String> {
    let config_home = config::env("XDG_CONFIG_HOME");
    if config_home.is_empty() {
        return Ok(());
    }
    let list = filepath::join(&[&config_home, "mimeapps.list"]);
    disk(|fs| isolation::refuse_app_folders(fs, &[list]))
}
