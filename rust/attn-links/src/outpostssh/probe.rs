use attn_network::enrollment::Status;
use attn_rt::golang::{quote, tolerant_text};
use attn_rt::{CancelCtx, gojson};

use super::command::run;
use super::{Client, Error};
use crate::bridge::Build;
use crate::process::Tool;

/// What a machine is and has, before attn installs anything there.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Probe {
    pub platform: String,
    pub build: Option<Build>,
    pub host_missing: bool,
    pub enrollment: Status,
    pub kill_user_processes: bool,
}

const LOGIND: [&str; 5] = [
    "get-property",
    "org.freedesktop.login1",
    "/org/freedesktop/login1",
    "org.freedesktop.login1.Manager",
    "KillUserProcesses",
];

gojson::from_json! {
    #[serde(rename_all = "camelCase")]
    struct Printed {
        version: String,
        source_fingerprint: String,
        protocol_version: String,
    }
}

/// Whether logind of this machine kills what a user started when the user's last session ends.
pub async fn kill_user_processes(ctx: &CancelCtx) -> Result<bool, Error> {
    let out = run(ctx, &Tool::new("busctl", LOGIND)).await;
    let out = out.map_err(|err| err.within("cannot read logind KillUserProcesses"))?;
    Ok(parse_kill_user_processes(&tolerant_text(&out))?)
}

fn parse_kill_user_processes(value: &str) -> Result<bool, String> {
    match value.trim() {
        "b false" => Ok(false),
        "b true" => Ok(true),
        other => Err(format!("cannot read logind KillUserProcesses: {other}")),
    }
}

impl Client {
    pub async fn probe(&self, ctx: &CancelCtx) -> Result<Probe, Error> {
        let script = self.locate()
            + r#"uname -sm; if [ -x "$target" ]; then "$target" --build-info-json | tr -d "\n"; echo; "$target" enrollment status --json 2>/dev/null | tr -d "\n"; echo; else echo missing; echo; fi; if [ -x "${target%/*}/attn-pty-host" ]; then echo present; else echo missing; fi; busctl "#
            + &LOGIND.join(" ");
        let out = self.run(ctx, &script).await?;
        Ok(read(&tolerant_text(&out))?)
    }
}

pub(super) fn read(out: &str) -> Result<Probe, String> {
    let lines: Vec<&str> = out.trim().split('\n').collect();
    let [system, build, status, host, logind] = lines[..] else {
        return Err(format!("unexpected outpost probe: {out}"));
    };
    let platform = match system {
        "Linux x86_64" => "linux/amd64",
        "Linux aarch64" | "Linux arm64" => "linux/arm64",
        other => {
            let other = quote(other);
            return Err(format!(
                "outpost platform {other} is unsupported; need Linux amd64 or arm64"
            ));
        }
    };
    if parse_kill_user_processes(logind)? {
        return Err("logind KillUserProcesses is on; outpost agents would die when ssh disconnects; turn KillUserProcesses off before adding this outpost".into());
    }
    let build = match build {
        "missing" => None,
        build => {
            let printed: Printed =
                gojson::parse(build.as_bytes()).map_err(|err| err.to_string())?;
            Some(Build {
                version: printed.version,
                source_fingerprint: printed.source_fingerprint,
                protocol_version: printed.protocol_version,
            })
        }
    };
    let enrollment = match status {
        "" => Status::default(),
        status => gojson::parse(status.as_bytes())
            .map_err(|err| format!("outpost enrollment status {}: {err}", quote(status)))?,
    };
    Ok(Probe {
        platform: platform.into(),
        build,
        host_missing: host == "missing",
        enrollment,
        kill_user_processes: false,
    })
}
