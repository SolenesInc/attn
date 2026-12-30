//! The port's side of an SDK parity run: it reads the run.json the node driver reads, drives the port through the
//! scenario against the run's claude, and writes the same channel files.

#![expect(
    clippy::disallowed_methods,
    reason = "standalone example binary runs outside the daemon runtime"
)]
#![expect(
    clippy::print_stderr,
    reason = "example binary reports errors to stderr"
)]

mod callbacks;
mod driver;
mod mcp;
mod scenario;
mod step;

use std::collections::BTreeMap;

use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Run {
    scenario: String,
    executable: String,
    cwd: String,
    api: String,
    #[serde(rename = "mcpServers")]
    mcp_servers: BTreeMap<String, serde_json::Value>,
    processes: String,
    out: String,
}

fn run() -> Result<(), String> {
    let path = std::env::args()
        .nth(1)
        .ok_or("usage: port_driver <run.json>")?;
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
    let run: Run = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    let text = std::fs::read(&run.scenario).map_err(|e| format!("{}: {e}", run.scenario))?;
    let scenario = serde_json::from_str(&String::from_utf8_lossy(&text))
        .map_err(|e| format!("{}: {e}", run.scenario))?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let host = driver::Host {
        executable: run.executable,
        cwd: run.cwd,
        env: std::env::vars().map(|(k, v)| format!("{k}={v}")).collect(),
        api: run.api,
        mcp_servers: run.mcp_servers,
        processes: run.processes,
    };
    let (channels, driven) = runtime.block_on(driver::drive(scenario, host));
    channels.write(&run.out).map_err(|e| e.to_string())?;
    driven
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
