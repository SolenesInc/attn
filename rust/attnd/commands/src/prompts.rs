//! `attnd prompts`: shows the prompts that are bundled in this program, and what they become for given inputs.

use attn_rt::golang::quote;
use attn_transcript::prompts::{Node, Recipient, SOURCE_FOLDER, Trace, builtin};

use crate::analytics::{
    UNKNOWN_COMMAND, UNKNOWN_FLAG, command_path, exit, record_usage_error, set_command_path_in,
};
use crate::{is_help_arg, stdout_error, try_print_json};
use attnd_base::commands::output::try_write_stdout;
use attnd_base::errprintln;

const HELP: &str = "usage: attn prompts <command>

Inspect the prompt composition bundled in this binary. These commands run
locally and do not contact a daemon or start an agent.

  list [--json]                         recipients and their covered events
  show <recipient> [--json]             all branches, sources, and inputs
  render <recipient> <event> [options]  composed text for a scenario
  explain <recipient> <event> [options] selected/skipped blocks and composed text

options:
  --set name=value  supply a declared input (repeat for different names)
  --json            include structured composition or render provenance

example:
  attn prompts explain session launch --set garden_available=true --set asks_enabled=true

The catalog covers launch, crew, delegation, automation, notifications, skills
and background model tasks. Caller-rendered inputs link to their producer
events. A preview does not establish what a harness received.
";

const NO_INPUT: &str = "--set requires name=value";

pub fn run(args: &[String]) {
    let Err(err) = execute(args) else {
        exit(0);
    };
    errprintln!("prompts: {err}");
    exit(2);
}

fn print(text: &str) -> Result<(), String> {
    try_write_stdout(text.as_bytes()).map_err(|err| stdout_error(&err))
}

fn execute(args: &[String]) -> Result<(), String> {
    let Some((command, args)) = args.split_first().filter(|(arg, _)| !is_help_arg(arg)) else {
        let _ = print(HELP);
        return Ok(());
    };
    set_command_path_in("prompts", command, &["list", "show", "render", "explain"]);
    let mut named: Vec<&str> = Vec::new();
    let mut inputs: Vec<(&str, &str)> = Vec::new();
    let mut json = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--set" => {
                let input = args.next().and_then(|input| input.split_once('='));
                let (name, value) = input.filter(|(name, _)| !name.is_empty()).ok_or(NO_INPUT)?;
                if inputs.iter().any(|(known, _)| *known == name) {
                    return Err(format!("input {name} was set twice"));
                }
                inputs.push((name, value));
            }
            arg if is_help_arg(arg) => {
                let _ = print(HELP);
                return Ok(());
            }
            arg if arg.starts_with('-') => {
                record_usage_error(&command_path(), UNKNOWN_FLAG);
                return Err(format!("unknown option {}", quote(arg)));
            }
            arg => named.push(arg),
        }
    }
    match command.as_str() {
        "list" => {
            if !named.is_empty() || !inputs.is_empty() {
                return Err("list takes no recipient or inputs".into());
            }
            list(json)
        }
        "show" => match named[..] {
            [recipient] if inputs.is_empty() => show(recipient, json),
            _ => Err("usage: attn prompts show <recipient> [--json]".into()),
        },
        "render" | "explain" => match named[..] {
            [recipient, event] => render(recipient, event, &inputs, json, command == "explain"),
            _ => Err(format!(
                "usage: attn prompts {command} <recipient> <event> [--set name=value] [--json]"
            )),
        },
        _ => {
            record_usage_error("prompts", UNKNOWN_COMMAND);
            Err(format!(
                "unknown command {}; use list, show, render, or explain",
                quote(command)
            ))
        }
    }
}

fn list(json: bool) -> Result<(), String> {
    let recipients = builtin().recipients();
    if json {
        return try_print_json(&recipients);
    }
    let mut text = String::new();
    for recipient in recipients {
        text += &format!("{}: {}\n", recipient.id, recipient.description);
        for event in &recipient.events {
            text += &format!("  {} -> {}\n", event.id, event.delivery);
        }
    }
    let _ = print(&text);
    Ok(())
}

