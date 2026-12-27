use attn_network::desktopentry;
use attn_network::desktopentry::Entry;

use crate::instance::{fatal, instance_from_flag};
use crate::instance_suffix;
use attnd_base::commands::block_on;
use attnd_base::commands::instance::{Instance, exists};
use attnd_base::outprintln;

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
