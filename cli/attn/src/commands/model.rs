use super::send::{failed, read_sender_token, usage};
use super::support::{bool_flag, client, has_help_flag, or_dash, parse_flags, string_flag};
use super::{Run, Stop, print_compact_line, print_stdout};
use attn::go::flag::{Flag, FlagDefault, FlagSet};
use attn::go::{duration, tabwriter};
use attn_protocol::go_values::MODEL_CALL_LOG_NEWEST;
use attn_protocol::{
    ModelCall, ModelCallLogMessage, ModelCosts, ModelCostsMessage, NoticeRunCost,
    SenderModelCallMessage, SenderModelCallResult, TaskCost,
};
use serde::Deserialize;
use std::fmt::Write as _;
use std::io::{self, Read};

const RESULT_FIELD: &str = "sender_model_call_result";

pub const HELP: &str = r#"usage: attn model call --token-stdin
       attn model log [--since <duration>] [--task <task>] [--sender <name>] [--profile <name|id>] [--json]
       attn model costs [--days <n>] [--profile <name|id>] [--json]

call
Call a model through attn, as a program the user paired with attn send pair.
attn runs your instructions and input unchanged on a harness's model, with no
tool that reaches outside the call and no memory of other calls, and prints
the model's answer. It needs headless tasks on.

  --token-stdin  read the paired sender's token from the first line of stdin
                 and one JSON request from the rest

The request:

  {"purpose": "changelog-summary",
   "system": "Summarize the text in one line.",
   "input": "...",
   "limit_ms": 20000}

  purpose   a short label for the call, shown in attn's log
  system    the instructions: the model's system prompt
  input     the text the model answers. Required, not empty. Codex takes at
            most 1,048,576 characters
  limit_ms  how long to wait for the answer, in milliseconds. Required
  harness   optional: claude, codex, or opencode while
            opencode_terminal_enabled is on. Default: the model_calls.agent
            setting, or the harness for new sessions when that is empty
  tier      optional: light, standard or deep, resolved through the model
            tiers the user keeps for the harness
  model     optional: a model id. Name a tier or a model, not both. Default:
            the model_calls.model setting, or the standard tier when empty

The answer is one JSON line on stdout with exit 0:

  {"harness":"claude","model":"claude-sonnet-5-6","text":"...","model_ms":1180}

model_ms is the model's own time, absent when the harness does not report it.
When the call runs and fails, or passes limit_ms, the line has error instead
of text, and limit_ms when the limit passed; the command exits 1. A request
attn refuses before it runs, such as an unknown tier or a harness that is not
installed, prints one line on stderr and exits 1. A token attn does not know is
refused as attn send refuses it. Stopping the command ends the call.

log
List the newest 100 model calls attn made for the profile, newest first, or
with --since every call of that last stretch, up to 30 days: when each arrived, its task, the paired sender and its purpose for a
paired sender's call, the harness and model, how long the call took and the
model's own part of it, the tokens in and out, the cost, and how it ended:
answered, failed, limit or stopped. attn keeps no instructions, input or
answer, so the log has none.

A task names who made the call: classifier, session-title, session-activity,
attention-supervisor, session-instructions or paired-sender. COST is what the
harness reported, ~ before it when attn priced the tokens itself, and - when
neither could.

  --since <duration>    every call of this last stretch, such as 30m, 6h or
                        720h, instead of the newest 100
  --task <task>         only the calls of this task
  --sender <name>       only the calls of the paired sender with this name
  --profile <name|id>   the profile whose calls to list; the session's profile
                        inside attn, or the only profile
  --json                one JSON array of the calls, with task, sender and
                        purpose (paired-sender calls only), session_id (the
                        session the call was about), took_ms, model_ms (absent
                        when the harness did not report it), tokens_in,
                        tokens_out, cost_usd (absent when unpriced) and
                        usd_source: reported, priced or unpriced

costs
What attn's model calls cost over the last days, for the profile: one row for
each task, and for a paired sender's calls one row for each purpose, with the
calls, the tokens in and out, and the cost, costliest first. COST sums the
calls attn has a cost for, priced ones included, and * after it says some of
the calls have no price. While attention_supervisor is on, a second part
counts the runs the attention supervisor's notices started: how many, in how
many agents, their tokens and their cost. An agent may have needed those runs
anyway, so they are kept apart from the supervisor's own calls.

  --days <n>            the last n days, 1 to 30; default 7
  --profile <name|id>   the profile whose costs to sum, as for log
  --json                one JSON object: days; tasks, each with task,
                        purpose (paired-sender rows only), calls, tokens_in,
                        tokens_out, cost_usd and has_unpriced_usage; and,
                        while attention_supervisor is on, notice_runs with
                        runs, agents, tokens_in, tokens_out, cost_usd and
                        has_unpriced_usage
"#;