fn show(id: &str, json: bool) -> Result<(), String> {
    let mut recipients = builtin().recipients().iter();
    let recipient = recipients.find(|recipient| recipient.id == id);
    let recipient = recipient.ok_or_else(|| format!("unknown recipient {}", quote(id)))?;
    if json {
        return try_print_json(recipient);
    }
    let _ = print(&everything_of(recipient)?);
    Ok(())
}

fn everything_of(recipient: &Recipient) -> Result<String, String> {
    let mut text = format!("{}\n{}\n", recipient.id, recipient.description);
    for event in &recipient.events {
        text += &format!(
            "\nOn {} -> {}\n{}\n",
            event.id, event.delivery, event.description
        );
        add_node(&mut text, &event.body, "  ");
        text += "\nInputs (omitted flags are false; omitted text is absent):\n";
        for field in builtin().fields(&recipient.id, &event.id)? {
            text += &format!("  {} ({}): {}\n", field.name, field.kind, field.description);
        }
    }
    Ok(text)
}

fn render(
    recipient: &str,
    event: &str,
    inputs: &[(&str, &str)],
    json: bool,
    explain: bool,
) -> Result<(), String> {
    let rendered = builtin().render(recipient, event, inputs)?;
    if json {
        return try_print_json(&rendered);
    }
    if !explain {
        return print(&rendered.text);
    }
    let mut text = format!(
        "{} / {} -> {}\nScenario preview of attn-supplied content, not evidence of delivery.\n\n",
        rendered.recipient, rendered.event, rendered.delivery
    );
    add_trace(&mut text, &rendered.trace, "");
    text += &format!("\nRendered content:\n{}\n", rendered.text);
    let _ = print(&text);
    Ok(())
}

fn label(node: &Node) -> String {
    match (&node.kind[..], &node.field, &node.condition) {
        ("text", _, _) => format!("{} <- {SOURCE_FOLDER}/{}", node.id, node.source),
        ("input", Some(field), _) => {
            let from = match &field.from[..] {
                "" => String::new(),
                from => format!(" <- {from}"),
            };
            let quoted = if node.quote { " (quoted)" } else { "" };
            format!("input {}{from}{quoted}", field.name)
        }
        ("join", _, _) => format!("join {}", quote(&node.separator)),
        (kind @ ("when" | "choose"), _, Some(condition)) => {
            format!("{kind} {} {}", condition.field.name, condition.test)
        }
        (kind, _, _) => kind.into(),
    }
}

fn add_node(text: &mut String, node: &Node, indent: &str) {
    *text += &format!("{indent}{}\n", label(node));
    let deeper = format!("{indent}    ");
    for binding in &node.bindings {
        *text += &format!("{indent}  {{{{{}}}}}\n", binding.name);
        add_node(text, &binding.node, &deeper);
    }
    for (at, child) in node.children.iter().enumerate() {
        if node.kind == "choose" {
            let branch = if at == 1 { "otherwise" } else { "yes" };
            *text += &format!("{indent}  {branch}\n");
            add_node(text, child, &deeper);
        } else {
            add_node(text, child, &format!("{indent}  "));
        }
    }
}

fn add_trace(text: &mut String, trace: &Trace, indent: &str) {
    let status = if trace.selected {
        "included"
    } else {
        "skipped"
    };
    let label = match &trace.id[..] {
        "" => &trace.kind,
        id => id,
    };
    *text += &format!("{indent}[{status}] {label}");
    if !trace.source.is_empty() {
        *text += &format!(" <- {SOURCE_FOLDER}/{}", trace.source);
    }
    if !trace.reason.is_empty() {
        *text += &format!(" ({})", trace.reason);
    }
    text.push('\n');
    for child in &trace.children {
        add_trace(text, child, &format!("{indent}  "));
    }
}
