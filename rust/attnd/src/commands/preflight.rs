//! `attnd preflight`: checks the active instance before an agent starts on it, and prints what is wrong.

use attn::go::flag::{Flag, FlagDefault, FlagSet};
use attn_adapters::builtinfacts;
use attn_foundation::config::trimmed_env;
use attn_links::preflight::{self, Options, Report, ResolvedValue, STATUS_FAIL, STATUS_WARN};
use attn_rt::CancelCtx;

use super::analytics::{OnFlagError, exit, parse_flags};
use super::output::{write_stderr, write_stdout};
use super::{block_on, errprintln, outprint, try_print_json};
use crate::isolation;

const HELP: &str = "usage: attn preflight [options]

Diagnose the active instance without changing it. The command exits non-zero
when a required tool, writable path, route, daemon, or protocol check fails.

options:
  --agent <name>   agent launch to check (ATTN_AGENT when unset; one of them is required)
  --model <name>   model pin to check (ATTN_MODEL, then agent default)
  --effort <level> effort pin to check (ATTN_EFFORT, then harness default)
                  the harness reports its levels in Settings
  --app-path <path> packaged app to check (defaults to the selected instance app)
  --json           emit the stable machine-readable report
";

enum Asked {
    Help,
    Checks { opts: Options, json: bool },
}

pub fn run(args: &[String]) {
    let (opts, json) = match parse(args) {
        Ok(Asked::Help) => return write_stdout(HELP.as_bytes()),
        Ok(Asked::Checks { opts, json }) => (opts, json),
        Err(err) => {
            errprintln!("preflight: {err}");
            write_stderr(HELP.as_bytes());
            exit(2);
        }
    };
    if let Err(err) = isolation::refuse_unnamed_port() {
        errprintln!("preflight: {err}");
        exit(1);
    }
    let report = block_on(preflight::run(&CancelCtx::background(), &opts));
    if !json {
        outprint!("{}", as_text(&report));
    } else if let Err(err) = try_print_json(&report) {
        errprintln!("preflight: encode result: {err}");
        exit(1);
    }
    if !report.ok() {
        exit(1);
    }
}

fn parse(args: &[String]) -> Result<Asked, String> {
    let defaults = ["ATTN_AGENT", "ATTN_MODEL", "ATTN_EFFORT"].map(trimmed_env);
    let [agent, model, effort] = &defaults;
    let flag = |name, default, usage| Flag {
        name,
        default,
        usage,
    };
    let (text, off) = (FlagDefault::String, FlagDefault::Bool(false));
    let mut flags = FlagSet::new(
        "preflight",
        &[
            flag("agent", text(agent), "agent launch to check"),
            flag("model", text(model), "model pin to check"),
            flag(
                "effort",
                text(effort),
                "effort pin to check; the harness reports its levels in Settings",
            ),
            flag(
                "app-path",
                text(""),
                "packaged app whose bundled CLI/protocol should be checked",
            ),
            flag("json", off, "emit the stable JSON report"),
            flag("help", off, "show help"),
            flag("h", off, "show help"),
        ],
    );
    parse_flags(&mut flags, args, OnFlagError::Return).map_err(|err| err.to_string())?;
    if !flags.args().is_empty() {
        return Err(format!("unexpected arguments: {}", flags.args().join(" ")));
    }
    if flags.bool("help") || flags.bool("h") {
        return Ok(Asked::Help);
    }
    if flags.string("agent").trim().is_empty() {
        let mut harnesses = builtinfacts::ids();
        harnesses.sort();
        return Err(format!(
            "name the harness to check with --agent or ATTN_AGENT: one of {}",
            harnesses.join(", ")
        ));
    }
    let source = |name, default: &str| {
        let source = match default {
            _ if flags.is_set(name) => "explicit",
            "" => "agent_default",
            _ => "environment",
        };
        source.to_string()
    };
    let opts = Options {
        agent: flags.string("agent").into(),
        agent_source: source("agent", agent),
        model: flags.string("model").into(),
        model_source: source("model", model),
        effort: flags.string("effort").into(),
        effort_source: source("effort", effort),
        app_path: flags.string("app-path").into(),
        ..Options::default()
    };
    let json = flags.bool("json");
    Ok(Asked::Checks { opts, json })
}

fn as_text(report: &Report) -> String {
    let count = |status| {
        let checks = report.checks.iter();
        checks.filter(|check| check.status == status).count()
    };
    let (routing, launch) = (&report.routing, &report.launch);
    let mut text = format!(
        "attn preflight: {} ({} failed, {} warnings)\ninstance: {}  socket={}  port={}\nlaunch: agent={} model={} effort={}\n\n",
        report.status.to_uppercase(),
        count(STATUS_FAIL),
        count(STATUS_WARN),
        routing.label,
        routing.socket,
        routing.ws_port,
        shown(&launch.agent),
        shown(&launch.model),
        shown(&launch.effort),
    );
    for check in &report.checks {
        let status = check.status.to_uppercase();
        text += &format!("{status:<4} {:<25} {}\n", check.name, check.summary);
        if !check.action.is_empty() {
            text += &format!("     action: {}\n", check.action);
        }
    }
    text
}

fn shown(value: &ResolvedValue) -> String {
    match &value.value[..] {
        "" => "agent-default".into(),
        text => format!("{text} ({})", value.source),
    }
}