const USAGE: &str = "usage: attn model call --token-stdin
       attn model log [--since <duration>] [--task <task>] [--sender <name>] [--profile <name|id>] [--json]
       attn model costs [--days <n>] [--profile <name|id>] [--json]";

const COSTS_USAGE: &str = "usage: attn model costs [--days <n>] [--profile <name|id>] [--json]";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    purpose: String,
    system: String,
    input: String,
    limit_ms: i64,
    #[serde(default)]
    harness: Option<String>,
    #[serde(default)]
    tier: Option<attn_protocol::ModelTier>,
    #[serde(default)]
    model: Option<String>,
}

pub fn run(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    if args.is_empty() || has_help_flag(args) {
        print_stdout(HELP);
        return Ok(());
    }
    match args[0].as_str() {
        "call" => {
            run.path = "model call".to_string();
            call(run, &args[1..])
        }
        "log" => {
            run.path = "model log".to_string();
            log(run, &args[1..])
        }
        "costs" => {
            run.path = "model costs".to_string();
            costs(run, &args[1..])
        }
        other => {
            eprintln!("model: unknown command {other:?}");
            Err(usage(USAGE))
        }
    }
}

fn call(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    let mut flags = FlagSet::new("model call", &[bool_flag("token-stdin")]);
    let parsed = parse_flags(run, &mut flags, args);
    if parsed.is_err() || !flags.args().is_empty() {
        return Err(usage(USAGE));
    }
    if !flags.bool("token-stdin") {
        return Err(usage(
            "model call: --token-stdin is required; pipe in the token attn send pair printed, then the JSON request",
        ));
    }
    let token = read_sender_token("model call")?;
    let mut body = String::new();
    if let Err(error) = io::stdin().lock().read_to_string(&mut body) {
        eprintln!("model call: read the request from stdin: {error}");
        return Err(Stop(2));
    }
    let request: Request = match serde_json::from_str(&body) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("model call: the request after the token line is not valid: {error}");
            return Err(Stop(2));
        }
    };
    let mut message = SenderModelCallMessage::new();
    message.sender_token = token;
    message.purpose = request.purpose;
    message.system = request.system;
    message.input = request.input;
    message.limit_ms = request.limit_ms;
    message.harness = request.harness;
    message.tier = request.tier;
    message.model = request.model;
    let reply = client(run)
        .call_field(
            &message,
            RESULT_FIELD,
            "daemon returned no model call result",
        )
        .map_err(|error| failed(run, "model call", &error))?;
    let result: SenderModelCallResult = reply
        .value(RESULT_FIELD)
        .map_err(|error| failed(run, "model call", &error))?;
    let raw = reply
        .raw_field(&[RESULT_FIELD])
        .map_err(|error| failed(run, "model call", &error))?;
    print_compact_line(raw);
    if result.error.is_some() {
        return Err(Stop(1));
    }
    Ok(())
}

fn log(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    let mut flags = FlagSet::new(
        "model log",
        &[
            bool_flag("json"),
            Flag {
                name: "since",
                default: FlagDefault::Duration(0),
                usage: "",
            },
            string_flag("task"),
            string_flag("sender"),
            string_flag("profile"),
        ],
    );
    let parsed = parse_flags(run, &mut flags, args);
    let since = flags.duration("since");
    if parsed.is_err() || !flags.args().is_empty() || since < 0 {
        return Err(usage(
            "usage: attn model log [--since <duration>] [--task <task>] [--sender <name>] [--profile <name|id>] [--json]",
        ));
    }
    let mut message = ModelCallLogMessage::new();
    message.profile_id = Some(attn_protocol::ProfileRef::new(
        flags.string("profile").trim(),
    ));
    message.sender = Some(flags.string("sender").trim().to_string());
    message.task = Some(flags.string("task").trim().to_string());
    if since > 0 {
        message.window_ms = Some(since / 1_000_000);
    }
    let reply = client(run)
        .call(&message)
        .map_err(|error| failed(run, "model log", &error))?;
    if flags.bool("json") {
        let raw = reply
            .raw_field(&["model_calls"])
            .map_err(|error| failed(run, "model log", &error))?;
        print_compact_line(if raw == "null" { "[]" } else { raw });
        return Ok(());
    }
    let calls: Vec<ModelCall> = reply
        .value::<Option<Vec<ModelCall>>>("model_calls")
        .map_err(|error| failed(run, "model log", &error))?
        .unwrap_or_default();
    if calls.is_empty() {
        let stretch = if since > 0 {
            duration::format(since)
        } else {
            "30 days".to_string()
        };
        print_stdout(&format!("No model calls in the last {stretch}.\n"));
        return Ok(());
    }
    let mut table = String::from(
        "TIME\tTASK\tSENDER\tPURPOSE\tHARNESS\tMODEL\tTOOK\tMODEL TIME\tTOKENS IN\tTOKENS OUT\tCOST\tOUTCOME\n",
    );
    for call in &calls {
        let _ = writeln!(
            table,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            call.at,
            call.task,
            or_dash(call.sender.as_deref().unwrap_or_default()),
            or_dash(call.purpose.as_deref().unwrap_or_default()),
            or_dash(&call.harness),
            or_dash(&call.model),
            seconds(call.took_ms),
            call.model_ms.map_or_else(|| "-".to_string(), seconds),
            call.tokens_in,
            call.tokens_out,
            cost(call),
            call.outcome,
        );
    }
    print_stdout(&tabwriter::format(&table));
    if since == 0 && i64::try_from(calls.len()) == Ok(MODEL_CALL_LOG_NEWEST) {
        eprintln!(
            "The newest {MODEL_CALL_LOG_NEWEST} calls; --since <duration> lists every call of that stretch."
        );
    }
    Ok(())
}

