//! Stopping the app of an instance, by the pid that it wrote.

use attn_foundation::config;
use attn_machine::instance_args::instance_to_stop;

use crate::instance::{fatal, print_help, refusal};
use crate::is_help_arg;
use attnd_base::commands::instance::Instance;
use attnd_base::commands::instance::app::stop;
use attnd_base::outprintln;

pub fn run_stop(args: &[String]) {
    if args.iter().any(|arg| is_help_arg(arg)) {
        return print_help();
    }
    let stopped = instance_to_stop(&config::instance(), args)
        .map_err(|why| refusal("stop-app", why))
        .and_then(|name| {
            let instance = Instance::named(&name);
            stop(&instance)
        });
    match stopped {
        Ok(how) => outprintln!("  app      {how}"),
        Err(err) => fatal(&err),
    }
}
