mod blocks;
mod boundary;
mod ghostty;
mod handover;
mod harness;
mod host;
mod input_queue;
mod outbox;
mod output_batch;
mod png_decoder;
mod probe_child;
mod process;
mod protocol;
mod queries;
mod quiesce;
mod segmenter;
mod session;
mod signals;
mod title;
mod wire;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use host::{Config, Host};

const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(45);

fn main() {
    let result = match std::env::args().nth(1).as_deref() {
        Some(probe_child::FLAG) => probe_child::run(),
        Some(handover::ADOPT_FLAG) => adopt(),
        Some(harness::FLAG) => harness_host(),
        _ => run(),
    };
    if let Err(error) = result {
        eprintln!("attn-pty-host: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args = parse_args(std::env::args().skip(1))?;
    Host::run(Config {
        daemon_instance_id: required(&args, "daemon-instance-id")?,
        artifact: required(&args, "generation")?,
        socket_path: required(&args, "socket-path")?,
        registry_dir: required(&args, "registry-dir")?,
        host_registry_path: required(&args, "host-registry-path")?,
        control_token: required(&args, "control-token")?,
        idle_timeout: idle_timeout(&args)?,
    })
}

fn harness_host() -> Result<(), String> {
    let args = parse_args(std::env::args().skip(2))?;
    harness::run(harness::Config {
        daemon_instance_id: required(&args, "daemon-instance-id")?,
        generation: required(&args, "generation")?,
        socket_path: required(&args, "socket-path")?,
        host_registry_path: required(&args, "host-registry-path")?,
        control_token: required(&args, "control-token")?,
        idle_timeout: idle_timeout(&args)?,
    })
}

fn adopt() -> Result<(), String> {
    let path = std::env::args()
        .nth(2)
        .map(PathBuf::from)
        .ok_or_else(|| format!("missing handoff path after {}", handover::ADOPT_FLAG))?;
    handover::arm_fallback(path.clone());
    let result = Host::adopt(&path);
    if let Err(error) = &result
        && handover::fallback_armed()
    {
        eprintln!("attn-pty-host: adopting {} failed: {error}", path.display());
        handover::fall_back(&path);
    }
    result
}

fn idle_timeout(args: &HashMap<String, String>) -> Result<Duration, String> {
    let Some(value) = args.get("idle-timeout-ms") else {
        return Ok(DEFAULT_IDLE_TIMEOUT);
    };
    value
        .parse::<u64>()
        .map(Duration::from_millis)
        .map_err(|error| format!("invalid --idle-timeout-ms {value}: {error}"))
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<HashMap<String, String>, String> {
    let mut values = HashMap::new();
    let mut args = args.peekable();
    while let Some(flag) = args.next() {
        let Some(name) = flag.strip_prefix("--") else {
            return Err(format!("unexpected argument {flag}"));
        };
        let Some(value) = args.next() else {
            return Err(format!("missing value for {flag}"));
        };
        if value.starts_with("--") {
            return Err(format!("missing value for {flag}"));
        }
        if values.insert(name.to_owned(), value).is_some() {
            return Err(format!("duplicate argument {flag}"));
        }
    }
    Ok(values)
}

fn required(args: &HashMap<String, String>, name: &str) -> Result<String, String> {
    args.get(name)
        .filter(|value| !value.trim().is_empty())
        .cloned()
        .ok_or_else(|| format!("missing --{name}"))
}
