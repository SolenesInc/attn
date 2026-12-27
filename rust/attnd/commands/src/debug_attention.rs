use attn_foundation::config;
use attn_harness::attention::DECISION_LOG_FILE;
use attn_rt::golang::filepath;
use attn_rt::{clock, gojson};

use crate::debug::{JSON, TAIL, only_flags, text_flag};
use crate::debug_read::{cutoff, print_lines, read_lines, tail_lines};
use attnd_base::commands::debug_attention::Entry;

pub fn run(args: &[String]) {
    let command = "debug attention";
    let flags = only_flags(
        command,
        &[TAIL, text_flag("since"), text_flag("session"), JSON],
        args,
    );
    let cutoff = cutoff(command, flags.string("since"), clock::process().wall());
    let (session, raw) = (flags.string("session"), flags.bool("json"));
    let lines = read_lines(&filepath::join(&[&config::data_dir(), DECISION_LOG_FILE]));
    let shown: Vec<Vec<u8>> = lines
        .into_iter()
        .filter_map(|line| {
            let entry: Entry = gojson::read(&line)?;
            let too_old = cutoff.is_some_and(|cutoff| entry.at() < cutoff);
            if too_old || !entry.session.starts_with(session) {
                return None;
            }
            Some(match raw {
                true => line,
                false => entry.describe().into_bytes(),
            })
        })
        .collect();
    print_lines(tail_lines(&shown, flags.int("tail")));
}
