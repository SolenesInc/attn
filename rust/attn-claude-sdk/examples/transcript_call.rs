//! Runs one transcript case that internal/sdkparity/portdriver placed on disk, and prints what the calls did.

use std::io::{self, Read, Write};
use std::path::Path;

use attn_claude_sdk::claudesdk::transcripts::{
    ForkCopyOptions, SubagentCopyHost, SubagentCopyOptions, UsageStatsOptions,
    copy_subagents_for_fork, copy_transcript_for_fork, read_usage_stats,
};
use attn_rt::files::{self, Fs};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Call {
    call: String,
    options: Box<RawValue>,
    root: String,
    source: Vec<u8>,
    refuse: Vec<String>,
    lose: Vec<String>,
    now: String,
    time_zone: String,
}

#[derive(Default, Serialize)]
struct Done {
    result: Option<Box<RawValue>>,
    failed: bool,
    output: Vec<u8>,
    created: Vec<Created>,
    warnings: Vec<String>,
}

#[derive(Serialize)]
struct Created {
    folder: String,
    name: String,
    content: Vec<u8>,
}

struct Host<'a> {
    call: &'a Call,
    done: &'a mut Done,
}

impl SubagentCopyHost for Host<'_> {
    fn create_file(&mut self, fs: &Fs, folder: &Path, name: &str, content: &str) -> io::Result<()> {
        if self.call.refuse.iter().any(|refused| refused == name) {
            return Err(io::Error::from_raw_os_error(libc::EACCES));
        }
        self.done.created.push(Created {
            folder: folder.to_string_lossy().into_owned(),
            name: name.to_string(),
            content: content.as_bytes().to_vec(),
        });
        if self.call.lose.iter().any(|lost| lost == name) {
            return Ok(());
        }
        fs.write(folder.join(name), content, 0o600)
    }

    fn warn(&mut self, message: String) {
        self.done.warnings.push(message);
    }
}

fn options<T: DeserializeOwned>(call: &Call) -> io::Result<T> {
    Ok(serde_json::from_str(call.options.get())?)
}

fn settle<T: Serialize>(done: &mut Done, result: io::Result<T>) -> io::Result<()> {
    match result {
        Ok(result) => done.result = Some(serde_json::value::to_raw_value(&result)?),
        Err(_) => done.failed = true,
    }
    Ok(())
}

fn run(fs: &Fs, call: &Call) -> io::Result<Done> {
    let mut done = Done::default();
    match call.call.as_str() {
        "copyTranscriptForFork" => {
            let o: ForkCopyOptions = options(call)?;
            let mut output = Vec::new();
            let result = copy_transcript_for_fork(&call.source[..], &mut output, o);
            done.output = output;
            settle(&mut done, result)?;
        }
        "copySubagentsForFork" => {
            let o: SubagentCopyOptions = options(call)?;
            let mut host = Host {
                call,
                done: &mut done,
            };
            copy_subagents_for_fork(fs, &o, &mut host);
        }
        "readUsageStats" => {
            let o: UsageStatsOptions = options(call)?;
            let zone = match call.time_zone.as_str() {
                "" => jiff::tz::TimeZone::UTC,
                name => jiff::tz::TimeZone::get(name).map_err(io::Error::other)?,
            };
            let now: jiff::Timestamp = call.now.parse().map_err(io::Error::other)?;
            let result =
                read_usage_stats(fs, Path::new(&call.root), &now.to_zoned_datetime(zone), &o);
            settle(&mut done, result)?;
        }
        other => {
            return Err(io::Error::other(format!(
                "no transcript case calls {other}"
            )));
        }
    }
    Ok(done)
}

#[expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
fn main() -> io::Result<()> {
    let mut input = Vec::new();
    io::stdin().read_to_end(&mut input)?;
    let call: Call = serde_json::from_slice(&input)?;
    let done = files::here(|fs| run(fs, &call))?;
    io::stdout().write_all(&serde_json::to_vec(&done)?)
}