fn costs(run: &mut Run<'_>, args: &[String]) -> Result<(), Stop> {
    let mut flags = FlagSet::new(
        "model costs",
        &[
            bool_flag("json"),
            Flag {
                name: "days",
                default: FlagDefault::Int(7),
                usage: "",
            },
            string_flag("profile"),
        ],
    );
    if parse_flags(run, &mut flags, args).is_err() || !flags.args().is_empty() {
        return Err(usage(COSTS_USAGE));
    }
    let mut message = ModelCostsMessage::new();
    message.days = flags.int("days");
    message.profile_id = Some(attn_protocol::ProfileRef::new(
        flags.string("profile").trim(),
    ));
    let reply = client(run)
        .call(&message)
        .map_err(|error| failed(run, "model costs", &error))?;
    if flags.bool("json") {
        let raw = reply
            .raw_field(&["model_costs"])
            .map_err(|error| failed(run, "model costs", &error))?;
        print_compact_line(raw);
        return Ok(());
    }
    let costs: ModelCosts = reply
        .value("model_costs")
        .map_err(|error| failed(run, "model costs", &error))?;
    print_stdout(&costs_text(&costs));
    Ok(())
}

fn costs_text(costs: &ModelCosts) -> String {
    let stretch = match costs.days {
        1 => "day".to_string(),
        days => format!("{days} days"),
    };
    let mut out = String::new();
    if costs.tasks.is_empty() {
        let _ = writeln!(out, "No model calls in the last {stretch}.");
    } else {
        let _ = writeln!(out, "attn's model calls in the last {stretch}\n");
        let mut table = String::from("TASK\tPURPOSE\tCALLS\tTOKENS IN\tTOKENS OUT\tCOST\n");
        for task in &costs.tasks {
            let _ = writeln!(
                table,
                "{}\t{}\t{}\t{}\t{}\t{}",
                task.task,
                or_dash(task.purpose.as_deref().unwrap_or_default()),
                task.calls,
                task.tokens_in,
                task.tokens_out,
                dollars(task.cost_usd, task.has_unpriced_usage),
            );
        }
        out.push_str(&tabwriter::format(&table));
        if costs.tasks.iter().any(|t: &TaskCost| t.has_unpriced_usage) {
            out.push_str("* some of the calls have no price\n");
        }
    }
    if let Some(runs) = &costs.notice_runs {
        let _ = writeln!(
            out,
            "\nRuns the supervisor's notices started in the last {stretch}\n"
        );
        out.push_str(&notice_runs_text(runs));
    }
    out
}

fn notice_runs_text(runs: &NoticeRunCost) -> String {
    if runs.runs == 0 {
        return "No runs.\n".to_string();
    }
    let plural = |n: i64, one: &str, many: &str| {
        if n == 1 {
            format!("{n} {one}")
        } else {
            format!("{n} {many}")
        }
    };
    let mut out = format!(
        "{} in {}: {} tokens in, {} out, {}\n",
        plural(runs.runs, "run", "runs"),
        plural(runs.agents, "agent", "agents"),
        runs.tokens_in,
        runs.tokens_out,
        dollars(runs.cost_usd, runs.has_unpriced_usage),
    );
    if runs.has_unpriced_usage {
        out.push_str("* some of the runs have no known cost\n");
    }
    out.push_str("An agent may have needed these runs anyway.\n");
    out
}

fn dollars(usd: f64, unpriced: bool) -> String {
    format!("${usd:.4}{}", if unpriced { "*" } else { "" })
}

fn cost(call: &ModelCall) -> String {
    match (call.cost_usd, &call.usd_source) {
        (Some(usd), attn_protocol::ModelCallUsdSource::Priced) => format!("~${usd:.4}"),
        (Some(usd), _) => format!("${usd:.4}"),
        (None, _) => "-".to_string(),
    }
}

fn seconds(ms: i64) -> String {
    format!("{}.{}s", ms / 1000, ms % 1000 / 100)
}
